//! End-to-end integration tests verifying live L3 matching in `orderbook-rs`
//! synchronized with `ordstate-core::VenueRegistry` and `ordstate-contingent`.

use ordstate_contingent::{
    ChildOrderSpec, ContingentEvent, GroupStatus, MultiLegEvent, MultiLegLegSpec, MultiLegStatus,
    OcoCancelPolicy, TriggerPolicy,
};
use ordstate_core::prelude::*;
use ordstate_orderbook::{BridgeError, OrderBookVenue};

fn child_limit(cl_id: &str, symbol: &str, side: Side, qty: i64, limit_px: i64) -> ChildOrderSpec {
    ChildOrderSpec {
        cl_ord_id: ClOrdId::try_new(cl_id.as_bytes()).expect("cl"),
        instrument_id: InstrumentId::try_new(symbol.as_bytes()).expect("inst"),
        side,
        ord_type: OrdType::Limit,
        tif: TimeInForce::Gtc,
        term_price_scale: 2,
        term_qty_scale: 0,
        qty: NonZeroQty::try_new(qty, 0).expect("qty"),
        limit_px: Some(Price::try_new(limit_px, 2).expect("px")),
        stop_px: None,
        expire_at: None,
        exec_inst: ExecInstFlags::NONE,
        display_qty: None,
        min_qty: None,
        price_spec: PriceSpec::None,
        user_data: UserData(0),
    }
}

#[test]
fn live_orderbook_oco_fill_automatically_cancels_sibling_from_book_and_registry() {
    let mut venue =
        OrderBookVenue::try_new("AAPL", 2, 0, RegistryConfig::for_orders(32, [0x11; 16]))
            .expect("venue");

    // Trader rests two sell legs on the live L3 book as an OCO pair.
    let tp = venue
        .submit_limit(
            "OCO-TP",
            Side::Sell,
            100,
            10_500,
            TimeInForce::Gtc,
            Timestamp(10),
        )
        .expect("tp");
    let sl = venue
        .submit_limit(
            "OCO-SL",
            Side::Sell,
            100,
            10_800,
            TimeInForce::Gtc,
            Timestamp(11),
        )
        .expect("sl");

    let gid = venue
        .register_oco(tp.order_key, sl.order_key, OcoCancelPolicy::OnFirstFill)
        .expect("oco");
    assert_eq!(venue.book().best_ask(), Some(10_500));

    // Counterparty sweeps 100 @ 105.00 -> TP fills, SL is automatically pulled from the OrderBook!
    let taker = venue
        .submit_market("BUY-SWEEP", Side::Buy, 100, Timestamp(20))
        .expect("sweep");

    assert_eq!(taker.trade_count, 1);
    assert_eq!(
        venue.view(tp.order_key).expect("tp").ord_status,
        OrdStatus::Filled
    );
    assert_eq!(
        venue.view(sl.order_key).expect("sl").ord_status,
        OrdStatus::Canceled
    );
    assert_eq!(
        venue.contingent().get_group(gid).expect("g").status,
        GroupStatus::Completed
    );
    assert!(
        taker
            .contingent_events
            .contains(&ContingentEvent::GroupCompleted { group_id: gid })
    );
    // The resting SL order at 10_800 must be completely gone from the live L3 OrderBook!
    assert_eq!(venue.book().best_ask(), None);
}

