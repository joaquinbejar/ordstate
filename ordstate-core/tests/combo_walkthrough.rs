//! Package-level combo walkthrough: 4-leg iron condor (negative credit & zero even
//! net limit prices, non-atomic replacement swap with baseline reset) and IB BAG order.

#![cfg(all(feature = "venue", feature = "client"))]

use ordstate_core::prelude::*;

fn id_cl(s: &str) -> ClOrdId {
    ClOrdId::try_new(s.as_bytes()).expect("cl")
}
fn id_exec(s: &str) -> ExecId {
    ExecId::try_new(s.as_bytes()).expect("exec")
}
fn id_ven(s: &str) -> VenueOrderId {
    VenueOrderId::try_new(s.as_bytes()).expect("ven")
}
fn id_inst(s: &str) -> InstrumentId {
    InstrumentId::try_new(s.as_bytes()).expect("inst")
}

#[test]
fn test_iron_condor_negative_zero_price_and_non_atomic_replace_swap() {
    let mut client =
        ClientRegistry::try_new(RegistryConfig::for_orders(8, [0xC0; 16])).expect("client");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];

    // 4-leg iron condor package priced at -$1.25 net credit, qty 5 packages.
    let k = client
        .apply(
            ClientInput::SendNew {
                cl_ord_id: id_cl("IC-1"),
                instrument_id: id_inst("SPY-IC-500P/505P/520C/525C"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Day,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: NonZeroQty::try_new(5, 0).expect("5"),
                limit_px: Some(Price::try_new(-125, 2).expect("-1.25")),
                stop_px: None,
                expire_at: Some(Timestamp(100_000)),
                exec_inst: ExecInstFlags::NONE,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                user_data: UserData(400),
                ts: Timestamp(1),
            },
            &mut buf,
        )
        .expect("send ic")
        .key
        .expect("k");

    let _ = client
        .apply(
            ClientInput::OnAckNew {
                target: OrderRef::Key(k),
                cl_ord_id: None,
                venue_order_id: Some(id_ven("TT-1001")),
                obs_boundary: Some(ObsBoundary::try_new(1, 1).expect("ob")),
                ts: Timestamp(2),
            },
            &mut buf,
        )
        .expect("ack");

    // Partial fill of 2 packages at -$1.25.
    let _ = client
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(k),
                cl_ord_id: None,
                venue_order_id: Some(id_ven("TT-1001")),
                obs_boundary: Some(ObsBoundary::try_new(1, 2).expect("ob")),
                exec_id: id_exec("TT-E1"),
                last_qty: NonZeroQty::try_new(2, 0).expect("2"),
                last_px: Price::try_new(-125, 2).expect("-1.25"),
                reported_cum: Some(Qty::try_new(2, 0).expect("2")),
                reported_leaves: Some(Qty::try_new(3, 0).expect("3")),
                reported_avg_px: Some(Price::try_new(-125, 2).expect("-1.25")),
                reported_status: None,
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(3),
            },
            &mut buf,
        )
        .expect("fill 2");

    // Replace to $0.00 (even) net price; broker assigns new VenueOrderId TT-1002 and resets CumQty baseline.
    let _ = client
        .apply(
            ClientInput::SendReplace {
                req_cl_ord_id: id_cl("IC-2"),
                target: OrderRef::Key(k),
                new_qty: NonZeroQty::try_new(5, 0).expect("5"),
                new_limit_px: FieldUpdate::Set(Price::try_new(0, 2).expect("0.00")),
                new_stop_px: FieldUpdate::Keep,
                new_expire_at: FieldUpdate::Set(Timestamp(100_000)),
                new_display_qty: FieldUpdate::Keep,
                new_min_qty: FieldUpdate::Keep,
                new_price_spec: FieldUpdate::Keep,
                ts: Timestamp(4),
            },
            &mut buf,
        )
        .expect("send replace");

    let _ = client
        .apply(
            ClientInput::OnReplaced {
                target: OrderRef::Key(k),
                cl_ord_id: None,
                venue_order_id: Some(id_ven("TT-1001")),
                obs_boundary: Some(ObsBoundary::try_new(1, 3).expect("ob")),
                req_cl_ord_id: Some(id_cl("IC-2")),
                unsolicited: false,
                new_venue_order_id: Some(id_ven("TT-1002")),
                new_qty: NonZeroQty::try_new(5, 0).expect("5"),
                new_limit_px: FieldUpdate::Set(Price::try_new(0, 2).expect("0.00")),
                new_stop_px: FieldUpdate::Keep,
                new_expire_at: FieldUpdate::Set(Timestamp(100_000)),
                new_display_qty: FieldUpdate::Keep,
                new_min_qty: FieldUpdate::Keep,
                new_price_spec: FieldUpdate::Keep,
                resets_cum_baseline: true,
                ts: Timestamp(5),
            },
            &mut buf,
        )
        .expect("replaced");

    // Remaining 3 packages fill on TT-1002 at $0.00 (broker reports CumQty = 3 for the new leg).
    let _ = client
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::VenueOrderId(id_ven("TT-1002")),
                cl_ord_id: None,
                venue_order_id: Some(id_ven("TT-1002")),
                obs_boundary: Some(ObsBoundary::try_new(1, 4).expect("ob")),
                exec_id: id_exec("TT-E2"),
                last_qty: NonZeroQty::try_new(3, 0).expect("3"),
                last_px: Price::try_new(0, 2).expect("0.00"),
                reported_cum: Some(Qty::try_new(3, 0).expect("3")),
                reported_leaves: Some(Qty::ZERO),
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(6),
            },
            &mut buf,
        )
        .expect("fill 3");

    let view = client.get_order(k).expect("view");
    assert_eq!(view.ord_status, OrdStatus::Filled);
    assert_eq!(view.cum_executed.mantissa(), 5);
    assert_eq!(view.cum_reported.mantissa(), 5); // 2 baseline + 3 reported!
    // Average fill price = (2 * -1.25 + 3 * 0.00) / 5 = -0.50
    assert_eq!(view.avg_px, Some(Price::try_new(-50, 2).expect("-0.50")));
    client.check_invariants().expect("invariants");
}

