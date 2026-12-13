//! End-to-end integration tests verifying live L3 matching in `orderbook-rs`
//! synchronized with `ordstate-core::VenueRegistry` and `ordstate-contingent`.

use ordstate_contingent::{
    ChildOrderSpec, ContingentEvent, GroupStatus, LegRole, MultiLegEvent, MultiLegLegSpec,
    MultiLegStatus, OcoCancelPolicy, TriggerPolicy,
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

    // Rest two 1-lot GTC sells at tick 100.
    let m1 = venue
        .submit_limit("M-1", Side::Sell, 1, 100, TimeInForce::Gtc, Timestamp(10))
        .expect("maker 1");
    let m2 = venue
        .submit_limit("M-2", Side::Sell, 1, 100, TimeInForce::Gtc, Timestamp(11))
        .expect("maker 2");

    // A 2-lot market buy would need 2 fills on the taker (exceeding max_execs_per_order = 1):
    // preflight MUST reject BEFORE matching so book and registry stay 100% consistent!
    let err = venue
        .submit_market("B-2", Side::Buy, 2, Timestamp(30))
        .expect_err("must fail preflight");
    assert!(matches!(
        err,
        BridgeError::Ordstate(OrdstateError::Storage(
            StorageError::LedgerCapacityExceeded { .. }
        ))
    ));

    // Book and registry remain 100% consistent: both asks are STILL untouched on the book!
    assert_eq!(venue.book().best_ask(), Some(100));
    for m in [m1, m2] {
        assert_eq!(
            venue.view(m.order_key).expect("m").ord_status,
            OrdStatus::New
        );
        assert_eq!(
            venue.view(m.order_key).expect("m").cum_executed.mantissa(),
            0
        );
    }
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

    // Resting liquidity untouched, no active mapping left behind, and rejected FOK is purged
    // immediately so failed submissions do not leak order slab slots (#53).
    assert_eq!(venue.book().best_ask(), Some(100));
    assert_eq!(
        venue.view(maker.order_key).expect("m").ord_status,
        OrdStatus::New
    );
    assert_eq!(venue.mapped_order_count(), 1);
    assert_eq!(
        venue
            .registry()
            .resolve_cl_ord_id(&ClOrdId::try_new(b"FOK-B").expect("cl")),
        None
    );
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

#[test]
fn issue_50_ioc_limit_partial_and_empty_liquidity_applies_fills_and_cancels_remainder() {
    let mut v = OrderBookVenue::try_new("AAPL", 2, 0, RegistryConfig::for_orders(16, [0x50; 16]))
        .expect("venue");

    // 1. IOC against empty book -> Ok, 0 trades, Canceled.
    let empty_ioc = v
        .submit_limit(
            "IOC-EMPTY",
            Side::Buy,
            5,
            10_000,
            TimeInForce::Ioc,
            Timestamp(1),
        )
        .expect("empty IOC must succeed");
    assert_eq!(empty_ioc.trade_count, 0);
    let empty_view = v.view(empty_ioc.order_key).expect("view");
    assert_eq!(empty_view.ord_status, OrdStatus::Canceled);
    assert_eq!(empty_view.cum_executed.mantissa(), 0);
    assert_eq!(v.book().best_bid(), None);

    // 2. IOC with partial liquidity -> fills 3 on both sides, cancels remainder 7, returns Ok.
    let m = v
        .submit_limit("M", Side::Sell, 3, 10_000, TimeInForce::Gtc, Timestamp(2))
        .expect("maker");
    let r = v
        .submit_limit("IOC", Side::Buy, 10, 10_000, TimeInForce::Ioc, Timestamp(3))
        .expect("partial IOC must succeed");
    assert_eq!(r.trade_count, 1);

    let ioc_view = v.view(r.order_key).expect("ioc view");
    assert_eq!(ioc_view.ord_status, OrdStatus::Canceled);
    assert_eq!(ioc_view.cum_executed.mantissa(), 3);
    assert_eq!(ioc_view.leaves_qty.mantissa(), 0);

    let maker_view = v.view(m.order_key).expect("maker view");
    assert_eq!(maker_view.ord_status, OrdStatus::Filled);
    assert_eq!(maker_view.cum_executed.mantissa(), 3);
    assert_eq!(maker_view.leaves_qty.mantissa(), 0);

    // Book is now empty; a follow-up market buy sees no liquidity.
    let r2 = v
        .submit_market("MKT", Side::Buy, 3, Timestamp(4))
        .expect("mkt");
    assert_eq!(r2.trade_count, 0);

    // 3. StopLimit with TimeInForce::Ioc triggered against partial liquidity.
    let bid_maker = v
        .submit_limit(
            "B-PART",
            Side::Buy,
            4,
            9_500,
            TimeInForce::Gtc,
            Timestamp(5),
        )
        .expect("bid");
    let entry = v
        .submit_limit(
            "E-IOC-SL",
            Side::Buy,
            10,
            10_000,
            TimeInForce::Gtc,
            Timestamp(6),
        )
        .expect("entry");
    let sl_ioc = ChildOrderSpec {
        cl_ord_id: ClOrdId::try_new(b"SL-IOC").expect("cl"),
        instrument_id: InstrumentId::try_new(b"AAPL").expect("inst"),
        side: Side::Sell,
        ord_type: OrdType::StopLimit,
        tif: TimeInForce::Ioc,
        term_price_scale: 2,
        term_qty_scale: 0,
        qty: NonZeroQty::try_new(10, 0).expect("qty"),
        limit_px: Some(Price::try_new(9_400, 2).expect("lim")),
        stop_px: Some(Price::try_new(9_500, 2).expect("stop")),
        expire_at: None,
        exec_inst: ExecInstFlags::NONE,
        display_qty: None,
        min_qty: None,
        price_spec: PriceSpec::None,
        user_data: UserData(0),
    };
    let _gid = v
        .register_oto(entry.order_key, sl_ioc, TriggerPolicy::OnFullFill)
        .expect("oto");
    let _ = v
        .submit_limit(
            "FILL-E",
            Side::Sell,
            10,
            10_000,
            TimeInForce::Gtc,
            Timestamp(7),
        )
        .expect("fill entry");
    let _ = v.evaluate_stops(9_500, Timestamp(8)).expect("eval stops");

    let sl_key = v
        .registry()
        .resolve_cl_ord_id(&ClOrdId::try_new(b"SL-IOC").expect("cl"))
        .expect("sl key");
    let sl_view = v.view(sl_key).expect("sl view");
    assert_eq!(sl_view.ord_status, OrdStatus::Canceled);
    assert_eq!(sl_view.cum_executed.mantissa(), 4);
    assert_eq!(
        v.view(bid_maker.order_key).expect("bm").ord_status,
        OrdStatus::Filled
    );
}

#[test]
fn issue_51_preflight_capacity_exact_price_time_iceberg_and_shared_pools() {
    // 1. Over-estimate regression: 17 one-lot makers at one price level must remain tradeable
    //    by a 1-lot taker even with default max_execs_per_order = 16.
    let mut v = OrderBookVenue::try_new("AAPL", 2, 0, RegistryConfig::for_orders(64, [0x51; 16]))
        .expect("venue");
    for i in 0..17 {
        v.submit_limit(
            &format!("S{i}"),
            Side::Sell,
            1,
            10_000,
            TimeInForce::Gtc,
            Timestamp(1),
        )
        .expect("sell");
    }
    let a = v
        .submit_limit("T", Side::Buy, 1, 10_000, TimeInForce::Gtc, Timestamp(2))
        .expect("1-lot limit buy must succeed");
    assert_eq!(a.trade_count, 1);
    let b = v
        .submit_market("TM", Side::Buy, 1, Timestamp(3))
        .expect("1-lot market buy must succeed");
    assert_eq!(b.trade_count, 1);

    // 2. Iceberg under-estimate: visible=1, hidden=39 produces 40 prints, exceeding 16/order.
    let mut v_ice =
        OrderBookVenue::try_new("AAPL", 2, 0, RegistryConfig::for_orders(16, [0x52; 16]))
            .expect("venue");
    let ice = v_ice
        .submit_iceberg(
            "ICE",
            Side::Sell,
            1,
            39,
            10_000,
            TimeInForce::Gtc,
            Timestamp(1),
        )
        .expect("iceberg");
    let err = v_ice
        .submit_limit("T", Side::Buy, 40, 10_000, TimeInForce::Gtc, Timestamp(2))
        .expect_err("40 iceberg prints must fail preflight");
    assert!(matches!(
        err,
        BridgeError::Ordstate(OrdstateError::Storage(
            StorageError::LedgerCapacityExceeded { .. }
        ))
    ));
    // Book and iceberg maker remain completely untouched!
    assert_eq!(v_ice.book().best_ask(), Some(10_000));
    assert_eq!(
        v_ice.view(ice.order_key).expect("ice").ord_status,
        OrdStatus::New
    );
    assert_eq!(
        v_ice
            .view(ice.order_key)
            .expect("ice")
            .cum_executed
            .mantissa(),
        0
    );

    // 3. Shared ledger pool under-estimate: max_ledger_entries = 6, 4 asks need 8 entries.
    let mut cfg = RegistryConfig::for_orders(16, [0x53; 16]);
    cfg.max_ledger_entries = 6;
    let mut v_pool = OrderBookVenue::try_new("AAPL", 2, 0, cfg).expect("venue");
    let mut makers = Vec::new();
    for i in 0..4 {
        makers.push(
            v_pool
                .submit_limit(
                    &format!("A{i}"),
                    Side::Sell,
                    1,
                    10_000,
                    TimeInForce::Gtc,
                    Timestamp(1),
                )
                .expect("ask"),
        );
    }
    let err = v_pool
        .submit_limit("B4", Side::Buy, 4, 10_000, TimeInForce::Gtc, Timestamp(2))
        .expect_err("shared ledger pool exhaustion must fail preflight");
    assert!(matches!(
        err,
        BridgeError::Ordstate(OrdstateError::Storage(
            StorageError::LedgerCapacityExceeded {
                resource: "ledger_entries"
            }
        ))
    ));
    assert_eq!(v_pool.book().best_ask(), Some(10_000));
    for m in makers {
        assert_eq!(
            v_pool.view(m.order_key).expect("m").ord_status,
            OrdStatus::New
        );
    }

    // 4. Shared seen-report pool under-estimate: max_seen_reports = 6, 4 asks need 8 reports.
    let mut cfg_seen = RegistryConfig::for_orders(16, [0x54; 16]);
    cfg_seen.max_seen_reports = 6;
    let mut v_seen = OrderBookVenue::try_new("AAPL", 2, 0, cfg_seen).expect("venue");
    for i in 0..4 {
        v_seen
            .submit_limit(
                &format!("S{i}"),
                Side::Sell,
                1,
                10_000,
                TimeInForce::Gtc,
                Timestamp(1),
            )
            .expect("ask");
    }
    let err = v_seen
        .submit_limit("B4", Side::Buy, 4, 10_000, TimeInForce::Gtc, Timestamp(2))
        .expect_err("seen_reports exhaustion must fail preflight");
    assert!(matches!(
        err,
        BridgeError::Ordstate(OrdstateError::Storage(
            StorageError::LedgerCapacityExceeded {
                resource: "seen_reports"
            }
        ))
    ));
    assert_eq!(v_seen.book().best_ask(), Some(10_000));
}

#[test]
fn issue_52_on_first_fill_resize_order_updates_limit_and_stop_exits() {
    let mut v = OrderBookVenue::try_new("AAPL", 2, 0, RegistryConfig::for_orders(32, [0x52; 16]))
        .expect("venue");

    let entry = v
        .submit_limit(
            "ENTRY",
            Side::Buy,
            100,
            10_000,
            TimeInForce::Gtc,
            Timestamp(1),
        )
        .expect("entry");
    let tp_spec = child_limit("TP", "AAPL", Side::Sell, 100, 11_000);
    let sl_spec = ChildOrderSpec {
        cl_ord_id: ClOrdId::try_new(b"SL").expect("cl"),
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
    let gid = v
        .register_bracket(
            entry.order_key,
            tp_spec,
            sl_spec,
            TriggerPolicy::OnFirstFill,
            OcoCancelPolicy::OnFullFill,
        )
        .expect("bracket");

    // First fill of 10 -> TP and SL armed at qty 10.
    let _ = v
        .submit_limit("H1", Side::Sell, 10, 10_000, TimeInForce::Gtc, Timestamp(2))
        .expect("h1");
    let tp_key = v
        .registry()
        .resolve_cl_ord_id(&ClOrdId::try_new(b"TP").expect("cl"))
        .expect("tp key");
    let sl_key = v
        .registry()
        .resolve_cl_ord_id(&ClOrdId::try_new(b"SL").expect("cl"))
        .expect("sl key");
    assert_eq!(v.view(tp_key).expect("tp").order_qty.mantissa(), 10);
    assert_eq!(v.view(sl_key).expect("sl").order_qty.mantissa(), 10);
    assert_eq!(
        v.book()
            .visible_quantity_at_price(11_000, orderbook_rs::Side::Sell),
        Some(10)
    );

    // Second fill of 90 -> ResizeOrder updates BOTH TP (in book) and SL (in stop_orders) to 100!
    let _ = v
        .submit_limit("H2", Side::Sell, 90, 10_000, TimeInForce::Gtc, Timestamp(3))
        .expect("h2");
    assert_eq!(
        v.view(entry.order_key).expect("e").ord_status,
        OrdStatus::Filled
    );
    assert_eq!(v.view(tp_key).expect("tp").order_qty.mantissa(), 100);
    assert_eq!(v.view(sl_key).expect("sl").order_qty.mantissa(), 100);
    assert_eq!(
        v.book()
            .visible_quantity_at_price(11_000, orderbook_rs::Side::Sell),
        Some(100)
    );

    // Lift TP for full 100 -> TP Filled for 100, SL Canceled, group Completed!
    let lift = v
        .submit_market("LIFT-100", Side::Buy, 100, Timestamp(4))
        .expect("lift");
    assert_eq!(lift.trade_count, 1);
    assert_eq!(v.view(tp_key).expect("tp").cum_executed.mantissa(), 100);
    assert_eq!(v.view(tp_key).expect("tp").ord_status, OrdStatus::Filled);
    assert_eq!(v.view(sl_key).expect("sl").ord_status, OrdStatus::Canceled);
    assert_eq!(
        v.contingent().get_group(gid).expect("g").status,
        GroupStatus::Completed
    );
}

#[test]
fn issue_53_stop_and_cascade_error_isolation_and_rejected_slab_reclaim() {
    // 1a. Stop preflight failure keeps stop pending and does not abort the triggering trade.
    let mut v1 = OrderBookVenue::try_new("AAPL", 2, 0, RegistryConfig::for_orders(64, [0x53; 16]))
        .expect("venue");
    let entry = v1
        .submit_limit("E1", Side::Buy, 40, 10_000, TimeInForce::Gtc, Timestamp(1))
        .expect("entry");
    let plain_stop = ChildOrderSpec {
        cl_ord_id: ClOrdId::try_new(b"SL-40").expect("cl"),
        instrument_id: InstrumentId::try_new(b"AAPL").expect("inst"),
        side: Side::Sell,
        ord_type: OrdType::Stop,
        tif: TimeInForce::Gtc,
        term_price_scale: 2,
        term_qty_scale: 0,
        qty: NonZeroQty::try_new(40, 0).expect("qty"),
        limit_px: None,
        stop_px: Some(Price::try_new(9_000, 2).expect("stop")),
        expire_at: None,
        exec_inst: ExecInstFlags::NONE,
        display_qty: None,
        min_qty: None,
        price_spec: PriceSpec::None,
        user_data: UserData(0),
    };
    let _gid = v1
        .register_bracket(
            entry.order_key,
            child_limit("TP-40", "AAPL", Side::Sell, 40, 11_000),
            plain_stop,
            TriggerPolicy::OnFullFill,
            OcoCancelPolicy::OnFirstFill,
        )
        .expect("bracket");
    let _ = v1
        .submit_limit(
            "FILL-E1",
            Side::Sell,
            40,
            10_000,
            TimeInForce::Gtc,
            Timestamp(2),
        )
        .expect("fill");
    assert_eq!(v1.pending_stop_count(), 1);

    // Rest 20 one-lot bids below 90.00 (exceeds max_execs_per_order = 16 for SL-40).
    for i in 0..20 {
        v1.submit_limit(
            &format!("BID-{i}"),
            Side::Buy,
            1,
            8_900,
            TimeInForce::Gtc,
            Timestamp(3),
        )
        .expect("bid");
    }
    // Unrelated trade at 90.00 crosses stop_px: must NOT return Err and must keep SL pending!
    let u_bid = v1
        .submit_limit("U-BID", Side::Buy, 1, 9_000, TimeInForce::Gtc, Timestamp(4))
        .expect("u_bid");
    let u_sell = v1
        .submit_limit(
            "U-SELL",
            Side::Sell,
            1,
            9_000,
            TimeInForce::Gtc,
            Timestamp(5),
        )
        .expect("unrelated trade must return Ok even when stop preflight fails");
    assert_eq!(u_sell.trade_count, 1);
    assert_eq!(
        v1.view(u_bid.order_key).expect("ub").ord_status,
        OrdStatus::Filled
    );
    assert_eq!(v1.pending_stop_count(), 1);

    // 1b. StopLimit child with TimeInForce::Fok and insufficient liquidity closes cleanly.
    let mut v1b = OrderBookVenue::try_new("AAPL", 2, 0, RegistryConfig::for_orders(32, [0x54; 16]))
        .expect("venue");
    let _ = v1b
        .submit_limit("B-40", Side::Buy, 40, 9_500, TimeInForce::Gtc, Timestamp(1))
        .expect("bid");
    let e1b = v1b
        .submit_limit(
            "E1B",
            Side::Buy,
            100,
            10_000,
            TimeInForce::Gtc,
            Timestamp(2),
        )
        .expect("e1b");
    let sl_fok = ChildOrderSpec {
        cl_ord_id: ClOrdId::try_new(b"SL-FOK").expect("cl"),
        instrument_id: InstrumentId::try_new(b"AAPL").expect("inst"),
        side: Side::Sell,
        ord_type: OrdType::StopLimit,
        tif: TimeInForce::Fok,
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
    let _ = v1b
        .register_oto(e1b.order_key, sl_fok, TriggerPolicy::OnFullFill)
        .expect("oto");
    let _ = v1b
        .submit_limit(
            "FILL-1B",
            Side::Sell,
            100,
            10_000,
            TimeInForce::Gtc,
            Timestamp(3),
        )
        .expect("fill");
    let _ = v1b
        .evaluate_stops(9_500, Timestamp(4))
        .expect("unfillable FOK stop must not error");
    assert_eq!(v1b.pending_stop_count(), 0);
    let sl_fok_key = v1b
        .registry()
        .resolve_cl_ord_id(&ClOrdId::try_new(b"SL-FOK").expect("cl"))
        .expect("sl fok key");
    let sl_fok_view = v1b.view(sl_fok_key).expect("view");
    assert!(sl_fok_view.is_triggered);
    assert_eq!(sl_fok_view.ord_status, OrdStatus::Canceled);

    // 2. Bracket whose TP reuses an existing ClOrdId: entry fill returns Ok, emits
    //    UnprotectedPosition, and both group and entry can be purged cleanly!
    let mut v2 = OrderBookVenue::try_new("AAPL", 2, 0, RegistryConfig::for_orders(32, [0x55; 16]))
        .expect("venue");
    let _ = v2
        .submit_limit(
            "DUP-TP",
            Side::Buy,
            1,
            5_000,
            TimeInForce::Gtc,
            Timestamp(1),
        )
        .expect("existing id");
    let e2 = v2
        .submit_limit("E2", Side::Buy, 10, 10_000, TimeInForce::Gtc, Timestamp(2))
        .expect("e2");
    let gid2 = v2
        .register_bracket(
            e2.order_key,
            child_limit("DUP-TP", "AAPL", Side::Sell, 10, 11_000),
            child_limit("SL-2", "AAPL", Side::Sell, 10, 9_500),
            TriggerPolicy::OnFullFill,
            OcoCancelPolicy::OnFirstFill,
        )
        .expect("bracket");
    let fill = v2
        .submit_limit(
            "HIT-E2",
            Side::Sell,
            10,
            10_000,
            TimeInForce::Gtc,
            Timestamp(3),
        )
        .expect("entry fill must return Ok despite child ClOrdId collision");
    assert_eq!(fill.trade_count, 1);
    assert!(fill.contingent_events.iter().any(|ev| matches!(
        ev,
        ContingentEvent::UnprotectedPosition { group_id, entry_key, .. }
        if *group_id == gid2 && *entry_key == e2.order_key
    )));
    v2.purge_terminal_contingent_group(gid2)
        .expect("group must be terminal and purgeable");
    v2.purge_terminal_order(e2.order_key, true, Timestamp(4))
        .expect("entry must be purgeable once group is purged");

    // 3. Repeated rejected FOK submissions must NOT exhaust a 4-slot order slab.
    let mut v3 = OrderBookVenue::try_new("AAPL", 2, 0, RegistryConfig::for_orders(4, [0x56; 16]))
        .expect("venue");
    let _ = v3
        .submit_limit(
            "ASK-1",
            Side::Sell,
            1,
            10_000,
            TimeInForce::Gtc,
            Timestamp(1),
        )
        .expect("ask");
    for i in 0..10 {
        let err = v3
            .submit_limit(
                &format!("FOK-{i}"),
                Side::Buy,
                5,
                10_000,
                TimeInForce::Fok,
                Timestamp(10 + i),
            )
            .expect_err("unfillable FOK");
        assert!(matches!(err, BridgeError::OrderBook(_)));
    }
    // Slab still has capacity for normal orders!
    let ok = v3
        .submit_limit(
            "GOOD",
            Side::Buy,
            1,
            10_000,
            TimeInForce::Gtc,
            Timestamp(30),
        )
        .expect("slab must not be exhausted by rejected FOKs");
    assert_eq!(ok.trade_count, 1);
}

#[test]
fn issue_54_contingent_cancel_does_not_collide_with_client_cl_ord_id() {
    let mut v = OrderBookVenue::try_new("AAPL", 2, 0, RegistryConfig::for_orders(16, [0x54; 16]))
        .expect("venue");

    // Client submits an order whose ClOrdId matches the orchestrator's default cancel format!
    let client_ord = v
        .submit_limit(
            "cxl-cxl-g1-1",
            Side::Buy,
            1,
            5_000,
            TimeInForce::Gtc,
            Timestamp(1),
        )
        .expect("client order");
    let a = v
        .submit_limit("A", Side::Sell, 10, 10_000, TimeInForce::Gtc, Timestamp(2))
        .expect("a");
    let b = v
        .submit_limit("B", Side::Sell, 10, 10_100, TimeInForce::Gtc, Timestamp(2))
        .expect("b");
    let gid = v
        .register_oco(a.order_key, b.order_key, OcoCancelPolicy::OnFirstFill)
        .expect("oco");

    let r = v
        .submit_limit("T", Side::Buy, 10, 10_000, TimeInForce::Gtc, Timestamp(3))
        .expect("OCO sibling cancel must not collide with client ClOrdId");
    assert_eq!(r.trade_count, 1);
    assert_eq!(
        v.view(a.order_key).expect("a").ord_status,
        OrdStatus::Filled
    );
    assert_eq!(
        v.view(b.order_key).expect("b").ord_status,
        OrdStatus::Canceled
    );
    assert_eq!(v.book().best_ask(), None);
    assert_eq!(
        v.contingent().get_group(gid).expect("g").status,
        GroupStatus::Completed
    );
    assert_eq!(
        v.view(client_ord.order_key).expect("c").ord_status,
        OrdStatus::New
    );

    // Custom prefix constructor is also available.
    let v_pref = OrderBookVenue::try_new_with_id_prefix(
        "AAPL",
        2,
        0,
        RegistryConfig::for_orders(8, [0x54; 16]),
        "sys",
    )
    .expect("prefixed venue");
    assert_eq!(v_pref.contingent().config().id_prefix, "sys");
}

#[test]
fn issue_55_day_and_gtd_deterministic_expiry_and_cascade() {
    let mut v = OrderBookVenue::try_new("AAPL", 2, 0, RegistryConfig::for_orders(16, [0x55; 16]))
        .expect("venue");

    // 1. Simulated clock: GTD with small synthetic timestamps must NOT be rejected by wall clock!
    let gtd = v
        .submit_limit_with_expiry(
            "GTD-SIM",
            Side::Sell,
            10,
            10_000,
            TimeInForce::Gtd,
            Some(Timestamp(10_000_000_000)),
            Timestamp(1_000_000_000),
        )
        .expect("GTD on simulated clock must succeed");
    assert_eq!(v.view(gtd.order_key).expect("v").ord_status, OrdStatus::New);
    assert_eq!(v.book().best_ask(), Some(10_000));

    // Crossing buy submitted AFTER GTD expiry -> GTD expires first, buy gets 0 trades!
    let buy = v
        .submit_limit(
            "BUY-LATE",
            Side::Buy,
            10,
            10_000,
            TimeInForce::Gtc,
            Timestamp(15_000_000_000),
        )
        .expect("buy");
    assert_eq!(buy.trade_count, 0);
    assert_eq!(
        v.view(gtd.order_key).expect("gtd").ord_status,
        OrdStatus::Expired
    );
    assert_eq!(v.book().best_ask(), None);
    assert_eq!(v.book().best_bid(), Some(10_000));

    // 2. DAY order with expire_at already in the past (by ts) is rejected immediately.
    let err = v
        .submit_limit_with_expiry(
            "DAY-PAST",
            Side::Sell,
            10,
            10_500,
            TimeInForce::Day,
            Some(Timestamp(10_000_000_000)),
            Timestamp(20_000_000_000),
        )
        .expect_err("DAY order with past expire_at must be rejected");
    assert!(matches!(err, BridgeError::Unsupported(_)));

    // 3. Explicit expire_due(now) expires a DAY order and cascades to its OCO group.
    let day_a = v
        .submit_limit_with_expiry(
            "DAY-A",
            Side::Sell,
            5,
            10_500,
            TimeInForce::Day,
            Some(Timestamp(30_000_000_000)),
            Timestamp(25_000_000_000),
        )
        .expect("day_a");
    let gtc_b = v
        .submit_limit(
            "GTC-B",
            Side::Sell,
            5,
            10_600,
            TimeInForce::Gtc,
            Timestamp(25_000_000_000),
        )
        .expect("gtc_b");
    let _gid = v
        .register_oco(
            day_a.order_key,
            gtc_b.order_key,
            OcoCancelPolicy::OnFirstFill,
        )
        .expect("oco");

    // Before expiry: nothing expires.
    let (c0, _) = v.expire_due(Timestamp(29_999_999_999)).expect("expire");
    assert!(c0.is_empty());
    assert_eq!(
        v.view(day_a.order_key).expect("a").ord_status,
        OrdStatus::New
    );

    // At expiry: DAY-A expires and is removed from the book.
    let _ = v.expire_due(Timestamp(30_000_000_000)).expect("expire");
    assert_eq!(
        v.view(day_a.order_key).expect("a").ord_status,
        OrdStatus::Expired
    );
    assert_eq!(v.book().best_ask(), Some(10_600));
}

#[test]
fn issue_56_non_crossing_preflight_fast_path_and_level_walking() {
    let mut v = OrderBookVenue::try_new("AAPL", 2, 0, RegistryConfig::for_orders(4096, [0x56; 16]))
        .expect("venue");

    // Populate 1,000 resting sell orders across distinct price levels.
    for i in 0..1_000u64 {
        v.submit_limit(
            &format!("ASK-{i}"),
            Side::Sell,
            1,
            20_000 + u128::from(i),
            TimeInForce::Gtc,
            Timestamp(1 + i),
        )
        .expect("ask");
    }

    // Submit 500 non-crossing buy orders below best ask (O(1) preflight fast path).
    for i in 0..500u64 {
        let out = v
            .submit_limit(
                &format!("BID-{i}"),
                Side::Buy,
                1,
                10_000,
                TimeInForce::Gtc,
                Timestamp(2_000 + i),
            )
            .expect("bid");
        assert_eq!(out.trade_count, 0);
    }

    // Crossing buy of 2 lots walks only the top 2 ask levels (20_000 and 20_001).
    let take = v
        .submit_limit(
            "TAKE-2",
            Side::Buy,
            2,
            20_001,
            TimeInForce::Gtc,
            Timestamp(3_000),
        )
        .expect("take");
    assert_eq!(take.trade_count, 2);
    assert_eq!(v.book().best_ask(), Some(20_002));
}

#[test]
fn eviction_enabled_allows_crossing_matches_beyond_max_execs_per_order() {
    let mut cfg = RegistryConfig::for_orders(16, [0xE1; 16]);
    cfg.max_execs_per_order = 1;
    cfg.allow_venue_ledger_eviction = true;
    let mut venue = OrderBookVenue::try_new("AAPL", 0, 0, cfg).expect("venue");

    // Rest a GTC sell of 2 at tick 100.
    let maker = venue
        .submit_limit("EV-M", Side::Sell, 2, 100, TimeInForce::Gtc, Timestamp(10))
        .expect("maker");

    // Two market buys of 1 each: both succeed under allow_venue_ledger_eviction = true.
    let b1 = venue
        .submit_market("EV-B1", Side::Buy, 1, Timestamp(20))
        .expect("b1");
    assert_eq!(b1.trade_count, 1);

    let b2 = venue
        .submit_market("EV-B2", Side::Buy, 1, Timestamp(30))
        .expect("b2");
    assert_eq!(b2.trade_count, 1);

    let mv = venue.view(maker.order_key).expect("maker view");
    assert_eq!(mv.ord_status, OrdStatus::Filled);
    assert_eq!(mv.cum_executed.mantissa(), 2);
    assert!(mv.history_incomplete);
    assert_eq!(venue.book().best_ask(), None);
}

#[test]
fn failed_calls_preserve_confirmed_expiry_events_for_exactly_once_delivery() {
    // 1. Pre-validation failure (empty ClOrdId) must not expire orders or drop events.
    let mut v1 = OrderBookVenue::try_new("AAPL", 0, 0, RegistryConfig::for_orders(16, [0xE2; 16]))
        .expect("venue");
    let a1 = v1
        .submit_limit_with_expiry(
            "GTD-A1",
            Side::Sell,
            1,
            100,
            TimeInForce::Gtd,
            Some(Timestamp(5)),
            Timestamp(1),
        )
        .expect("a1");
    let b1 = v1
        .submit_limit_with_expiry(
            "GTD-B1",
            Side::Sell,
            1,
            101,
            TimeInForce::Gtd,
            Some(Timestamp(5)),
            Timestamp(1),
        )
        .expect("b1");
    let g1 = v1
        .register_oco(a1.order_key, b1.order_key, OcoCancelPolicy::OnFirstFill)
        .expect("oco");

    let err = v1
        .submit_market("", Side::Buy, 1, Timestamp(5))
        .expect_err("empty id must fail");
    assert!(matches!(err, BridgeError::Id(_)));

    // Calling expire_due(5) delivers GroupCanceled exactly once.
    let (c_ev, _) = v1.expire_due(Timestamp(5)).expect("expire");
    assert_eq!(c_ev, vec![ContingentEvent::GroupCanceled { group_id: g1 }]);
    let (c_ev_again, _) = v1.expire_due(Timestamp(5)).expect("expire again");
    assert!(c_ev_again.is_empty());

    // 2. Post-validation failure (capacity rejection after expire_due_internal confirmed expiry)
    //    must buffer the confirmed expiry event and deliver it on the next expire_due call.
    let mut cfg = RegistryConfig::for_orders(2, [0xE3; 16]);
    cfg.max_execs_per_order = 1;
    let mut v2 = OrderBookVenue::try_new("AAPL", 0, 0, cfg).expect("venue");
    let a2 = v2
        .submit_limit_with_expiry(
            "GTD-A2",
            Side::Sell,
            1,
            100,
            TimeInForce::Gtd,
            Some(Timestamp(5)),
            Timestamp(1),
        )
        .expect("a2");
    let b2 = v2
        .submit_limit_with_expiry(
            "GTD-B2",
            Side::Sell,
            1,
            101,
            TimeInForce::Gtd,
            Some(Timestamp(5)),
            Timestamp(1),
        )
        .expect("b2");
    let g2 = v2
        .register_oco(a2.order_key, b2.order_key, OcoCancelPolicy::OnFirstFill)
        .expect("oco");

    // Slab has capacity 2 (both occupied by expired-but-unpurged a2 & b2): submit_market fails
    // AFTER expire_due_internal confirmed the OCO expiration!
    let err2 = v2
        .submit_market("MKT-CAP", Side::Buy, 1, Timestamp(5))
        .expect_err("slab full must fail");
    assert!(matches!(err2, BridgeError::Ordstate(_)));
    assert_eq!(
        v2.contingent().get_group(g2).expect("g2").status,
        GroupStatus::Canceled
    );

    // Next expire_due(5) MUST recover the buffered GroupCanceled event exactly once!
    let (c_ev2, _) = v2.expire_due(Timestamp(5)).expect("drain buffered expiry");
    assert_eq!(c_ev2, vec![ContingentEvent::GroupCanceled { group_id: g2 }]);
    let (c_ev2_again, _) = v2.expire_due(Timestamp(5)).expect("drain again");
    assert!(c_ev2_again.is_empty());
}

#[test]
fn degradable_history_zero_and_small_caps_match_venue_registry_contract() {
    // Case 1: allow_venue_ledger_eviction = true with 0/0/0 caps.
    let mut cfg_zero = RegistryConfig::for_orders(8, [0xE4; 16]);
    cfg_zero.allow_venue_ledger_eviction = true;
    cfg_zero.max_execs_per_order = 0;
    cfg_zero.max_ledger_entries = 0;
    cfg_zero.max_seen_reports = 0;
    let mut v_zero = OrderBookVenue::try_new("AAPL", 0, 0, cfg_zero).expect("venue 0/0/0");

    let maker = v_zero
        .submit_limit("Z-M", Side::Sell, 1, 100, TimeInForce::Gtc, Timestamp(1))
        .expect("maker");
    let taker = v_zero
        .submit_market("Z-T", Side::Buy, 1, Timestamp(2))
        .expect("taker must succeed under degradable history");
    assert_eq!(taker.trade_count, 1);
    let mv = v_zero.view(maker.order_key).expect("mv");
    assert_eq!(mv.ord_status, OrdStatus::Filled);
    assert!(mv.history_incomplete);
    let tv = v_zero.view(taker.order_key).expect("tv");
    assert_eq!(tv.ord_status, OrdStatus::Filled);
    assert!(tv.history_incomplete);

    // Case 2: allow_venue_ledger_eviction = true with 1/4/3 caps across 3 fills on one maker.
    let mut cfg_small = RegistryConfig::for_orders(8, [0xE5; 16]);
    cfg_small.allow_venue_ledger_eviction = true;
    cfg_small.max_execs_per_order = 1;
    cfg_small.max_ledger_entries = 4;
    cfg_small.max_seen_reports = 3;
    let mut v_small = OrderBookVenue::try_new("AAPL", 0, 0, cfg_small).expect("venue 1/4/3");

    let m3 = v_small
        .submit_limit("S-M3", Side::Sell, 3, 100, TimeInForce::Gtc, Timestamp(1))
        .expect("maker 3");
    for i in 1..=3u64 {
        let b = v_small
            .submit_market(&format!("S-B{i}"), Side::Buy, 1, Timestamp(10 + i))
            .expect("unit buy succeeds");
        assert_eq!(b.trade_count, 1);
    }
    let m3v = v_small.view(m3.order_key).expect("m3v");
    assert_eq!(m3v.ord_status, OrdStatus::Filled);
    assert_eq!(m3v.cum_executed.mantissa(), 3);
    assert!(m3v.history_incomplete);
}

#[test]
fn issue_73_preflight_exact_time_priority_and_randomized_book_registry_consistency() {
    // 1. Exact reproduction from #73 across 20 independent venues: zero divergence.
    for seed in 0..20u8 {
        let mut v =
            OrderBookVenue::try_new("AAPL", 2, 0, RegistryConfig::for_orders(256, [seed; 16]))
                .expect("venue");
        let a = v
            .submit_limit(
                "A",
                Side::Sell,
                1000,
                10_000,
                TimeInForce::Gtc,
                Timestamp(1),
            )
            .expect("A");
        for i in 0..8 {
            v.submit_limit(
                &format!("B{i}"),
                Side::Sell,
                1000,
                10_000,
                TimeInForce::Gtc,
                Timestamp(2),
            )
            .expect("B");
        }
        for i in 0..16u64 {
            v.submit_limit(
                &format!("T{i}"),
                Side::Buy,
                1,
                10_000,
                TimeInForce::Ioc,
                Timestamp(3 + i),
            )
            .expect("T0..T15");
        }
        // T16 must either trade cleanly against B0 (since A was unsolicited-canceled at 0 share)
        // and book vs registry MUST agree for A!
        let r = v
            .submit_limit("T16", Side::Buy, 1, 10_000, TimeInForce::Ioc, Timestamp(30))
            .expect("T16 trades against B0");
        assert_eq!(r.trade_count, 1);
        let view = v.view(a.order_key).expect("view A");
        let book_qty = v.book().get_order(a.book_id).map_or(0, |o| {
            o.visible_quantity().as_u64() + o.hidden_quantity().as_u64()
        });
        assert_eq!(book_qty as i64, view.leaves_qty.mantissa());
        assert_eq!(view.ord_status, OrdStatus::Canceled);
    }

    // 2. Randomized book-vs-registry invariant check across limit/IOC/FOK/GTD/iceberg/market,
    //    cancels, OCO, bracket, evaluate_stops, and expire_due.
    let mut state: u64 = 0xDEAD_BEEF_CAFE_0073;
    let mut next_rand = || -> u64 {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        state >> 16
    };

    let mut v = OrderBookVenue::try_new("AAPL", 2, 0, RegistryConfig::for_orders(1024, [0x73; 16]))
        .expect("venue");
    let mut tracked: Vec<(OrderKey, orderbook_rs::Id)> = Vec::new();
    let mut seq = 0u64;

    for step in 1..=300u64 {
        let ts = Timestamp(step * 10);
        let op = next_rand() % 10;
        let side = if next_rand() % 2 == 0 {
            Side::Buy
        } else {
            Side::Sell
        };
        let px = 9_995 + u128::from(next_rand() % 11);
        let qty = 1 + (next_rand() % 15);
        seq += 1;

        match op {
            0..=3 => {
                // GTC or GTD limit
                let res = if op == 3 {
                    v.submit_limit_with_expiry(
                        &format!("L{seq}"),
                        side,
                        qty,
                        px,
                        TimeInForce::Gtd,
                        Some(Timestamp(ts.0 + 50)),
                        ts,
                    )
                } else {
                    v.submit_limit(&format!("L{seq}"), side, qty, px, TimeInForce::Gtc, ts)
                };
                if let Ok(o) = res {
                    tracked.push((o.order_key, o.book_id));
                }
            }
            4 => {
                // IOC or FOK limit
                let tif = if next_rand() % 2 == 0 {
                    TimeInForce::Ioc
                } else {
                    TimeInForce::Fok
                };
                if let Ok(o) = v.submit_limit(&format!("I{seq}"), side, qty, px, tif, ts) {
                    tracked.push((o.order_key, o.book_id));
                }
            }
            5 => {
                // Iceberg
                let vis = 1 + (next_rand() % 4);
                let hid = 1 + (next_rand() % 12);
                if let Ok(o) = v.submit_iceberg(
                    &format!("ICE{seq}"),
                    side,
                    vis,
                    hid,
                    px,
                    TimeInForce::Gtc,
                    ts,
                ) {
                    tracked.push((o.order_key, o.book_id));
                }
            }
            6 => {
                // Market
                if let Ok(o) = v.submit_market(&format!("M{seq}"), side, qty, ts) {
                    tracked.push((o.order_key, o.book_id));
                }
            }
            7 => {
                // Cancel a random open order
                if !tracked.is_empty() {
                    let idx = (next_rand() as usize) % tracked.len();
                    let key = tracked[idx].0;
                    let _ = v.cancel_order(key, &format!("CXL{seq}"), ts);
                }
            }
            8 => {
                // Register bracket on a resting order if unbound
                if let Some(&(k, _)) = tracked
                    .iter()
                    .rev()
                    .find(|&&(k, _)| v.contingent().group_for_order(k).is_none())
                {
                    let tp = child_limit(&format!("TP{seq}"), "AAPL", Side::Sell, 5, 10_010);
                    let sl = ChildOrderSpec {
                        cl_ord_id: ClOrdId::try_new(format!("SL{seq}").as_bytes()).unwrap(),
                        instrument_id: InstrumentId::try_new(b"AAPL").unwrap(),
                        side: Side::Sell,
                        ord_type: OrdType::Stop,
                        tif: TimeInForce::Gtc,
                        term_price_scale: 2,
                        term_qty_scale: 0,
                        qty: NonZeroQty::try_new(5, 0).unwrap(),
                        limit_px: None,
                        stop_px: Some(Price::try_new(9_990, 2).unwrap()),
                        expire_at: None,
                        exec_inst: ExecInstFlags::NONE,
                        display_qty: None,
                        min_qty: None,
                        price_spec: PriceSpec::None,
                        user_data: UserData(0),
                    };
                    let _ = v.register_bracket(
                        k,
                        tp,
                        sl,
                        TriggerPolicy::OnFirstFill,
                        OcoCancelPolicy::OnFirstFill,
                    );
                }
            }
            _ => {
                let _ = v.evaluate_stops(px, ts);
                let _ = v.expire_due(ts);
            }
        }

        // Verify book quantity == registry leaves_qty for EVERY tracked non-stop order!
        for &(key, ob_id) in &tracked {
            let Ok(view) = v.view(key) else {
                continue;
            };
            if matches!(view.ord_type, OrdType::Stop | OrdType::StopLimit) && !view.is_triggered {
                continue;
            }
            let book_qty = v.book().get_order(ob_id).map_or(0, |o| {
                o.visible_quantity().as_u64() + o.hidden_quantity().as_u64()
            });
            assert_eq!(
                book_qty as i64,
                view.leaves_qty.mantissa(),
                "step {step}: book/registry divergence for {key:?} (status={:?})",
                view.ord_status
            );
        }
    }
}

#[test]
fn issue_74_failed_bracket_child_skips_sibling_and_leaves_no_orphan() {
    let mut v = OrderBookVenue::try_new("AAPL", 2, 0, RegistryConfig::for_orders(64, [0x74; 16]))
        .expect("venue");
    // Occupy "TP" ClOrdId so bracket TP submission collides and fails.
    v.submit_limit("TP", Side::Sell, 1, 500, TimeInForce::Gtc, Timestamp(1))
        .expect("collide");
    let e = v
        .submit_limit("E", Side::Buy, 100, 100, TimeInForce::Gtc, Timestamp(1))
        .expect("entry");
    let tp = child_limit("TP", "AAPL", Side::Sell, 100, 110);
    let sl = ChildOrderSpec {
        cl_ord_id: ClOrdId::try_new(b"SL").unwrap(),
        instrument_id: InstrumentId::try_new(b"AAPL").unwrap(),
        side: Side::Sell,
        ord_type: OrdType::Stop,
        tif: TimeInForce::Gtc,
        term_price_scale: 2,
        term_qty_scale: 0,
        qty: NonZeroQty::try_new(100, 0).unwrap(),
        limit_px: None,
        stop_px: Some(Price::try_new(90, 2).unwrap()),
        expire_at: None,
        exec_inst: ExecInstFlags::NONE,
        display_qty: None,
        min_qty: None,
        price_spec: PriceSpec::None,
        user_data: UserData(0),
    };
    let g = v
        .register_bracket(
            e.order_key,
            tp,
            sl,
            TriggerPolicy::OnFirstFill,
            OcoCancelPolicy::OnFirstFill,
        )
        .expect("bracket");

    // Partial entry fill triggers bracket; TP fails, SL MUST NOT be submitted!
    let s = v
        .submit_market("S1", Side::Sell, 5, Timestamp(2))
        .expect("partial fill");
    assert_eq!(s.trade_count, 1);
    assert_eq!(v.pending_stop_count(), 0);
    assert_eq!(
        v.contingent().get_group(g).expect("g").status,
        GroupStatus::UnprotectedPosition
    );
    assert!(s.contingent_events.iter().any(|ev| matches!(
        ev,
        ContingentEvent::UnprotectedPosition {
            group_id,
            executed_qty,
            ..
        } if *group_id == g && executed_qty.mantissa() == 5
    )));
    v.purge_terminal_contingent_group(g)
        .expect("terminal group is purgeable");

    // Evaluating stops at 90 does nothing because no orphan SL was submitted.
    v.submit_limit("BID", Side::Buy, 50, 89, TimeInForce::Gtc, Timestamp(3))
        .expect("bid");
    let (c_ev, _) = v.evaluate_stops(90, Timestamp(4)).expect("eval stops");
    assert!(c_ev.is_empty());
    assert_eq!(v.book().best_bid(), Some(89));
}

#[test]
fn issue_76_exhausted_maker_unfreezes_level_iceberg_replenishes_display_qty_and_deferred_stop_reports()
 {
    // 1. Exhausted maker (16 partial fills) is unsolicited-canceled and does NOT freeze the level.
    let mut v1 = OrderBookVenue::try_new("X", 0, 0, RegistryConfig::for_orders(64, [9; 16]))
        .expect("venue 1");
    let a = v1
        .submit_limit("A", Side::Sell, 1000, 100, TimeInForce::Gtc, Timestamp(1))
        .expect("A");
    let b = v1
        .submit_limit("B", Side::Sell, 100, 100, TimeInForce::Gtc, Timestamp(2))
        .expect("B");
    for i in 0..19u64 {
        let r = v1
            .submit_limit(
                &format!("T{i}"),
                Side::Buy,
                1,
                100,
                TimeInForce::Ioc,
                Timestamp(3 + i),
            )
            .expect("takers must never be blocked by exhausted maker");
        assert_eq!(r.trade_count, 1);
        v1.purge_terminal_order(r.order_key, true, Timestamp(3 + i))
            .expect("purge taker");
    }
    let mk = v1
        .submit_market("MK", Side::Buy, 1, Timestamp(50))
        .expect("market buy succeeds");
    assert_eq!(mk.trade_count, 1);
    assert_eq!(
        v1.view(a.order_key).expect("A").ord_status,
        OrdStatus::Canceled
    );
    assert_eq!(v1.view(a.order_key).expect("A").cum_executed.mantissa(), 16);
    assert_eq!(v1.view(b.order_key).expect("B").cum_executed.mantissa(), 4);

    // 2. Iceberg replenishes to its display_qty (not 1 lot after a partial hit).
    let mut v2 = OrderBookVenue::try_new("X", 0, 0, RegistryConfig::for_orders(64, [10; 16]))
        .expect("venue 2");
    let ice = v2
        .submit_iceberg(
            "ICE",
            Side::Sell,
            10,
            1000,
            100,
            TimeInForce::Gtc,
            Timestamp(1),
        )
        .expect("iceberg");
    let m1 = v2
        .submit_market("M1", Side::Buy, 9, Timestamp(2))
        .expect("M1");
    assert_eq!(m1.trade_count, 1);
    // M2 buys 12: consumes remaining 1 visible, replenishes 10 (display_qty), consumes 10,
    // replenishes 10, consumes 1 -> 3 trades (NOT 12 one-lot trades)!
    let m2 = v2
        .submit_market("M2", Side::Buy, 12, Timestamp(3))
        .expect("M2");
    assert_eq!(m2.trade_count, 3);
    // M3 buys 40: consumes 9 + 10 + 10 + 10 + 1 -> 5 trades and succeeds cleanly!
    let m3 = v2
        .submit_market("M3", Side::Buy, 40, Timestamp(4))
        .expect("M3");
    assert_eq!(m3.trade_count, 5);
    assert_eq!(
        v2.view(ice.order_key).expect("ice").cum_executed.mantissa(),
        61
    );

    // 3. Crossed stop deferred by capacity preflight emits StopTriggerDeferred.
    let mut v3 = OrderBookVenue::try_new("X", 0, 0, RegistryConfig::for_orders(64, [11; 16]))
        .expect("venue 3");
    let e = v3
        .submit_limit("E", Side::Buy, 40, 100, TimeInForce::Gtc, Timestamp(1))
        .expect("entry");
    let tp = ChildOrderSpec {
        cl_ord_id: ClOrdId::try_new(b"TP").unwrap(),
        instrument_id: InstrumentId::try_new(b"X").unwrap(),
        side: Side::Sell,
        ord_type: OrdType::Limit,
        tif: TimeInForce::Gtc,
        term_price_scale: 0,
        term_qty_scale: 0,
        qty: NonZeroQty::try_new(40, 0).unwrap(),
        limit_px: Some(Price::try_new(110, 0).unwrap()),
        stop_px: None,
        expire_at: None,
        exec_inst: ExecInstFlags::NONE,
        display_qty: None,
        min_qty: None,
        price_spec: PriceSpec::None,
        user_data: UserData(0),
    };
    let sl = ChildOrderSpec {
        cl_ord_id: ClOrdId::try_new(b"SL").unwrap(),
        instrument_id: InstrumentId::try_new(b"X").unwrap(),
        side: Side::Sell,
        ord_type: OrdType::Stop,
        tif: TimeInForce::Gtc,
        term_price_scale: 0,
        term_qty_scale: 0,
        qty: NonZeroQty::try_new(40, 0).unwrap(),
        limit_px: None,
        stop_px: Some(Price::try_new(90, 0).unwrap()),
        expire_at: None,
        exec_inst: ExecInstFlags::NONE,
        display_qty: None,
        min_qty: None,
        price_spec: PriceSpec::None,
        user_data: UserData(0),
    };
    let g = v3
        .register_bracket(
            e.order_key,
            tp,
            sl,
            TriggerPolicy::OnFullFill,
            OcoCancelPolicy::OnFirstFill,
        )
        .expect("bracket");
    v3.submit_limit("F", Side::Sell, 40, 100, TimeInForce::Gtc, Timestamp(2))
        .expect("fill");
    for i in 0..20 {
        v3.submit_limit(
            &format!("BID{i}"),
            Side::Buy,
            1,
            89,
            TimeInForce::Gtc,
            Timestamp(3),
        )
        .expect("bid");
    }
    v3.submit_limit("UB", Side::Buy, 1, 90, TimeInForce::Gtc, Timestamp(4))
        .expect("ub");
    let t = v3
        .submit_limit("US", Side::Sell, 1, 90, TimeInForce::Gtc, Timestamp(5))
        .expect("us");
    assert!(t.contingent_events.iter().any(|ev| matches!(
        ev,
        ContingentEvent::StopTriggerDeferred { group_id, .. } if *group_id == g
    )));
    assert_eq!(v3.pending_stop_count(), 1);

    let (ev, _) = v3.evaluate_stops(85, Timestamp(6)).expect("eval stops");
    assert!(ev.iter().any(|e| matches!(
        e,
        ContingentEvent::StopTriggerDeferred { group_id, .. } if *group_id == g
    )));
    assert_eq!(v3.pending_stop_count(), 1);
}

#[test]
fn issue_77_register_contingent_evaluates_already_executed_orders() {
    // 1. Marketable entry fills on submit_limit, then register_bracket immediately submits exits.
    let mut v = OrderBookVenue::try_new("AAPL", 2, 0, RegistryConfig::for_orders(64, [0x77; 16]))
        .expect("venue");
    v.submit_limit("ASK", Side::Sell, 10, 100, TimeInForce::Gtc, Timestamp(1))
        .expect("ask");
    let e = v
        .submit_limit("E", Side::Buy, 10, 100, TimeInForce::Gtc, Timestamp(2))
        .expect("entry fills");
    assert_eq!(
        v.view(e.order_key).expect("e").ord_status,
        OrdStatus::Filled
    );

    let tp = child_limit("TP", "AAPL", Side::Sell, 10, 110);
    let sl = ChildOrderSpec {
        cl_ord_id: ClOrdId::try_new(b"SL").unwrap(),
        instrument_id: InstrumentId::try_new(b"AAPL").unwrap(),
        side: Side::Sell,
        ord_type: OrdType::Stop,
        tif: TimeInForce::Gtc,
        term_price_scale: 2,
        term_qty_scale: 0,
        qty: NonZeroQty::try_new(10, 0).unwrap(),
        limit_px: None,
        stop_px: Some(Price::try_new(90, 2).unwrap()),
        expire_at: None,
        exec_inst: ExecInstFlags::NONE,
        display_qty: None,
        min_qty: None,
        price_spec: PriceSpec::None,
        user_data: UserData(0),
    };
    let g = v
        .register_bracket(
            e.order_key,
            tp,
            sl,
            TriggerPolicy::OnFullFill,
            OcoCancelPolicy::OnFirstFill,
        )
        .expect("register bracket");
    assert_eq!(
        v.contingent().get_group(g).expect("g").status,
        GroupStatus::Active
    );
    assert_eq!(v.pending_stop_count(), 1);
    let (reg_c_ev, _) = v.drain_pending_events();
    assert!(reg_c_ev.iter().any(|ev| matches!(
        ev,
        ContingentEvent::GroupTriggered { group_id, .. } if *group_id == g
    )));

    // Resting bid at 80 lets SL execute when evaluate_stops(80) runs.
    v.submit_limit("BID", Side::Buy, 10, 80, TimeInForce::Gtc, Timestamp(3))
        .expect("bid");
    let (ev, _) = v.evaluate_stops(80, Timestamp(4)).expect("eval stops");
    assert!(ev.contains(&ContingentEvent::GroupCompleted { group_id: g }));
    assert_eq!(
        v.contingent().get_group(g).expect("g").status,
        GroupStatus::Completed
    );
    v.purge_terminal_contingent_group(g).expect("purge group");
    v.purge_terminal_order(e.order_key, true, Timestamp(5))
        .expect("purge entry");

    // 2. register_oco when one leg already has fills immediately cancels sibling.
    let a = v
        .submit_limit(
            "OCO-A",
            Side::Sell,
            10,
            200,
            TimeInForce::Gtc,
            Timestamp(10),
        )
        .expect("a");
    let b = v
        .submit_limit(
            "OCO-B",
            Side::Sell,
            10,
            210,
            TimeInForce::Gtc,
            Timestamp(10),
        )
        .expect("b");
    v.submit_limit("HIT-A", Side::Buy, 5, 200, TimeInForce::Ioc, Timestamp(11))
        .expect("hit a");
    let _g_oco = v
        .register_oco(a.order_key, b.order_key, OcoCancelPolicy::OnFirstFill)
        .expect("register oco");
    assert_eq!(
        v.view(b.order_key).expect("b").ord_status,
        OrdStatus::Canceled
    );
}

#[test]
fn issue_88_registry_order_rejects_and_zero_price_return_order_rejected() {
    let mut v = OrderBookVenue::try_new("AAPL", 2, 0, RegistryConfig::for_orders(64, [0x88; 16]))
        .expect("venue");

    let _first = v
        .submit_limit("DUP", Side::Sell, 10, 100, TimeInForce::Gtc, Timestamp(1))
        .expect("first");
    // Duplicate ClOrdId -> OrderRejected(DuplicateOrder)
    let err_dup = v
        .submit_limit("DUP", Side::Sell, 10, 100, TimeInForce::Gtc, Timestamp(2))
        .expect_err("duplicate id");
    assert!(matches!(
        err_dup,
        BridgeError::OrderRejected(OrdRejReason::DuplicateOrder)
    ));

    // Limit qty 0 -> OrderRejected(InvalidOrderParams)
    let err_l0 = v
        .submit_limit("L0", Side::Sell, 0, 100, TimeInForce::Gtc, Timestamp(3))
        .expect_err("limit qty 0");
    assert!(matches!(
        err_l0,
        BridgeError::OrderRejected(OrdRejReason::InvalidOrderParams)
    ));

    // Market qty 0 -> OrderRejected(InvalidOrderParams)
    let err_m0 = v
        .submit_market("M0", Side::Buy, 0, Timestamp(4))
        .expect_err("market qty 0");
    assert!(matches!(
        err_m0,
        BridgeError::OrderRejected(OrdRejReason::InvalidOrderParams)
    ));

    // Limit price 0 -> OrderRejected(InvalidOrderParams)
    let err_p0 = v
        .submit_limit("P0", Side::Sell, 10, 0, TimeInForce::Gtc, Timestamp(5))
        .expect_err("price 0");
    assert!(matches!(
        err_p0,
        BridgeError::OrderRejected(OrdRejReason::InvalidOrderParams)
    ));
}

#[test]
fn issue_89_crossing_preflight_bounded_iceberg_and_stop_index_performance() {
    // 1. Unbounded iceberg preflight loop now terminates immediately after exceeding
    //    max_execs_per_order (16) even with 300,000,000 hidden lots!
    let mut v = OrderBookVenue::try_new("AAPL", 0, 0, RegistryConfig::for_orders(64, [0x89; 16]))
        .expect("venue");
    v.submit_iceberg(
        "ICE-HUGE",
        Side::Sell,
        1,
        300_000_000,
        100,
        TimeInForce::Gtc,
        Timestamp(1),
    )
    .expect("iceberg");
    let start = std::time::Instant::now();
    let err = v
        .submit_market("M", Side::Buy, 300_000_000, Timestamp(2))
        .expect_err("must reject taker_execution_ledger");
    let elapsed = start.elapsed();
    assert!(matches!(
        err,
        BridgeError::Ordstate(OrdstateError::Storage(
            StorageError::LedgerCapacityExceeded {
                resource: "taker_execution_ledger"
            }
        ))
    ));
    assert!(
        elapsed.as_millis() < 200,
        "iceberg preflight must short-circuit in microseconds, took {elapsed:?}"
    );
}

#[test]
fn issue_101_iceberg_preflight_fifo_preserves_last_replenishment_order() {
    let mut cfg = RegistryConfig::for_orders(16, [0xA1; 16]);
    cfg.max_execs_per_order = 3;
    cfg.allow_venue_ledger_eviction = false;

    let mut v = OrderBookVenue::try_new("AAPL", 0, 0, cfg).expect("venue");

    let a = v
        .submit_iceberg(
            "ICE-A",
            Side::Sell,
            1,
            5,
            100,
            TimeInForce::Gtc,
            Timestamp(1),
        )
        .expect("iceberg A");
    let b = v
        .submit_iceberg(
            "ICE-B",
            Side::Sell,
            1,
            5,
            100,
            TimeInForce::Gtc,
            Timestamp(2),
        )
        .expect("iceberg B");

    // First 3-unit sweep executes A (1), B (1), A (1). Final book priority is [B, A].
    let s1 = v
        .submit_market("BUY-1", Side::Buy, 3, Timestamp(3))
        .expect("first 3-unit sweep");
    assert_eq!(s1.trade_count, 3);
    assert_eq!(
        v.registry()
            .get_order(a.order_key)
            .expect("A")
            .cum_executed
            .mantissa(),
        2
    );
    assert_eq!(
        v.registry()
            .get_order(b.order_key)
            .expect("B")
            .cum_executed
            .mantissa(),
        1
    );

    // Second 3-unit sweep executes B (1), A (1), B (1) -> both makers hit cap 3 cleanly.
    let s2 = v
        .submit_market("BUY-2", Side::Buy, 3, Timestamp(4))
        .expect("second 3-unit sweep must fit max_execs_per_order = 3");
    assert_eq!(s2.trade_count, 3);
    assert_eq!(
        v.registry()
            .get_order(a.order_key)
            .expect("A")
            .cum_executed
            .mantissa(),
        3
    );
    assert_eq!(
        v.registry()
            .get_order(b.order_key)
            .expect("B")
            .cum_executed
            .mantissa(),
        3
    );

    // Strict atomic rejection still holds when a sweep actually exceeds remaining capacity:
    // rest C (vis=1, hid=5) with cap 3 and attempt a 4-unit market buy.
    let c = v
        .submit_iceberg(
            "ICE-C",
            Side::Sell,
            1,
            5,
            100,
            TimeInForce::Gtc,
            Timestamp(5),
        )
        .expect("iceberg C");
    let err = v
        .submit_market("BUY-OVER", Side::Buy, 4, Timestamp(6))
        .expect_err("4-unit sweep against single 1-lot iceberg must exceed cap 3");
    assert!(matches!(
        err,
        BridgeError::Ordstate(OrdstateError::Storage(
            StorageError::LedgerCapacityExceeded {
                resource: "taker_execution_ledger" | "maker_execution_ledger"
            }
        ))
    ));
    assert_eq!(
        v.registry()
            .get_order(c.order_key)
            .expect("C untouched")
            .cum_executed
            .mantissa(),
        0
    );
}

#[test]
fn issue_113_passive_submit_and_crossing_ioc_scale_sublinearly_with_level_depth() {
    use std::time::Instant;

    let measure = |n: u32| -> (std::time::Duration, std::time::Duration) {
        let cfg = RegistryConfig::for_orders(n + 2_000, [7; 16]);
        let mut v = OrderBookVenue::try_new("X", 0, 0, cfg).expect("venue");
        for i in 0..n {
            v.submit_limit(
                &format!("M{i}"),
                Side::Sell,
                10,
                100,
                TimeInForce::Gtc,
                Timestamp(1),
            )
            .expect("rest");
        }
        let t_passive = Instant::now();
        for i in 0..50u32 {
            v.submit_limit(
                &format!("JOIN{i}"),
                Side::Sell,
                10,
                100,
                TimeInForce::Gtc,
                Timestamp(2),
            )
            .expect("join level");
        }
        let passive_elapsed = t_passive.elapsed();

        let t_ioc = Instant::now();
        for i in 0..20u32 {
            v.submit_limit(
                &format!("IOC{i}"),
                Side::Buy,
                1,
                100,
                TimeInForce::Ioc,
                Timestamp(3),
            )
            .expect("ioc");
        }
        let ioc_elapsed = t_ioc.elapsed();
        (passive_elapsed, ioc_elapsed)
    };

    let (p_small, ioc_small) = measure(500);
    let (p_large, ioc_large) = measure(10_000);

    // 20x deeper level must NOT produce a 20x linear slowdown (previously ~10x-20x slower).
    // Allow generous 6x headroom for debug-mode / CI jitter while catching O(N) regressions.
    assert!(
        p_large
            <= p_small
                .saturating_mul(6)
                .max(std::time::Duration::from_millis(25)),
        "passive submit scaled linearly with level depth: small={p_small:?}, large={p_large:?}"
    );
    assert!(
        ioc_large
            <= ioc_small
                .saturating_mul(6)
                .max(std::time::Duration::from_millis(25)),
        "crossing IOC scaled linearly with level depth: small={ioc_small:?}, large={ioc_large:?}"
    );
}

#[test]
fn issue_114_bracket_immediate_exit_fill_and_multileg_seeding_and_oco_policy_violation() {
    // 1. Bracket: first exit fills completely at submission -> sibling is NOT submitted.
    let mut v =
        OrderBookVenue::try_new("X", 2, 0, RegistryConfig::for_orders(64, [7; 16])).expect("venue");
    v.submit_limit("BID", Side::Buy, 100, 95, TimeInForce::Gtc, Timestamp(1))
        .expect("bid");
    let e = v
        .submit_limit("E", Side::Buy, 10, 100, TimeInForce::Gtc, Timestamp(2))
        .expect("entry");
    let tp = child_limit("TP", "X", Side::Sell, 10, 95);
    let sl = child_limit("SL", "X", Side::Sell, 10, 95);
    let g = v
        .register_bracket(
            e.order_key,
            tp,
            sl,
            TriggerPolicy::OnFullFill,
            OcoCancelPolicy::OnFirstFill,
        )
        .expect("register bracket");
    let h = v
        .submit_limit("H", Side::Sell, 10, 100, TimeInForce::Ioc, Timestamp(3))
        .expect("hit entry");

    let grp = v.contingent().get_group(g).expect("group");
    assert_eq!(grp.status, GroupStatus::Completed);
    assert!(
        !h.contingent_events
            .iter()
            .any(|ev| matches!(ev, ContingentEvent::DualFillAnomaly { .. })),
        "must not emit DualFillAnomaly: {:?}",
        h.contingent_events
    );
    assert!(
        h.contingent_events
            .iter()
            .any(|ev| matches!(ev, ContingentEvent::GroupCompleted { group_id } if *group_id == g))
    );
    // Entry bought 10, TP sold 10, SL was never submitted.
    assert_eq!(grp.legs[0].cum_executed.mantissa(), 10);
    assert_eq!(grp.legs[1].cum_executed.mantissa(), 10);
    assert_eq!(grp.legs[2].order_key, None);
    assert_eq!(grp.legs[2].cum_executed.mantissa(), 0);

    // 2. register_multileg with a leg that is already filled seeds it, completes, and purges cleanly.
    let mut v2 =
        OrderBookVenue::try_new("X", 0, 0, RegistryConfig::for_orders(64, [7; 16])).expect("v2");
    let a = v2
        .submit_limit("ML-A", Side::Sell, 10, 100, TimeInForce::Gtc, Timestamp(10))
        .expect("ml a");
    let b = v2
        .submit_limit("ML-B", Side::Buy, 10, 90, TimeInForce::Gtc, Timestamp(10))
        .expect("ml b");
    v2.submit_limit("HIT-A", Side::Buy, 10, 100, TimeInForce::Ioc, Timestamp(11))
        .expect("hit a");
    let inst_x = InstrumentId::try_new(b"X").expect("inst");
    let ml_id = v2
        .register_multileg(&[
            MultiLegLegSpec {
                order_key: a.order_key,
                instrument_id: inst_x,
                side: Side::Sell,
                ratio: 1,
                target_qty: NonZeroQty::try_new(10, 0).expect("q"),
            },
            MultiLegLegSpec {
                order_key: b.order_key,
                instrument_id: inst_x,
                side: Side::Buy,
                ratio: 1,
                target_qty: NonZeroQty::try_new(10, 0).expect("q"),
            },
        ])
        .expect("register multileg");
    v2.submit_limit("HIT-B", Side::Sell, 10, 90, TimeInForce::Ioc, Timestamp(12))
        .expect("hit b");
    assert_eq!(
        v2.multileg().get(ml_id).expect("ml").status,
        MultiLegStatus::Filled
    );
    v2.purge_terminal_multileg(ml_id).expect("purge multileg");
    v2.purge_terminal_order(a.order_key, true, Timestamp(13))
        .expect("purge A");
    v2.purge_terminal_order(b.order_key, true, Timestamp(13))
        .expect("purge B");

    // 3. register_oco with both legs already partially filled under OnFirstFill fails and touches nothing.
    let mut v3 =
        OrderBookVenue::try_new("X", 0, 0, RegistryConfig::for_orders(64, [7; 16])).expect("v3");
    let oa = v3
        .submit_limit(
            "OCO-A",
            Side::Sell,
            10,
            100,
            TimeInForce::Gtc,
            Timestamp(20),
        )
        .expect("oco a");
    let ob = v3
        .submit_limit("OCO-B", Side::Buy, 10, 90, TimeInForce::Gtc, Timestamp(20))
        .expect("oco b");
    v3.submit_limit("HIT-OA", Side::Buy, 5, 100, TimeInForce::Ioc, Timestamp(21))
        .expect("hit oa");
    v3.submit_limit("HIT-OB", Side::Sell, 5, 90, TimeInForce::Ioc, Timestamp(22))
        .expect("hit ob");
    let oco_err = v3
        .register_oco(oa.order_key, ob.order_key, OcoCancelPolicy::OnFirstFill)
        .expect_err("register_oco on policy-violating legs must fail");
    assert!(matches!(oco_err, BridgeError::Unsupported(_)));
    assert_eq!(
        v3.view(oa.order_key).expect("oa").ord_status,
        OrdStatus::PartiallyFilled
    );
    assert_eq!(
        v3.view(ob.order_key).expect("ob").ord_status,
        OrdStatus::PartiallyFilled
    );
    assert_eq!(v3.book().best_ask(), Some(100));
    assert_eq!(v3.book().best_bid(), Some(90));
}

#[test]
fn issue_115_passive_limit_rejected_when_shared_ledger_pool_exhausted() {
    let mut c = RegistryConfig::for_orders(64, [7; 16]);
    c.max_ledger_entries = 8; // room for 4 trades (2 ledger entries per trade)
    let mut v = OrderBookVenue::try_new("X", 0, 0, c).expect("venue");

    let _rest = v
        .submit_limit("REST", Side::Sell, 50, 120, TimeInForce::Gtc, Timestamp(1))
        .expect("rest");
    let _mk = v
        .submit_limit("MK", Side::Sell, 100, 100, TimeInForce::Gtc, Timestamp(1))
        .expect("mk");
    for i in 0..4u64 {
        v.submit_market(&format!("T{i}"), Side::Buy, 1, Timestamp(2 + i))
            .expect("trade");
    }

    // Shared ledger pool is now exhausted (8/8 used). A new passive limit order must fail
    // atomically with LedgerCapacityExceeded instead of returning Ok and canceling itself.
    let err = v
        .submit_limit(
            "PASSIVE",
            Side::Buy,
            10,
            50,
            TimeInForce::Gtc,
            Timestamp(20),
        )
        .expect_err("passive order with exhausted ledger pool must fail");
    assert!(matches!(
        err,
        BridgeError::Ordstate(OrdstateError::Storage(
            StorageError::LedgerCapacityExceeded {
                resource: "ledger_entries"
            }
        ))
    ));
    assert_eq!(v.book().best_bid(), None);
}

#[test]
fn issue_126_register_multileg_prevalidates_seed_scale_atomically() {
    let mut v = OrderBookVenue::try_new("X", 0, 12, RegistryConfig::for_orders(32, [0xC6; 16]))
        .expect("venue");
    let a = v
        .submit_limit("ML-A", Side::Sell, 2, 100, TimeInForce::Gtc, Timestamp(1))
        .expect("sell A");
    let b = v
        .submit_market("ML-B", Side::Buy, 1, Timestamp(2))
        .expect("buy B");
    assert_eq!(b.trade_count, 1);

    let inst = InstrumentId::try_new(b"X").expect("inst");
    // Unwidenable target_qty (i64::MAX at scale 0 vs cum_executed at scale 12) must fail
    // BEFORE binding any legs.
    let err = v
        .register_multileg(&[
            MultiLegLegSpec {
                order_key: a.order_key,
                instrument_id: inst,
                side: Side::Sell,
                ratio: 1,
                target_qty: NonZeroQty::try_new(i64::MAX, 0).expect("max"),
            },
            MultiLegLegSpec {
                order_key: b.order_key,
                instrument_id: inst,
                side: Side::Buy,
                ratio: 1,
                target_qty: NonZeroQty::try_new(1, 12).expect("one"),
            },
        ])
        .expect_err("scale overflow must fail");
    assert!(matches!(
        err,
        BridgeError::MultiLeg(ordstate_contingent::MultiLegError::ScaleMismatch {
            expected: 0,
            found: 12
        })
    ));
    assert_eq!(v.multileg().multi_leg_for_order(a.order_key), None);
    assert_eq!(v.multileg().multi_leg_for_order(b.order_key), None);

    // Retrying with corrected target_qty must succeed and seed pre-existing fills cleanly.
    let ml_id = v
        .register_multileg(&[
            MultiLegLegSpec {
                order_key: a.order_key,
                instrument_id: inst,
                side: Side::Sell,
                ratio: 1,
                target_qty: NonZeroQty::try_new(2, 12).expect("two"),
            },
            MultiLegLegSpec {
                order_key: b.order_key,
                instrument_id: inst,
                side: Side::Buy,
                ratio: 1,
                target_qty: NonZeroQty::try_new(1, 12).expect("one"),
            },
        ])
        .expect("corrected retry must succeed");
    assert_eq!(v.multileg().multi_leg_for_order(a.order_key), Some(ml_id));
    assert_eq!(v.multileg().multi_leg_for_order(b.order_key), Some(ml_id));
    let ml = v.multileg().get(ml_id).expect("ml");
    assert_eq!(ml.legs[0].cum_qty_raw, 1);
    assert_eq!(ml.legs[1].cum_qty_raw, 1);
}

#[test]
fn issue_131_degraded_bracket_places_stop_loss_and_nested_stop_cascade_binds_child() {
    let make_child = |cl_id: &str,
                      side: Side,
                      ord_type: OrdType,
                      tif: TimeInForce,
                      price_scale: u8,
                      qty: i64,
                      limit_px: Option<i64>,
                      stop_px: Option<i64>| ChildOrderSpec {
        cl_ord_id: ClOrdId::try_new(cl_id.as_bytes()).expect("cl"),
        instrument_id: InstrumentId::try_new(b"X").expect("inst"),
        side,
        ord_type,
        tif,
        term_price_scale: price_scale,
        term_qty_scale: 0,
        qty: NonZeroQty::try_new(qty, 0).expect("qty"),
        limit_px: limit_px.map(|p| Price::try_new(p, price_scale).expect("px")),
        stop_px: stop_px.map(|p| Price::try_new(p, price_scale).expect("spx")),
        expire_at: None,
        exec_inst: ExecInstFlags::NONE,
        display_qty: None,
        min_qty: None,
        price_spec: PriceSpec::None,
        user_data: UserData(0),
    };

    // 1a. First exit (IOC TP) closes unfilled -> Degraded, SL must still be submitted & bound.
    {
        let mut v =
            OrderBookVenue::try_new("X", 2, 0, RegistryConfig::for_orders(64, [7; 16])).unwrap();
        let e = v
            .submit_limit("E", Side::Buy, 10, 100, TimeInForce::Gtc, Timestamp(2))
            .unwrap();
        let tp = make_child(
            "TP",
            Side::Sell,
            OrdType::Limit,
            TimeInForce::Ioc,
            2,
            10,
            Some(95),
            None,
        );
        let sl = make_child(
            "SL",
            Side::Sell,
            OrdType::Stop,
            TimeInForce::Gtc,
            2,
            10,
            None,
            Some(90),
        );
        let g = v
            .register_bracket(
                e.order_key,
                tp,
                sl,
                TriggerPolicy::OnFullFill,
                OcoCancelPolicy::OnFirstFill,
            )
            .unwrap();
        let hit = v
            .submit_limit("H", Side::Sell, 10, 100, TimeInForce::Ioc, Timestamp(3))
            .unwrap();
        assert!(hit.contingent_events.iter().any(|ev| matches!(
            ev,
            ContingentEvent::ProtectiveLegClosed {
                group_id,
                role: LegRole::TakeProfit,
                ..
            } if *group_id == g
        )));
        let grp = v.contingent().get_group(g).expect("group");
        assert_eq!(grp.status, GroupStatus::Degraded);
        assert!(
            grp.legs[2].order_key.is_some(),
            "stop loss must be submitted and bound when TP closes unfilled"
        );
        assert_eq!(v.pending_stop_count(), 1);
    }

    // 1b. First exit (IOC TP) fills 4 of 10 and closes under OnFullFill -> Degraded, SL bound.
    {
        let mut v =
            OrderBookVenue::try_new("X", 2, 0, RegistryConfig::for_orders(64, [8; 16])).unwrap();
        v.submit_limit("BID4", Side::Buy, 4, 95, TimeInForce::Gtc, Timestamp(1))
            .unwrap();
        let e = v
            .submit_limit("E", Side::Buy, 10, 100, TimeInForce::Gtc, Timestamp(2))
            .unwrap();
        let tp = make_child(
            "TP",
            Side::Sell,
            OrdType::Limit,
            TimeInForce::Ioc,
            2,
            10,
            Some(95),
            None,
        );
        let sl = make_child(
            "SL",
            Side::Sell,
            OrdType::Stop,
            TimeInForce::Gtc,
            2,
            10,
            None,
            Some(90),
        );
        let g = v
            .register_bracket(
                e.order_key,
                tp,
                sl,
                TriggerPolicy::OnFullFill,
                OcoCancelPolicy::OnFullFill,
            )
            .unwrap();
        let hit = v
            .submit_limit("H", Side::Sell, 10, 100, TimeInForce::Ioc, Timestamp(3))
            .unwrap();
        assert!(hit.contingent_events.iter().any(|ev| matches!(
            ev,
            ContingentEvent::ProtectiveLegClosed {
                group_id,
                role: LegRole::TakeProfit,
                ..
            } if *group_id == g
        )));
        let grp = v.contingent().get_group(g).expect("group");
        assert_eq!(grp.status, GroupStatus::Degraded);
        assert_eq!(grp.legs[1].cum_executed.mantissa(), 4);
        assert!(
            grp.legs[2].order_key.is_some(),
            "stop loss must be submitted and bound when TP closes partially filled"
        );
        assert_eq!(v.pending_stop_count(), 1);
    }

    // 2. Nested stop cascade during SL2 market submission triggers SL1 which lifts TP2:
    //    must return Ok(g2), bind SL2, report DualFillAnomaly on g2, and preserve all events.
    for oco_pol in [OcoCancelPolicy::OnFirstFill, OcoCancelPolicy::OnFullFill] {
        let mut v =
            OrderBookVenue::try_new("X", 0, 0, RegistryConfig::for_orders(64, [7; 16])).unwrap();
        v.submit_limit("A1", Side::Sell, 10, 90, TimeInForce::Gtc, Timestamp(1))
            .unwrap();
        let long_entry = v
            .submit_limit("E2", Side::Buy, 10, 90, TimeInForce::Gtc, Timestamp(2))
            .unwrap();
        v.submit_limit("B1", Side::Buy, 10, 90, TimeInForce::Gtc, Timestamp(3))
            .unwrap();
        let short_entry = v
            .submit_limit("E1", Side::Sell, 10, 90, TimeInForce::Gtc, Timestamp(4))
            .unwrap();

        let tp1 = make_child(
            "TP1",
            Side::Buy,
            OrdType::Limit,
            TimeInForce::Gtc,
            0,
            10,
            Some(50),
            None,
        );
        let sl1 = make_child(
            "SL1",
            Side::Buy,
            OrdType::Stop,
            TimeInForce::Gtc,
            0,
            10,
            None,
            Some(93),
        );
        let g1 = v
            .register_bracket(
                short_entry.order_key,
                tp1,
                sl1,
                TriggerPolicy::OnFullFill,
                oco_pol,
            )
            .unwrap();
        let _ = v.drain_pending_events();

        v.submit_limit("BID", Side::Buy, 100, 95, TimeInForce::Gtc, Timestamp(5))
            .unwrap();

        let tp2 = make_child(
            "TP2",
            Side::Sell,
            OrdType::Limit,
            TimeInForce::Gtc,
            0,
            10,
            Some(120),
            None,
        );
        let sl2 = make_child(
            "SL2",
            Side::Sell,
            OrdType::Market,
            TimeInForce::Ioc,
            0,
            10,
            None,
            None,
        );
        let g2 = v
            .register_bracket(
                long_entry.order_key,
                tp2,
                sl2,
                TriggerPolicy::OnFullFill,
                oco_pol,
            )
            .expect("register_bracket must succeed after applying matching");

        let grp1 = v.contingent().get_group(g1).expect("g1");
        assert_eq!(grp1.status, GroupStatus::Completed);

        let grp2 = v.contingent().get_group(g2).expect("g2");
        assert_eq!(grp2.status, GroupStatus::DualFillAnomaly);
        for leg in &grp2.legs {
            assert!(leg.order_key.is_some(), "leg {:?} must be bound", leg.role);
            assert_eq!(leg.cum_executed.mantissa(), 10);
        }

        let (c_events, _) = v.drain_pending_events();
        assert!(
            c_events
                .iter()
                .any(|ev| matches!(ev, ContingentEvent::GroupTriggered { group_id, .. } if *group_id == g2)),
            "missing GroupTriggered(g2) in {c_events:?}"
        );
        assert!(
            c_events.iter().any(
                |ev| matches!(ev, ContingentEvent::GroupCompleted { group_id } if *group_id == g1)
            ),
            "missing GroupCompleted(g1) in {c_events:?}"
        );
        assert!(
            c_events
                .iter()
                .any(|ev| matches!(ev, ContingentEvent::DualFillAnomaly { group_id, .. } if *group_id == g2)),
            "missing DualFillAnomaly(g2) in {c_events:?}"
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn make_child_140(
    cl: &str,
    side: Side,
    ord_type: OrdType,
    tif: TimeInForce,
    qty_scale: u8,
    qty: i64,
    limit_px: Option<i64>,
    stop_px: Option<i64>,
) -> ChildOrderSpec {
    ChildOrderSpec {
        cl_ord_id: ClOrdId::try_new(cl.as_bytes()).expect("cl"),
        instrument_id: InstrumentId::try_new(b"AAPL").expect("inst"),
        side,
        ord_type,
        tif,
        term_price_scale: if qty_scale == 8 { 2 } else { 0 },
        term_qty_scale: qty_scale,
        qty: NonZeroQty::try_new(qty, qty_scale).expect("qty"),
        limit_px: limit_px.map(|p| Price::try_new(p, if qty_scale == 8 { 2 } else { 0 }).unwrap()),
        stop_px: stop_px.map(|p| Price::try_new(p, if qty_scale == 8 { 2 } else { 0 }).unwrap()),
        expire_at: None,
        exec_inst: ExecInstFlags::NONE,
        display_qty: None,
        min_qty: None,
        price_spec: PriceSpec::None,
        user_data: UserData(0),
    }
}

#[test]
fn issue_140_canceling_sibling_bridge_resize_fok_degraded_rem_stop_and_multileg_scale() {
    // 1. Bridge CancelingSibling resize: entry=10 filled 4 -> TP & SL at 4 -> SL fills 1
    //    (TP canceled, group=CancelingSibling) -> entry fills remaining 6 -> SL resizes to 10!
    {
        let mut v =
            OrderBookVenue::try_new("AAPL", 0, 0, RegistryConfig::for_orders(64, [0x41; 16]))
                .expect("venue");
        let entry = v
            .submit_limit("E-1", Side::Buy, 10, 100, TimeInForce::Gtc, Timestamp(1))
            .expect("entry");
        let tp_spec = make_child_140(
            "TP-1",
            Side::Sell,
            OrdType::Limit,
            TimeInForce::Gtc,
            0,
            10,
            Some(120),
            None,
        );
        let sl_spec = make_child_140(
            "SL-1",
            Side::Sell,
            OrdType::Limit,
            TimeInForce::Gtc,
            0,
            10,
            Some(105),
            None,
        );
        let g = v
            .register_bracket(
                entry.order_key,
                tp_spec,
                sl_spec,
                TriggerPolicy::OnFirstFill,
                OcoCancelPolicy::OnFirstFill,
            )
            .expect("register bracket");

        // Fill 4 of entry -> triggers TP and SL at qty 4.
        let _ = v
            .submit_limit("M-4", Side::Sell, 4, 100, TimeInForce::Ioc, Timestamp(2))
            .expect("fill 4");
        let grp = v.contingent().get_group(g).expect("g");
        assert_eq!(grp.status, GroupStatus::Active);
        let tp_key = grp.legs[1].order_key.expect("tp bound");
        let sl_key = grp.legs[2].order_key.expect("sl bound");
        assert_eq!(v.view(sl_key).expect("sl").order_qty.mantissa(), 4);

        // Fill 1 of SL -> TP canceled, group transitions to CancelingSibling.
        let _ = v
            .submit_limit("B-1", Side::Buy, 1, 105, TimeInForce::Ioc, Timestamp(3))
            .expect("fill 1 sl");
        assert_eq!(v.view(tp_key).expect("tp").ord_status, OrdStatus::Canceled);
        assert_eq!(
            v.contingent().get_group(g).expect("g").status,
            GroupStatus::CancelingSibling
        );

        // Fill remaining 6 of entry (cum=10) -> surviving SL MUST resize from 4 to 10!
        let _ = v
            .submit_limit("M-6", Side::Sell, 6, 100, TimeInForce::Ioc, Timestamp(4))
            .expect("fill 6");
        let sl_view = v.view(sl_key).expect("sl view");
        assert_eq!(sl_view.order_qty.mantissa(), 10);
        assert_eq!(sl_view.cum_executed.mantissa(), 1);
    }

    // 3b-i. FOK TakeProfit killed at submission -> Degraded, StopLoss still placed!
    {
        let mut v =
            OrderBookVenue::try_new("AAPL", 0, 0, RegistryConfig::for_orders(64, [0x42; 16]))
                .expect("venue");
        let entry = v
            .submit_limit("E-FOK1", Side::Buy, 10, 100, TimeInForce::Gtc, Timestamp(1))
            .expect("entry");
        let tp_fok = make_child_140(
            "TP-FOK1",
            Side::Sell,
            OrdType::Limit,
            TimeInForce::Fok,
            0,
            10,
            Some(110),
            None,
        );
        let sl_stop = make_child_140(
            "SL-FOK1",
            Side::Sell,
            OrdType::Stop,
            TimeInForce::Gtc,
            0,
            10,
            None,
            Some(95),
        );
        let g = v
            .register_bracket(
                entry.order_key,
                tp_fok,
                sl_stop,
                TriggerPolicy::OnFullFill,
                OcoCancelPolicy::OnFullFill,
            )
            .expect("register bracket");

        let fill = v
            .submit_limit("S-10", Side::Sell, 10, 100, TimeInForce::Ioc, Timestamp(2))
            .expect("fill entry");
        let grp = v.contingent().get_group(g).expect("g");
        assert_eq!(grp.status, GroupStatus::Degraded);
        assert!(
            fill.contingent_events.iter().any(|ev| matches!(
                ev,
                ContingentEvent::ProtectiveLegClosed {
                    group_id,
                    role: LegRole::TakeProfit,
                    ..
                } if *group_id == g
            )),
            "expected ProtectiveLegClosed(TakeProfit): {:?}",
            fill.contingent_events
        );
        assert!(
            !fill
                .contingent_events
                .iter()
                .any(|ev| matches!(ev, ContingentEvent::UnprotectedPosition { .. }))
        );
        let tp_key = grp.legs[1].order_key.expect("tp bound");
        let sl_key = grp.legs[2].order_key.expect("sl bound");
        assert_eq!(v.view(tp_key).expect("tp").ord_status, OrdStatus::Rejected);
        assert_eq!(v.view(sl_key).expect("sl").ord_status, OrdStatus::New);
        assert_eq!(v.pending_stop_count(), 1);
    }

    // 3b-ii. FOK StopLoss killed at submission -> Degraded, resting GTC TakeProfit stays active!
    {
        let mut v =
            OrderBookVenue::try_new("AAPL", 0, 0, RegistryConfig::for_orders(64, [0x43; 16]))
                .expect("venue");
        let entry = v
            .submit_limit("E-FOK2", Side::Buy, 10, 100, TimeInForce::Gtc, Timestamp(1))
            .expect("entry");
        let tp_gtc = make_child_140(
            "TP-FOK2",
            Side::Sell,
            OrdType::Limit,
            TimeInForce::Gtc,
            0,
            10,
            Some(110),
            None,
        );
        let sl_fok = make_child_140(
            "SL-FOK2",
            Side::Sell,
            OrdType::Limit,
            TimeInForce::Fok,
            0,
            10,
            Some(95),
            None,
        );
        let g = v
            .register_bracket(
                entry.order_key,
                tp_gtc,
                sl_fok,
                TriggerPolicy::OnFullFill,
                OcoCancelPolicy::OnFullFill,
            )
            .expect("register bracket");

        let fill = v
            .submit_limit("S-10", Side::Sell, 10, 100, TimeInForce::Ioc, Timestamp(2))
            .expect("fill entry");
        let grp = v.contingent().get_group(g).expect("g");
        assert_eq!(grp.status, GroupStatus::Degraded);
        assert!(fill.contingent_events.iter().any(|ev| matches!(
            ev,
            ContingentEvent::ProtectiveLegClosed {
                group_id,
                role: LegRole::StopLoss,
                ..
            } if *group_id == g
        )));
        let tp_key = grp.legs[1].order_key.expect("tp bound");
        let sl_key = grp.legs[2].order_key.expect("sl bound");
        assert_eq!(v.view(tp_key).expect("tp").ord_status, OrdStatus::New);
        assert_eq!(v.view(sl_key).expect("sl").ord_status, OrdStatus::Rejected);
    }

    // 3c. Degraded stop sized to remaining position (#131 / #140):
    //     Entry=10, IOC TP sells 4 against resting bid of 4 and closes (OnFullFill) ->
    //     SL is placed for remaining 6 -> when SL triggers and fills 6, group ends Completed
    //     (total exits 4 + 6 = 10), NOT DualFillAnomaly.
    {
        let mut v =
            OrderBookVenue::try_new("AAPL", 0, 0, RegistryConfig::for_orders(64, [0x44; 16]))
                .expect("venue");
        // Resting bid at 98 for 4 (partially fills IOC TP) and bid at 90 for 20 (for SL).
        let _ = v
            .submit_limit("BID-TP", Side::Buy, 4, 98, TimeInForce::Gtc, Timestamp(1))
            .expect("bid tp");
        let _ = v
            .submit_limit("BID-SL", Side::Buy, 20, 90, TimeInForce::Gtc, Timestamp(2))
            .expect("bid sl");

        let entry = v
            .submit_limit("E-REM", Side::Buy, 10, 100, TimeInForce::Gtc, Timestamp(3))
            .expect("entry");
        let tp_ioc = make_child_140(
            "TP-REM",
            Side::Sell,
            OrdType::Limit,
            TimeInForce::Ioc,
            0,
            10,
            Some(98),
            None,
        );
        let sl_stop = make_child_140(
            "SL-REM",
            Side::Sell,
            OrdType::Stop,
            TimeInForce::Gtc,
            0,
            10,
            None,
            Some(95),
        );
        let g = v
            .register_bracket(
                entry.order_key,
                tp_ioc,
                sl_stop,
                TriggerPolicy::OnFullFill,
                OcoCancelPolicy::OnFullFill,
            )
            .expect("register bracket");

        let _ = v
            .submit_limit("S-10", Side::Sell, 10, 100, TimeInForce::Ioc, Timestamp(4))
            .expect("fill entry");
        let grp = v.contingent().get_group(g).expect("g");
        assert_eq!(grp.status, GroupStatus::Degraded);
        let tp_key = grp.legs[1].order_key.expect("tp bound");
        let sl_key = grp.legs[2].order_key.expect("sl bound");
        assert_eq!(v.view(tp_key).expect("tp").cum_executed.mantissa(), 4);
        assert_eq!(v.view(tp_key).expect("tp").ord_status, OrdStatus::Canceled);
        assert_eq!(
            v.view(sl_key).expect("sl").order_qty.mantissa(),
            6,
            "degraded stop loss must be sized to remaining uncovered position (10 - 4 = 6)"
        );

        // Trigger the stop loss via evaluate_stops at 95 -> fills 6 -> Completed!
        let (c_ev, _) = v.evaluate_stops(95, Timestamp(5)).expect("trigger sl");
        assert_eq!(
            v.contingent().get_group(g).expect("g").status,
            GroupStatus::Completed
        );
        assert_eq!(v.view(sl_key).expect("sl").cum_executed.mantissa(), 6);
        assert!(c_ev.iter().any(
            |ev| matches!(ev, ContingentEvent::GroupCompleted { group_id } if *group_id == g)
        ));
        assert!(
            !c_ev
                .iter()
                .any(|ev| matches!(ev, ContingentEvent::DualFillAnomaly { .. }))
        );
    }

    // 3d. Multi-leg scale check covers ALL legs (even unseeded ones with 0 fills) at registration.
    {
        let mut v =
            OrderBookVenue::try_new("AAPL", 2, 8, RegistryConfig::for_orders(64, [0x45; 16]))
                .expect("venue");
        let leg1 = v
            .submit_limit(
                "ML-1",
                Side::Buy,
                10,
                10_000,
                TimeInForce::Gtc,
                Timestamp(1),
            )
            .expect("leg1");
        let leg2 = v
            .submit_limit(
                "ML-2",
                Side::Sell,
                10,
                10_500,
                TimeInForce::Gtc,
                Timestamp(2),
            )
            .expect("leg2");
        let oto_child = make_child_140(
            "OTO-C",
            Side::Sell,
            OrdType::Limit,
            TimeInForce::Gtc,
            8,
            10,
            Some(10_800),
            None,
        );
        let g_oto = v
            .register_oto(leg1.order_key, oto_child, TriggerPolicy::OnFullFill)
            .expect("register oto");

        // Neither leg has fills yet; leg1's target_qty (scale 0, huge mantissa) cannot be
        // widened to book qty_scale = 8 -> must fail atomically at registration!
        let inst = InstrumentId::try_new(b"AAPL").expect("inst");
        let bad_specs = [
            MultiLegLegSpec {
                order_key: leg1.order_key,
                instrument_id: inst,
                side: Side::Buy,
                ratio: 1,
                target_qty: NonZeroQty::try_new(i64::MAX / 10, 0).unwrap(),
            },
            MultiLegLegSpec {
                order_key: leg2.order_key,
                instrument_id: inst,
                side: Side::Sell,
                ratio: 1,
                target_qty: NonZeroQty::try_new(10, 8).unwrap(),
            },
        ];
        let err = v
            .register_multileg(&bad_specs)
            .expect_err("unwidenable unseeded leg must fail at registration");
        assert!(matches!(
            err,
            BridgeError::MultiLeg(ordstate_contingent::MultiLegError::ScaleMismatch {
                expected: 0,
                found: 8,
            })
        ));
        assert_eq!(v.multileg().multi_leg_for_order(leg1.order_key), None);
        assert_eq!(v.multileg().multi_leg_for_order(leg2.order_key), None);

        // Because the bad multi-leg was rejected at registration, filling leg1 still cascades
        // cleanly into the armed OTO group!
        let fill = v
            .submit_limit(
                "S-10",
                Side::Sell,
                10,
                10_000,
                TimeInForce::Ioc,
                Timestamp(3),
            )
            .expect("fill leg1");
        assert_eq!(
            v.contingent().get_group(g_oto).expect("oto").status,
            GroupStatus::Active
        );
        assert!(fill.contingent_events.iter().any(
            |ev| matches!(ev, ContingentEvent::GroupTriggered { group_id, .. } if *group_id == g_oto)
        ));
    }
}

#[test]
fn issue_140_chained_oto_cascade_is_iterative_on_2mib_stack() {
    // Item 2: N = 250 chained OTO groups where group k's market child fills group k+1's
    // resting entry, executed on a 2 MiB thread to verify zero call-stack recursion.
    let handle = std::thread::Builder::new()
        .name("issue-140-chain-2mib".to_string())
        .stack_size(2 * 1024 * 1024)
        .spawn(|| {
            const N: usize = 250;
            let mut v = OrderBookVenue::try_new(
                "AAPL",
                0,
                0,
                RegistryConfig::for_orders((N * 3 + 16) as u32, [0x46; 16]),
            )
            .expect("venue");

            let mut groups = Vec::with_capacity(N);
            for k in 0..N {
                // Alternate sides and distinct prices so each market child hits ONLY the next
                // resting entry (even k: resting Sell entry at 100+k, market Buy child fills
                // odd k+1? Even simpler: all entries are resting Buy at decreasing prices
                // 10_000 - k, and each child is a Market Sell of 1! Market Sell always hits
                // the highest resting Buy = entry k+1!).
                let px = (10_000 - k) as u128;
                let entry = v
                    .submit_limit(
                        &format!("E-{k}"),
                        Side::Buy,
                        1,
                        px,
                        TimeInForce::Gtc,
                        Timestamp((k as u64) + 1),
                    )
                    .expect("resting entry");
                let child = make_child_140(
                    &format!("C-{k}"),
                    Side::Sell,
                    OrdType::Market,
                    TimeInForce::Ioc,
                    0,
                    1,
                    None,
                    None,
                );
                let g = v
                    .register_oto(entry.order_key, child, TriggerPolicy::OnFullFill)
                    .expect("register oto");
                groups.push(g);
            }

            // One single Market Sell of 1 triggers entry 0 -> child 0 fills entry 1 -> ... -> N-1!
            let outcome = v
                .submit_market("TRIG", Side::Sell, 1, Timestamp((N as u64) + 10))
                .expect("chained cascade must succeed without stack overflow");

            // Every group 0..N-1 completes cleanly; the final child N-1 has no resting bid left
            // so it cancels unfilled (UnprotectedPosition for the last link, Completed for 0..N-1).
            for &g in &groups[..N - 1] {
                assert_eq!(
                    v.contingent().get_group(g).expect("g").status,
                    GroupStatus::Completed,
                    "group {g:?} must be Completed"
                );
            }
            assert_eq!(
                v.contingent()
                    .get_group(groups[N - 1])
                    .expect("last")
                    .status,
                GroupStatus::UnprotectedPosition
            );
            assert!(outcome.contingent_events.len() >= N * 2);
        })
        .expect("spawn 2 MiB thread");

    handle
        .join()
        .expect("2 MiB thread must complete without stack overflow");
}

#[test]
fn issue_147_degraded_bracket_closed_exit_covering_entry_terminates_and_purges() {
    // All four subcases from #147 item 1:
    // - IOC TP of 20 filling 12 against resting bid of 12 -> UnprotectedPosition
    // - IOC TP of 20 filling 10 against resting bid of 10 -> Completed
    // - Market TP of 20 filling 15 against resting bid of 15 -> UnprotectedPosition
    // - IOC TP of 12 filling 10 against resting bid of 10 -> Completed
    // In every case: no stop is left pending, the group reaches its terminal status, and both
    // `purge_terminal_contingent_group` and `purge_terminal_order(entry)` succeed cleanly.
    let cases = [
        (
            "ioc-20-fill-12",
            OrdType::Limit,
            20i64,
            Some(99i64),
            12u64,
            GroupStatus::UnprotectedPosition,
        ),
        (
            "ioc-20-fill-10",
            OrdType::Limit,
            20i64,
            Some(99i64),
            10u64,
            GroupStatus::Completed,
        ),
        (
            "mkt-20-fill-15",
            OrdType::Market,
            20i64,
            None,
            15u64,
            GroupStatus::UnprotectedPosition,
        ),
        (
            "ioc-12-fill-10",
            OrdType::Limit,
            12i64,
            Some(99i64),
            10u64,
            GroupStatus::Completed,
        ),
    ];

    for (tag, tp_ord_type, exit_qty, tp_px, resting_bid_qty, expected_status) in cases {
        let mut v =
            OrderBookVenue::try_new("AAPL", 0, 0, RegistryConfig::for_orders(64, [0x47; 16]))
                .expect("venue");

        let _bid = v
            .submit_limit(
                &format!("BID-{tag}"),
                Side::Buy,
                resting_bid_qty,
                99,
                TimeInForce::Gtc,
                Timestamp(1),
            )
            .expect("resting bid");
        let entry = v
            .submit_limit(
                &format!("E-{tag}"),
                Side::Buy,
                10,
                100,
                TimeInForce::Gtc,
                Timestamp(2),
            )
            .expect("entry");

        let tp = make_child_140(
            &format!("TP-{tag}"),
            Side::Sell,
            tp_ord_type,
            TimeInForce::Ioc,
            0,
            exit_qty,
            tp_px,
            None,
        );
        let sl = make_child_140(
            &format!("SL-{tag}"),
            Side::Sell,
            OrdType::Stop,
            TimeInForce::Gtc,
            0,
            exit_qty,
            None,
            Some(95),
        );
        let g = v
            .register_bracket(
                entry.order_key,
                tp,
                sl,
                TriggerPolicy::OnFullFill,
                OcoCancelPolicy::OnFullFill,
            )
            .expect("register bracket");

        let fill = v
            .submit_limit(
                &format!("SELL-{tag}"),
                Side::Sell,
                10,
                100,
                TimeInForce::Ioc,
                Timestamp(3),
            )
            .expect("fill entry");

        let grp = v.contingent().get_group(g).expect("group");
        assert_eq!(
            grp.status, expected_status,
            "case {tag}: events={:?}",
            fill.contingent_events
        );
        assert_eq!(
            v.pending_stop_count(),
            0,
            "case {tag}: no stop should be left pending"
        );
        assert!(
            grp.legs[2].is_terminal(),
            "case {tag}: stop loss leg must be terminal"
        );
        assert_eq!(grp.legs[2].order_key, None);
        let tp_key = grp.legs[1].order_key.expect("tp bound");
        let tp_view = v.view(tp_key).expect("tp view");
        assert_eq!(tp_view.ord_status, OrdStatus::Canceled);
        assert_eq!(tp_view.cum_executed.mantissa(), resting_bid_qty as i64);

        v.purge_terminal_contingent_group(g)
            .expect("case must purge terminal contingent group");
        v.purge_terminal_order(entry.order_key, true, Timestamp(4))
            .expect("case must purge terminal entry order");
    }
}

#[test]
fn issue_154_dual_fill_on_stop_trigger_cancels_resting_exit_remainder() {
    let mut v = OrderBookVenue::try_new("AAPL", 0, 0, RegistryConfig::for_orders(64, [0x54; 16]))
        .expect("venue");

    // Entry Buy 5 @ 100 with two Sell StopLimit exits (OnFirstFill OCO).
    let entry = v
        .submit_limit("E154", Side::Buy, 5, 100, TimeInForce::Gtc, Timestamp(1))
        .expect("entry");
    let tp = make_child_140(
        "TP154",
        Side::Sell,
        OrdType::StopLimit,
        TimeInForce::Gtc,
        0,
        5,
        Some(96),
        Some(100),
    );
    let sl = make_child_140(
        "SL154",
        Side::Sell,
        OrdType::StopLimit,
        TimeInForce::Gtc,
        0,
        5,
        Some(95),
        Some(100),
    );
    let g = v
        .register_bracket(
            entry.order_key,
            tp,
            sl,
            TriggerPolicy::OnFullFill,
            OcoCancelPolicy::OnFirstFill,
        )
        .expect("register bracket");

    // Fill entry so both StopLimit exits are submitted and parked off-book.
    let _ = v
        .submit_limit(
            "FILL-E154",
            Side::Sell,
            5,
            100,
            TimeInForce::Ioc,
            Timestamp(2),
        )
        .expect("fill entry");
    let grp = v.contingent().get_group(g).expect("group");
    assert_eq!(grp.status, GroupStatus::Active);
    let tp_key = grp.legs[1].order_key.expect("tp bound");
    let sl_key = grp.legs[2].order_key.expect("sl bound");

    // Rest bids so TP fills 4/5 (leaving 1 at 96) and SL fills 5/5 when both stops trigger.
    let _ = v
        .submit_limit("BID-96", Side::Buy, 4, 96, TimeInForce::Gtc, Timestamp(3))
        .expect("bid 96");
    let _ = v
        .submit_limit("BID-95", Side::Buy, 5, 95, TimeInForce::Gtc, Timestamp(4))
        .expect("bid 95");

    // Trigger both stops at reference price 100 -> DualFillAnomaly AND TP's remaining 1
    // must be canceled from the book in the same cascade.
    let (c_events, _) = v.evaluate_stops(100, Timestamp(5)).expect("evaluate stops");
    assert!(
        c_events.iter().any(
            |ev| matches!(ev, ContingentEvent::DualFillAnomaly { group_id, .. } if *group_id == g)
        ),
        "expected DualFillAnomaly, got {c_events:?}"
    );
    assert_eq!(
        v.contingent().get_group(g).expect("group").status,
        GroupStatus::DualFillAnomaly
    );

    let tp_view = v.view(tp_key).expect("tp view");
    assert_eq!(
        tp_view.ord_status,
        OrdStatus::Canceled,
        "TP remainder must be canceled on DualFillAnomaly"
    );
    assert_eq!(tp_view.cum_executed.mantissa(), 4);

    let sl_view = v.view(sl_key).expect("sl view");
    assert_eq!(sl_view.ord_status, OrdStatus::Filled);
    assert_eq!(sl_view.cum_executed.mantissa(), 5);

    // A later Buy at 96 must NOT trade against any leftover TP remainder.
    let late_buy = v
        .submit_limit("LATE-BUY", Side::Buy, 5, 96, TimeInForce::Gtc, Timestamp(6))
        .expect("late buy");
    let late_view = v.view(late_buy.order_key).expect("late buy view");
    assert_eq!(late_view.ord_status, OrdStatus::New);
    assert_eq!(late_view.cum_executed.mantissa(), 0);
}