#[test]
fn live_orderbook_bracket_entry_triggers_exits_and_cancels_loser() {
    let mut venue =
        OrderBookVenue::try_new("AAPL", 2, 0, RegistryConfig::for_orders(32, [0x22; 16]))
            .expect("venue");

    // 1. Trader rests Buy Entry @ 100.00 and arms a Bracket (Sell TP @ 105.00, Sell SL @ 106.00).
    let entry = venue
        .submit_limit(
            "BRK-E",
            Side::Buy,
            50,
            10_000,
            TimeInForce::Gtc,
            Timestamp(10),
        )
        .expect("entry");
    let gid = venue
        .register_bracket(
            entry.order_key,
            child_limit("BRK-TP", "AAPL", Side::Sell, 50, 10_500),
            child_limit("BRK-SL", "AAPL", Side::Sell, 50, 10_600),
            TriggerPolicy::OnFullFill,
            OcoCancelPolicy::OnFirstFill,
        )
        .expect("bracket");
    assert_eq!(venue.book().best_bid(), Some(10_000));
    assert_eq!(venue.book().best_ask(), None);

    // 2. Counterparty sells 50 into the bid -> Entry fills -> TP & SL are automatically placed on the book!
    let seller = venue
        .submit_market("SELL-HIT", Side::Sell, 50, Timestamp(20))
        .expect("sell hit");
    assert_eq!(seller.trade_count, 1);
    assert!(
        seller
            .contingent_events
            .contains(&ContingentEvent::GroupTriggered {
                group_id: gid,
                entry_key: entry.order_key,
            })
    );
    assert_eq!(venue.book().best_bid(), None);
    assert_eq!(venue.book().best_ask(), Some(10_500));

    // 3. Aggressive buyer lifts TP @ 105.00 -> SL @ 106.00 is automatically canceled off the live book!
    let buyer = venue
        .submit_market("BUY-LIFT", Side::Buy, 50, Timestamp(30))
        .expect("buy lift");
    assert_eq!(buyer.trade_count, 1);
    assert!(
        buyer
            .contingent_events
            .contains(&ContingentEvent::GroupCompleted { group_id: gid })
    );
    assert_eq!(
        venue.contingent().get_group(gid).expect("g").status,
        GroupStatus::Completed
    );
    assert_eq!(venue.book().best_ask(), None);
}

#[test]
fn live_orderbook_iceberg_and_multileg_tracking() {
    let mut venue =
        OrderBookVenue::try_new("AAPL", 2, 0, RegistryConfig::for_orders(32, [0x33; 16]))
            .expect("venue");

    // Rest an iceberg sell order (20 visible + 80 hidden = 100 total) @ 101.00.
    let ice = venue
        .submit_iceberg(
            "ICE-1",
            Side::Sell,
            20,
            80,
            10_100,
            TimeInForce::Gtc,
            Timestamp(10),
        )
        .expect("iceberg");
    // Rest a second sell order of 50 @ 102.00 and track both as a 2:1 Multi-Leg strategy.
    let leg2 = venue
        .submit_limit(
            "ML-2",
            Side::Sell,
            50,
            10_200,
            TimeInForce::Gtc,
            Timestamp(11),
        )
        .expect("leg2");

    let ml_id = venue
        .register_multileg(&[
            MultiLegLegSpec {
                order_key: ice.order_key,
                instrument_id: InstrumentId::try_new(b"AAPL").expect("i"),
                side: Side::Sell,
                ratio: 2,
                target_qty: NonZeroQty::try_new(100, 0).expect("q"),
            },
            MultiLegLegSpec {
                order_key: leg2.order_key,
                instrument_id: InstrumentId::try_new(b"AAPL").expect("i"),
                side: Side::Sell,
                ratio: 1,
                target_qty: NonZeroQty::try_new(50, 0).expect("q"),
            },
        ])
        .expect("multileg");

    // Market buy sweeps all 150 shares across both price levels (iceberg replenishes + leg2 fills).
    let sweep = venue
        .submit_market("SWEEP-150", Side::Buy, 150, Timestamp(20))
        .expect("sweep");

    assert!(sweep.trade_count >= 2);
    assert_eq!(
        venue.view(ice.order_key).expect("ice").ord_status,
        OrdStatus::Filled
    );
    assert_eq!(
        venue.view(leg2.order_key).expect("leg2").ord_status,
        OrdStatus::Filled
    );
    assert_eq!(
        venue.multileg().get(ml_id).expect("ml").status,
        MultiLegStatus::Filled
    );
    assert!(
        sweep
            .multileg_events
            .contains(&MultiLegEvent::MultiLegFilled {
                multi_leg_id: ml_id
            })
    );
    // Exact signed net notional: +100*10_100 + 50*10_200 = 1_010_000 + 510_000 = 1_520_000.
    assert_eq!(
        venue
            .multileg()
            .get(ml_id)
            .expect("ml")
            .signed_net_notional_raw(),
        Some(1_520_000)
    );
}