#[test]
fn test_ib_bag_combo_through_venue_registry() {
    let mut venue =
        VenueRegistry::try_new(RegistryConfig::for_orders(4, [0x1B; 16])).expect("venue");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];

    let k = venue
        .apply(
            VenueInput::ClientNewOrder {
                cl_ord_id: id_cl("BAG-1"),
                report_exec_id: id_exec("RBAG-1"),
                instrument_id: id_inst("IB-BAG:AAPL-20261218-200C-210C"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: Qty::try_new(10, 0).expect("10"),
                limit_px: Some(Price::try_new(325, 2).expect("3.25")),
                stop_px: None,
                expire_at: None,
                exec_inst: ExecInstFlags::NONE,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                user_data: UserData(0),
                ts: Timestamp(1),
            },
            &mut buf,
        )
        .expect("new bag")
        .key
        .expect("k");

    let _ = venue
        .apply(
            VenueInput::EngineAcceptNew {
                key: k,
                exec_id: id_exec("EBAG-A"),
                venue_order_id: id_ven("IB-9001"),
                ts: Timestamp(2),
            },
            &mut buf,
        )
        .expect("ack");

    let _ = venue
        .apply(
            VenueInput::EngineFill {
                key: k,
                exec_id: id_exec("EBAG-F1"),
                last_qty: NonZeroQty::try_new(10, 0).expect("10"),
                last_px: Price::try_new(320, 2).expect("3.20"),
                ts: Timestamp(3),
            },
            &mut buf,
        )
        .expect("fill");

    let v = venue.get_order(k).expect("v");
    assert_eq!(v.ord_status, OrdStatus::Filled);
    assert_eq!(v.avg_px, Some(Price::try_new(320, 2).expect("3.20")));
    venue.check_invariants().expect("invariants");
}
