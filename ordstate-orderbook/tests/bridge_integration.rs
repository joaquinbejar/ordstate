//! End-to-end integration tests verifying live L3 matching in `orderbook-rs`
//! synchronized with `ordstate-core::VenueRegistry` and `ordstate-contingent`.

use ordstate_contingent::{
    ChildOrderSpec, ContingentEvent, GroupStatus, MultiLegEvent, MultiLegLegSpec, MultiLegStatus,
    OcoCancelPolicy, TriggerPolicy,
};
use ordstate_core::prelude::*;
use ordstate_orderbook::OrderBookVenue;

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