#[test]
fn issue_14_preflight_ledger_capacity_prevents_book_registry_divergence() {
    let mut cfg = RegistryConfig::for_orders(16, [1; 16]);
    cfg.max_execs_per_order = 1;
    let mut venue = OrderBookVenue::try_new("AAPL", 0, 0, cfg).expect("venue");

    // Rest a GTC sell of 2 at tick 100.
    let maker = venue
        .submit_limit("M-1", Side::Sell, 2, 100, TimeInForce::Gtc, Timestamp(10))
        .expect("maker");

    // First market buy of 1 succeeds (uses maker's single ledger slot).
    let b1 = venue
        .submit_market("B-1", Side::Buy, 1, Timestamp(20))
        .expect("b1");
    assert_eq!(b1.trade_count, 1);
    assert_eq!(
        venue
            .view(maker.order_key)
            .expect("m")
            .cum_executed
            .mantissa(),
        1
    );
    assert_eq!(venue.book().best_ask(), Some(100));

    // Second market buy of 1 MUST fail preflight with LedgerCapacityExceeded BEFORE matching!
    let err = venue
        .submit_market("B-2", Side::Buy, 1, Timestamp(30))
        .expect_err("must fail preflight");
    assert!(matches!(
        err,
        BridgeError::Ordstate(OrdstateError::Storage(
            StorageError::LedgerCapacityExceeded { .. }
        ))
    ));

    // Book and registry remain 100% consistent: ask of 1 at 100 is STILL on the book!
    assert_eq!(venue.book().best_ask(), Some(100));
    assert_eq!(
        venue.view(maker.order_key).expect("m").ord_status,
        OrdStatus::PartiallyFilled
    );
    assert_eq!(
        venue
            .view(maker.order_key)
            .expect("m")
            .cum_executed
            .mantissa(),
        1
    );
}

#[test]
fn issue_15_immediately_matched_iceberg_propagates_trades_to_registry() {
    let mut venue = OrderBookVenue::try_new("AAPL", 0, 0, RegistryConfig::for_orders(16, [2; 16]))
        .expect("venue");

    // Rest GTC sell of 2 at tick 100.
    let maker = venue
        .submit_limit("S-1", Side::Sell, 2, 100, TimeInForce::Gtc, Timestamp(10))
        .expect("maker");

    // Submit crossing GTC buy iceberg (visible 1, hidden 1) at tick 100 -> full immediate match!
    let ice = venue
        .submit_iceberg(
            "ICE-B",
            Side::Buy,
            1,
            1,
            100,
            TimeInForce::Gtc,
            Timestamp(20),
        )
        .expect("iceberg");

    assert_eq!(ice.trade_count, 1);
    assert_eq!(venue.book().best_ask(), None);
    assert_eq!(venue.book().best_bid(), None);
    assert_eq!(
        venue.view(maker.order_key).expect("m").ord_status,
        OrdStatus::Filled
    );
    assert_eq!(
        venue
            .view(maker.order_key)
            .expect("m")
            .cum_executed
            .mantissa(),
        2
    );
    assert_eq!(
        venue.view(ice.order_key).expect("i").ord_status,
        OrdStatus::Filled
    );
    assert_eq!(
        venue
            .view(ice.order_key)
            .expect("i")
            .cum_executed
            .mantissa(),
        2
    );

    // Also verify partial immediate match + resting remainder on an iceberg.
    let maker2 = venue
        .submit_limit("S-2", Side::Sell, 1, 100, TimeInForce::Gtc, Timestamp(30))
        .expect("maker2");
    let ice2 = venue
        .submit_iceberg(
            "ICE-B2",
            Side::Buy,
            2,
            3,
            100,
            TimeInForce::Gtc,
            Timestamp(40),
        )
        .expect("iceberg2");
    assert_eq!(ice2.trade_count, 1);
    assert_eq!(
        venue.view(maker2.order_key).expect("m2").ord_status,
        OrdStatus::Filled
    );
    assert_eq!(
        venue.view(ice2.order_key).expect("i2").ord_status,
        OrdStatus::PartiallyFilled
    );
    assert_eq!(
        venue
            .view(ice2.order_key)
            .expect("i2")
            .cum_executed
            .mantissa(),
        1
    );
    assert_eq!(venue.book().best_bid(), Some(100));
}

