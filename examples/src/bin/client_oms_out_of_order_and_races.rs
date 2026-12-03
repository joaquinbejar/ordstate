//! Client Use Case 1: OMS Out-of-Order Execution Reports, FIX 4.4 Races,
//! Local-Inference Reversal, Broker CumQty Baseline Reset, Restatements & Anomalies.

#![forbid(unsafe_code)]
#![allow(clippy::inconsistent_digit_grouping)]

use ordstate_core::prelude::*;
use ordstate_examples::tape::{
    ClientTape, cl_id, exec_id, inst_id, nz_qty, obs, px, qty, venue_id,
};

fn main() {
    run_client_oms_out_of_order_and_races();
}

/// Runs the full Client OMS out-of-order & race-condition scenario.
pub fn run_client_oms_out_of_order_and_races() {
    println!("=== Client Example 1: OMS Out-of-Order Reports, Races & Anomalies ===");
    let cfg = RegistryConfig::for_orders(32, [0xC1; 16]);
    let mut tape = ClientTape::new(cfg);

    // --- Scenario 1: Fill arrives BEFORE OnAckNew (implicit acknowledgement) ---
    let (res, _) = tape.expect_ok(
        "C1_send_new",
        ClientInput::SendNew {
            cl_ord_id: cl_id("C1-1"),
            instrument_id: inst_id("AAPL"),
            side: Side::Buy,
            ord_type: OrdType::Limit,
            tif: TimeInForce::Day,
            term_price_scale: 2,
            term_qty_scale: 0,
            qty: nz_qty(100, 0),
            limit_px: Some(px(150_00, 2)),
            stop_px: None,
            expire_at: Some(Timestamp(99_000)),
            exec_inst: ExecInstFlags::NONE,
            display_qty: None,
            min_qty: None,
            price_spec: PriceSpec::None,
            user_data: UserData(101),
            ts: Timestamp(1_000),
        },
        Outcome::Applied,
    );
    let key1 = res.key.unwrap();
    assert_eq!(
        tape.reg.get_order(key1).unwrap().ord_status,
        OrdStatus::PendingNew
    );

    // Partial fill arrives before OnAckNew -> implicitly acknowledged + PartiallyFilled.
    tape.expect_ok(
        "C1_fill_before_ack",
        ClientInput::OnExecution {
            target: OrderRef::ClOrdId(cl_id("C1-1")),
            cl_ord_id: Some(cl_id("C1-1")),
            venue_order_id: Some(venue_id("VC1-1")),
            obs_boundary: Some(obs(1, 2)),
            exec_id: exec_id("E1-1"),
            last_qty: nz_qty(30, 0),
            last_px: px(149_50, 2),
            reported_cum: Some(qty(30, 0)),
            reported_leaves: Some(qty(70, 0)),
            reported_avg_px: Some(px(149_50, 2)),
            reported_status: Some(ReportedStatus::new(b'1')),
            alias_segment: None,
            freshness_proven: false,
            ts: Timestamp(1_010),
        },
        Outcome::Applied,
    );
    let v1 = tape.reg.get_order(key1).unwrap();
    assert_eq!(v1.ack, AckState::Acknowledged);
    assert_eq!(v1.ord_status, OrdStatus::PartiallyFilled);
    assert_eq!(v1.cum_executed.mantissa(), 30);

    // Late OnAckNew (seq 1 < watermark seq 2) -> Ignored(Stale).
    tape.expect_ok(
        "C1_late_ack_ignored",
        ClientInput::OnAckNew {
            target: OrderRef::VenueOrderId(venue_id("VC1-1")),
            cl_ord_id: Some(cl_id("C1-1")),
            venue_order_id: Some(venue_id("VC1-1")),
            obs_boundary: Some(obs(1, 1)),
            ts: Timestamp(1_020),
        },
        Outcome::Ignored(IgnoreReason::Stale),
    );

    // Replace with broker CumQty baseline reset + non-atomic VenueOrderId swap!
    tape.expect_ok(
        "C1_send_replace",
        ClientInput::SendReplace {
            req_cl_ord_id: cl_id("C1-2"),
            target: OrderRef::Key(key1),
            new_qty: nz_qty(120, 0),
            new_limit_px: FieldUpdate::Set(px(151_00, 2)),
            new_stop_px: FieldUpdate::Keep,
            new_expire_at: FieldUpdate::Set(Timestamp(99_000)),
            new_display_qty: FieldUpdate::Keep,
            new_min_qty: FieldUpdate::Keep,
            new_price_spec: FieldUpdate::Keep,
            ts: Timestamp(1_030),
        },
        Outcome::Applied,
    );
    assert_eq!(
        tape.reg.get_order(key1).unwrap().ord_status,
        OrdStatus::PendingReplace
    );

    tape.expect_ok(
        "C1_on_replaced_swap_and_baseline",
        ClientInput::OnReplaced {
            target: OrderRef::ClOrdId(cl_id("C1-1")),
            cl_ord_id: Some(cl_id("C1-2")),
            venue_order_id: Some(venue_id("VC1-1")),
            obs_boundary: Some(obs(1, 3)),
            req_cl_ord_id: Some(cl_id("C1-2")),
            unsolicited: false,
            new_venue_order_id: Some(venue_id("VC1-2")),
            new_qty: nz_qty(120, 0),
            new_limit_px: FieldUpdate::Set(px(151_00, 2)),
            new_stop_px: FieldUpdate::Keep,
            new_expire_at: FieldUpdate::Set(Timestamp(99_000)),
            new_display_qty: FieldUpdate::Keep,
            new_min_qty: FieldUpdate::Keep,
            new_price_spec: FieldUpdate::Keep,
            resets_cum_baseline: true,
            ts: Timestamp(1_040),
        },
        Outcome::Applied,
    );
    // Both old and new VenueOrderId resolve to key1!
    assert_eq!(
        tape.reg.resolve_venue_order_id(&venue_id("VC1-2")),
        Some(key1)
    );

    // Unsolicited broker restatement carrying an unsupported FIX status (DoneForDay '3') -> absorbed + UnsupportedStatus anomaly.
    let (_, restate_outs) = tape.expect_ok(
        "C1_on_restated_unsupported_status",
        ClientInput::OnRestated {
            target: OrderRef::VenueOrderId(venue_id("VC1-2")),
            cl_ord_id: Some(cl_id("C1-2")),
            venue_order_id: Some(venue_id("VC1-2")),
            obs_boundary: Some(obs(1, 4)),
            restatement_reason: ExecRestatementReason::BrokerOption,
            triggered: false,
            new_qty: Some(nz_qty(110, 0)),
            new_limit_px: None,
            new_stop_px: None,
            new_display_qty: FieldUpdate::Keep,
            new_min_qty: FieldUpdate::Keep,
            new_price_spec: FieldUpdate::Keep,
            reported_status: Some(ReportedStatus::new(b'3')),
            ts: Timestamp(1_050),
        },
        Outcome::Applied,
    );
    assert!(
        restate_outs
            .iter()
            .any(|o| matches!(o, ClientOutput::UnsupportedStatus { fix_byte: b'3', .. }))
    );

    // ClientTimer firing NEVER sets Expired locally; it emits QueryOrder!
    let rev1 = tape.reg.get_order(key1).unwrap().deadline_rev;
    let (_, timer_outs) = tape.expect_ok(
        "C1_timer_queries_venue",
        ClientInput::ClientTimer {
            key: key1,
            deadline_rev: rev1,
            now: Timestamp(99_500),
        },
        Outcome::Applied,
    );
    assert_eq!(
        tape.reg.get_order(key1).unwrap().ord_status,
        OrdStatus::PartiallyFilled
    );
    assert!(
        timer_outs
            .iter()
            .any(|o| matches!(o, ClientOutput::QueryOrder { .. }))
    );

    // --- Scenario 2: SendFailed (LocalInference Rejected) REVERSED by valid venue ack ---
    let (res2, _) = tape.expect_ok(
        "C2_send_new",
        ClientInput::SendNew {
            cl_ord_id: cl_id("C2-1"),
            instrument_id: inst_id("MSFT"),
            side: Side::Sell,
            ord_type: OrdType::Limit,
            tif: TimeInForce::Gtc,
            term_price_scale: 2,
            term_qty_scale: 0,
            qty: nz_qty(10, 0),
            limit_px: Some(px(400_00, 2)),
            stop_px: None,
            expire_at: None,
            exec_inst: ExecInstFlags::NONE,
            display_qty: None,
            min_qty: None,
            price_spec: PriceSpec::None,
            user_data: UserData(202),
            ts: Timestamp(2_000),
        },
        Outcome::Applied,
    );
    let key2 = res2.key.unwrap();

    tape.expect_ok(
        "C2_send_failed_local_reject",
        ClientInput::SendFailed {
            req_cl_ord_id: cl_id("C2-1"),
            reason: LocalRejectReason::TransportDisconnected,
            ts: Timestamp(2_010),
        },
        Outcome::Applied,
    );
    let v2_rej = tape.reg.get_order(key2).unwrap();
    assert_eq!(v2_rej.ord_status, OrdStatus::Rejected);
    assert_eq!(v2_rej.closure_source, Some(ClosureSource::LocalInference));

    // Despite the transport error, the broker actually received and acknowledged it -> reopens to New!
    tape.expect_ok(
        "C2_venue_ack_reopens_local_reject",
        ClientInput::OnAckNew {
            target: OrderRef::ClOrdId(cl_id("C2-1")),
            cl_ord_id: Some(cl_id("C2-1")),
            venue_order_id: Some(venue_id("VC2-1")),
            obs_boundary: Some(obs(1, 1)),
            ts: Timestamp(2_020),
        },
        Outcome::Applied,
    );
    assert_eq!(tape.reg.get_order(key2).unwrap().ord_status, OrdStatus::New);

    // --- Scenario 3: Overfill + Canceled + LateFillAfterClose + Ledger-Verified TradeCorrect/TradeCancel ---
    let (res3, _) = tape.expect_ok(
        "C3_send_new",
        ClientInput::SendNew {
            cl_ord_id: cl_id("C3-1"),
            instrument_id: inst_id("NVDA"),
            side: Side::Buy,
            ord_type: OrdType::Limit,
            tif: TimeInForce::Gtc,
            term_price_scale: 2,
            term_qty_scale: 0,
            qty: nz_qty(10, 0),
            limit_px: Some(px(120_00, 2)),
            stop_px: None,
            expire_at: None,
            exec_inst: ExecInstFlags::NONE,
            display_qty: None,
            min_qty: None,
            price_spec: PriceSpec::None,
            user_data: UserData(303),
            ts: Timestamp(3_000),
        },
        Outcome::Applied,
    );
    let key3 = res3.key.unwrap();

    tape.expect_ok(
        "C3_ack",
        ClientInput::OnAckNew {
            target: OrderRef::Key(key3),
            cl_ord_id: Some(cl_id("C3-1")),
            venue_order_id: Some(venue_id("VC3-1")),
            obs_boundary: Some(obs(1, 1)),
            ts: Timestamp(3_010),
        },
        Outcome::Applied,
    );

    // Broker cancels the order first.
    tape.expect_ok(
        "C3_canceled",
        ClientInput::OnCanceled {
            target: OrderRef::Key(key3),
            cl_ord_id: Some(cl_id("C3-1")),
            venue_order_id: Some(venue_id("VC3-1")),
            obs_boundary: Some(obs(1, 2)),
            reported_cum: Some(qty(0, 0)),
            reported_leaves: Some(qty(0, 0)),
            reported_avg_px: None,
            ts: Timestamp(3_020),
        },
        Outcome::Applied,
    );
    assert_eq!(
        tape.reg.get_order(key3).unwrap().ord_status,
        OrdStatus::Canceled
    );

    // Late fill of 12 (exceeds qty 10 AND arrives after close!) -> absorbed, status stays Canceled, emits BOTH Overfill & LateFillAfterClose!
    let (_, late_outs) = tape.expect_ok(
        "C3_late_overfill_after_close",
        ClientInput::OnExecution {
            target: OrderRef::Key(key3),
            cl_ord_id: Some(cl_id("C3-1")),
            venue_order_id: Some(venue_id("VC3-1")),
            obs_boundary: Some(obs(1, 3)),
            exec_id: exec_id("E3-LATE"),
            last_qty: nz_qty(12, 0),
            last_px: px(120_00, 2),
            reported_cum: Some(qty(12, 0)),
            reported_leaves: Some(qty(0, 0)),
            reported_avg_px: Some(px(120_00, 2)),
            reported_status: None,
            alias_segment: None,
            freshness_proven: false,
            ts: Timestamp(3_030),
        },
        Outcome::Applied,
    );
    assert_eq!(
        tape.reg.get_order(key3).unwrap().ord_status,
        OrdStatus::Canceled
    );
    assert_eq!(
        tape.reg.get_order(key3).unwrap().cum_executed.mantissa(),
        12
    );
    assert!(
        late_outs
            .iter()
            .any(|o| matches!(o, ClientOutput::Overfill { .. }))
    );
    assert!(
        late_outs
            .iter()
            .any(|o| matches!(o, ClientOutput::LateFillAfterClose { .. }))
    );

    // Ledger-verified TradeCorrect (12 -> 8) followed by TradeCancel (8 -> 0).
    tape.expect_ok(
        "C3_trade_correct",
        ClientInput::OnTradeCorrect {
            target: OrderRef::Key(key3),
            cl_ord_id: Some(cl_id("C3-1")),
            venue_order_id: Some(venue_id("VC3-1")),
            obs_boundary: Some(obs(1, 4)),
            exec_id: exec_id("E3-CORR"),
            exec_ref_id: exec_id("E3-LATE"),
            rev_num: Some(1),
            new_qty: nz_qty(8, 0),
            new_px: px(119_50, 2),
            reported_cum: Some(qty(8, 0)),
            reported_leaves: Some(qty(0, 0)),
            reported_status: None,
            freshness_proven: false,
            predecessor_proven: false,
            ts: Timestamp(3_040),
        },
        Outcome::Applied,
    );
    assert_eq!(tape.reg.get_order(key3).unwrap().cum_executed.mantissa(), 8);

    tape.expect_ok(
        "C3_trade_cancel",
        ClientInput::OnTradeCancel {
            target: OrderRef::Key(key3),
            cl_ord_id: Some(cl_id("C3-1")),
            venue_order_id: Some(venue_id("VC3-1")),
            obs_boundary: Some(obs(1, 5)),
            exec_id: exec_id("E3-BUST"),
            exec_ref_id: exec_id("E3-LATE"),
            rev_num: Some(2),
            reported_cum: Some(qty(0, 0)),
            reported_leaves: Some(qty(0, 0)),
            reported_status: None,
            freshness_proven: false,
            predecessor_proven: false,
            ts: Timestamp(3_050),
        },
        Outcome::Applied,
    );
    assert_eq!(tape.reg.get_order(key3).unwrap().cum_executed.mantissa(), 0);
    assert_eq!(
        tape.reg.get_order(key3).unwrap().ord_status,
        OrdStatus::Canceled
    );

    // Verify full binary tape replay!
    tape.verify_replay(&[key1, key2, key3]);
    println!(
        "PASS: client OMS out-of-order, races, local-inference reversal, restatements & anomalies verified ({} tape records replayed).",
        tape.entries.len()
    );
}