#[test]
fn issue_16_unfillable_fok_resolves_to_rejected_with_no_live_order_or_mapping() {
    let mut venue = OrderBookVenue::try_new("AAPL", 0, 0, RegistryConfig::for_orders(16, [3; 16]))
        .expect("venue");

    let maker = venue
        .submit_limit("S-1", Side::Sell, 1, 100, TimeInForce::Gtc, Timestamp(10))
        .expect("maker");
    assert_eq!(venue.mapped_order_count(), 1);

    // Unfillable FOK buy of 2 against resting ask of 1 -> rejected cleanly.
    let err = venue
        .submit_limit("FOK-B", Side::Buy, 2, 100, TimeInForce::Fok, Timestamp(20))
        .expect_err("unfillable FOK must error");
    assert!(matches!(err, BridgeError::OrderBook(_)));

    // Resting liquidity untouched, no active mapping left behind, and no live taker in registry.
    assert_eq!(venue.book().best_ask(), Some(100));
    assert_eq!(
        venue.view(maker.order_key).expect("m").ord_status,
        OrdStatus::New
    );
    assert_eq!(venue.mapped_order_count(), 1);
    let fok_key = venue
        .registry()
        .resolve_cl_ord_id(&ClOrdId::try_new(b"FOK-B").expect("cl"))
        .expect("fok key recorded");
    assert_eq!(
        venue.view(fok_key).expect("fok").ord_status,
        OrdStatus::Rejected
    );
    assert_eq!(venue.book_id(fok_key), None);
}

#[test]
fn issue_17_purge_terminal_order_reclaims_slab_and_mappings() {
    let mut venue = OrderBookVenue::try_new("AAPL", 0, 0, RegistryConfig::for_orders(2, [4; 16]))
        .expect("venue");

    for i in 0..10u64 {
        let cl_id = format!("O-{i}");
        let cxl_id = format!("CXL-{i}");
        let sub = venue
            .submit_limit(
                &cl_id,
                Side::Buy,
                10,
                100,
                TimeInForce::Gtc,
                Timestamp(i * 10 + 1),
            )
            .expect("submit");
        let _ = venue
            .cancel_order(sub.order_key, &cxl_id, Timestamp(i * 10 + 2))
            .expect("cancel");
        venue
            .purge_terminal_order(sub.order_key, true, Timestamp(i * 10 + 3))
            .expect("purge");
        assert_eq!(venue.mapped_order_count(), 0);
        assert_eq!(venue.book().best_bid(), None);
    }
}

#[test]
fn issue_19_day_orders_require_explicit_expiry_and_succeed_with_submit_limit_with_expiry() {
    let mut venue = OrderBookVenue::try_new("AAPL", 0, 0, RegistryConfig::for_orders(8, [5; 16]))
        .expect("venue");

    // submit_limit with Day (no expire_at) fails cleanly BEFORE touching registry or book.
    let err = venue
        .submit_limit(
            "DAY-BAD",
            Side::Buy,
            10,
            100,
            TimeInForce::Day,
            Timestamp(10),
        )
        .expect_err("DAY without expire_at must fail");
    assert!(matches!(err, BridgeError::Unsupported(_)));
    assert_eq!(venue.mapped_order_count(), 0);
    assert_eq!(venue.book().best_bid(), None);

    // submit_limit_with_expiry with explicit expire_at succeeds cleanly!
    let ok = venue
        .submit_limit_with_expiry(
            "DAY-OK",
            Side::Buy,
            10,
            100,
            TimeInForce::Day,
            Some(Timestamp(86_400_000_000_000)),
            Timestamp(20),
        )
        .expect("DAY with expire_at");
    assert_eq!(
        venue.view(ok.order_key).expect("v").ord_status,
        OrdStatus::New
    );
    assert_eq!(
        venue.view(ok.order_key).expect("v").expire_at,
        Some(Timestamp(86_400_000_000_000))
    );
    assert_eq!(venue.book().best_bid(), Some(100));
}

#[test]
fn issue_22_duplicate_cancel_request_id_preserves_order_on_book_and_registry() {
    let mut v = OrderBookVenue::try_new("AAPL", 2, 0, RegistryConfig::for_orders(16, [0x11; 16]))
        .expect("venue");

    let a = v
        .submit_limit("A", Side::Sell, 10, 10_000, TimeInForce::Gtc, Timestamp(1))
        .expect("a");
    let b = v
        .submit_limit("B", Side::Sell, 10, 10_100, TimeInForce::Gtc, Timestamp(2))
        .expect("b");

    // Cancel A with request id "C1".
    let _ = v
        .cancel_order(a.order_key, "C1", Timestamp(3))
        .expect("cxl a");

    // Attempt to cancel B with already-used request id "C1" -> must return CancelRejected
    // BEFORE removing B from the book!
    let err = v
        .cancel_order(b.order_key, "C1", Timestamp(4))
        .expect_err("duplicate cancel id must be rejected");
    assert!(matches!(err, BridgeError::CancelRejected(_)));

    // B is STILL New in the registry AND STILL resting at 10_100 on the book!
    assert_eq!(v.view(b.order_key).expect("b").ord_status, OrdStatus::New);
    assert_eq!(v.book().best_ask(), Some(10_100));

    // A crossing buyer at 10_100 fills B cleanly!
    let t = v
        .submit_limit("T", Side::Buy, 10, 10_100, TimeInForce::Gtc, Timestamp(5))
        .expect("t");
    assert_eq!(t.trade_count, 1);
    assert_eq!(
        v.view(b.order_key).expect("b").ord_status,
        OrdStatus::Filled
    );
    assert_eq!(v.book().best_ask(), None);
}

#[test]
fn issue_23_stop_limit_and_stop_child_orders_wait_for_trigger_and_unsupported_rejected_at_registration()
 {
    // 1. StopLimit stop-loss does NOT execute immediately against resting bid above stop_px.
    let mut venue =
        OrderBookVenue::try_new("AAPL", 2, 0, RegistryConfig::for_orders(32, [0x23; 16]))
            .expect("venue");

    let entry = venue
        .submit_limit(
            "E-SL",
            Side::Buy,
            100,
            10_000,
            TimeInForce::Gtc,
            Timestamp(10),
        )
        .expect("entry");
    let _resting_bid = venue
        .submit_limit(
            "BID-96",
            Side::Buy,
            100,
            9_600,
            TimeInForce::Gtc,
            Timestamp(11),
        )
        .expect("bid");

    let tp_spec = child_limit("TP-110", "AAPL", Side::Sell, 100, 11_000);
    let sl_spec = ChildOrderSpec {
        cl_ord_id: ClOrdId::try_new(b"SL-95-94").expect("cl"),
        instrument_id: InstrumentId::try_new(b"AAPL").expect("inst"),
        side: Side::Sell,
        ord_type: OrdType::StopLimit,
        tif: TimeInForce::Gtc,
        term_price_scale: 2,
        term_qty_scale: 0,
        qty: NonZeroQty::try_new(100, 0).expect("qty"),
        limit_px: Some(Price::try_new(9_400, 2).expect("lim")),
        stop_px: Some(Price::try_new(9_500, 2).expect("stop")),
        expire_at: None,
        exec_inst: ExecInstFlags::NONE,
        display_qty: None,
        min_qty: None,
        price_spec: PriceSpec::None,
        user_data: UserData(0),
    };

    let gid = venue
        .register_bracket(
            entry.order_key,
            tp_spec,
            sl_spec,
            TriggerPolicy::OnFullFill,
            OcoCancelPolicy::OnFirstFill,
        )
        .expect("register stop-limit bracket");

    // Seller fills the entry at 100.00 -> TP rests at 110.00, SL is held untriggered outside the book!
    let sell_fill = venue
        .submit_limit(
            "SELL-100",
            Side::Sell,
            100,
            10_000,
            TimeInForce::Gtc,
            Timestamp(20),
        )
        .expect("fill entry");
    assert_eq!(sell_fill.trade_count, 1);
    assert!(
        sell_fill
            .contingent_events
            .contains(&ContingentEvent::GroupTriggered {
                group_id: gid,
                entry_key: entry.order_key,
            })
    );
    assert!(
        !sell_fill
            .contingent_events
            .contains(&ContingentEvent::GroupCompleted { group_id: gid })
    );
    assert_eq!(
        venue.contingent().get_group(gid).expect("g").status,
        GroupStatus::Active
    );
    assert_eq!(venue.pending_stop_count(), 1);
    assert_eq!(venue.book().best_bid(), Some(9_600));
    assert_eq!(venue.book().best_ask(), Some(11_000));

    let sl_key = venue
        .registry()
        .resolve_cl_ord_id(&ClOrdId::try_new(b"SL-95-94").expect("cl"))
        .expect("sl key");
    let sl_view = venue.view(sl_key).expect("sl view");
    assert_eq!(sl_view.ord_type, OrdType::StopLimit);
    assert_eq!(sl_view.stop_px, Some(Price::try_new(9_500, 2).expect("s")));
    assert_eq!(sl_view.ord_status, OrdStatus::New);
    assert!(!sl_view.is_triggered);

    // When market drops to 95.00, evaluate_stops triggers SL via EngineTriggerStop -> matches 96.00 bid and cancels TP!
    let (c_ev, _) = venue.evaluate_stops(9_500, Timestamp(30)).expect("trigger");
    assert!(c_ev.contains(&ContingentEvent::GroupCompleted { group_id: gid }));
    assert_eq!(venue.pending_stop_count(), 0);
    let sl_after = venue.view(sl_key).expect("sl after");
    assert!(sl_after.is_triggered);
    assert_eq!(sl_after.ord_status, OrdStatus::Filled);
    assert_eq!(venue.book().best_ask(), None);

    // 2. Plain OrdType::Stop child works cleanly without aborting the cascade!
    let entry2 = venue
        .submit_limit(
            "E-STOP",
            Side::Buy,
            50,
            10_000,
            TimeInForce::Gtc,
            Timestamp(40),
        )
        .expect("entry2");
    let plain_stop = ChildOrderSpec {
        cl_ord_id: ClOrdId::try_new(b"SL-MKT-95").expect("cl"),
        instrument_id: InstrumentId::try_new(b"AAPL").expect("inst"),
        side: Side::Sell,
        ord_type: OrdType::Stop,
        tif: TimeInForce::Gtc,
        term_price_scale: 2,
        term_qty_scale: 0,
        qty: NonZeroQty::try_new(50, 0).expect("qty"),
        limit_px: None,
        stop_px: Some(Price::try_new(9_500, 2).expect("stop")),
        expire_at: None,
        exec_inst: ExecInstFlags::NONE,
        display_qty: None,
        min_qty: None,
        price_spec: PriceSpec::None,
        user_data: UserData(0),
    };
    let gid2 = venue
        .register_bracket(
            entry2.order_key,
            child_limit("TP2-110", "AAPL", Side::Sell, 50, 11_000),
            plain_stop,
            TriggerPolicy::OnFullFill,
            OcoCancelPolicy::OnFirstFill,
        )
        .expect("register plain stop bracket");

    let fill2 = venue
        .submit_limit(
            "SELL-100-2",
            Side::Sell,
            50,
            10_000,
            TimeInForce::Gtc,
            Timestamp(50),
        )
        .expect("fill entry2 must not fail");
    assert!(
        fill2
            .contingent_events
            .contains(&ContingentEvent::GroupTriggered {
                group_id: gid2,
                entry_key: entry2.order_key,
            })
    );
    assert_eq!(venue.pending_stop_count(), 1);

    // If TP fills, the untriggered plain Stop SL is cleanly canceled from `stop_orders` and registry!
    let lift = venue
        .submit_market("BUY-TP2", Side::Buy, 50, Timestamp(60))
        .expect("lift tp2");
    assert!(
        lift.contingent_events
            .contains(&ContingentEvent::GroupCompleted { group_id: gid2 })
    );
    assert_eq!(venue.pending_stop_count(), 0);
    let sl2_key = venue
        .registry()
        .resolve_cl_ord_id(&ClOrdId::try_new(b"SL-MKT-95").expect("cl"))
        .expect("sl2 key");
    assert_eq!(
        venue.view(sl2_key).expect("sl2").ord_status,
        OrdStatus::Canceled
    );

    // 3. Unsupported child specs (e.g. wrong symbol, TrailingStop, min_qty) are rejected at registration!
    let entry3 = venue
        .submit_limit(
            "E-BAD",
            Side::Buy,
            10,
            10_000,
            TimeInForce::Gtc,
            Timestamp(70),
        )
        .expect("entry3");
    let bad_symbol = child_limit("BAD-SYM", "MSFT", Side::Sell, 10, 11_000);
    assert!(matches!(
        venue.register_oto(entry3.order_key, bad_symbol, TriggerPolicy::OnFullFill),
        Err(BridgeError::Unsupported(_))
    ));
    let mut bad_min_qty = child_limit("BAD-MIN", "AAPL", Side::Sell, 10, 11_000);
    bad_min_qty.min_qty = Some(NonZeroQty::try_new(5, 0).expect("min"));
    assert!(matches!(
        venue.register_oto(entry3.order_key, bad_min_qty, TriggerPolicy::OnFullFill),
        Err(BridgeError::Unsupported(_))
    ));
}
