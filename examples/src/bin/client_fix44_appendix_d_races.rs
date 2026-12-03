//! Client Use Case 3: FIX 4.4 Appendix D Race Conditions.
//!
//! Exercises full fill during `PendingCancel` (status stays `PendingCancel` until
//! `OnCancelReject(TooLateToCancel)` clears the slot to `Filled`), rejected replace
//! restoring `PartiallyFilled`, simultaneous `PendingCancel` + `PendingReplace`,
//! `SendAmbiguous`, and `OrderNotFound` (`after_completed_send = false` vs `true`).

#![forbid(unsafe_code)]
#![allow(clippy::inconsistent_digit_grouping)]

use ordstate_core::prelude::*;
use ordstate_examples::tape::{
    ClientTape, cl_id, exec_id, inst_id, nz_qty, obs, px, qty, venue_id,
};

fn main() {
    println!("=== Client Example 3: FIX 4.4 Appendix D Race Conditions ===");
    let mut tape = ClientTape::new(RegistryConfig::for_orders(16, [0x41; 16]));

    // 1. Full fill during PendingCancel -> stays PendingCancel until OnCancelReject(TooLateToCancel) -> Filled!
    let (r1, _) = tape.expect_ok(
        "d1_send_new",
        ClientInput::SendNew {
            cl_ord_id: cl_id("D1-1"),
            instrument_id: inst_id("AAPL"),
            side: Side::Buy,
            ord_type: OrdType::Limit,
            tif: TimeInForce::Gtc,
            term_price_scale: 2,
            term_qty_scale: 0,
            qty: nz_qty(100, 0),
            limit_px: Some(px(175_00, 2)),
            stop_px: None,
            expire_at: None,
            exec_inst: ExecInstFlags::NONE,
            display_qty: None,
            min_qty: None,
            price_spec: PriceSpec::None,
            user_data: UserData(1),
            ts: Timestamp(100),
        },
        Outcome::Applied,
    );
    let k1 = r1.key.unwrap();
    tape.expect_ok(
        "d1_ack",
        ClientInput::OnAckNew {
            target: OrderRef::Key(k1),
            cl_ord_id: Some(cl_id("D1-1")),
            venue_order_id: Some(venue_id("VD1-1")),
            obs_boundary: Some(obs(1, 1)),
            ts: Timestamp(110),
        },
        Outcome::Applied,
    );
    tape.expect_ok(
        "d1_send_cancel",
        ClientInput::SendCancel {
            req_cl_ord_id: cl_id("D1-CXL"),
            target: OrderRef::Key(k1),
            ts: Timestamp(120),
        },
        Outcome::Applied,
    );
    assert_eq!(
        tape.reg.get_order(k1).unwrap().ord_status,
        OrdStatus::PendingCancel
    );

    // Full fill arrives while cancel is still in flight -> FIX 4.4 Appendix D: PendingCancel takes precedence!
    tape.expect_ok(
        "d1_full_fill_during_pending_cancel",
        ClientInput::OnExecution {
            target: OrderRef::Key(k1),
            cl_ord_id: Some(cl_id("D1-1")),
            venue_order_id: Some(venue_id("VD1-1")),
            obs_boundary: Some(obs(1, 2)),
            exec_id: exec_id("ED1-FILL"),
            last_qty: nz_qty(100, 0),
            last_px: px(175_00, 2),
            reported_cum: Some(qty(100, 0)),
            reported_leaves: Some(qty(0, 0)),
            reported_avg_px: Some(px(175_00, 2)),
            reported_status: Some(ReportedStatus::new(b'2')),
            alias_segment: None,
            freshness_proven: false,
            ts: Timestamp(130),
        },
        Outcome::Applied,
    );
    assert_eq!(
        tape.reg.get_order(k1).unwrap().ord_status,
        OrdStatus::PendingCancel
    );

    // Broker rejects cancel as TooLateToCancel -> clears pending_cancel -> now Filled!
    tape.expect_ok(
        "d1_cancel_reject_reveals_filled",
        ClientInput::OnCancelReject {
            target: OrderRef::Key(k1),
            cl_ord_id: Some(cl_id("D1-CXL")),
            venue_order_id: Some(venue_id("VD1-1")),
            obs_boundary: Some(obs(1, 3)),
            req_cl_ord_id: cl_id("D1-CXL"),
            response_to: CxlRejResponseTo::Cancel,
            reason: CxlRejReason::TooLateToCancel,
            reported_status: Some(ReportedStatus::new(b'2')),
            venue_code: 0,
            ts: Timestamp(140),
        },
        Outcome::Applied,
    );
    assert_eq!(
        tape.reg.get_order(k1).unwrap().ord_status,
        OrdStatus::Filled
    );

    // 2. Simultaneous PendingReplace + PendingCancel, then OnCancelReject(Replace) + OnCancelReject(Cancel) -> PartiallyFilled!
    let (r2, _) = tape.expect_ok(
        "d2_send_new",
        ClientInput::SendNew {
            cl_ord_id: cl_id("D2-1"),
            instrument_id: inst_id("MSFT"),
            side: Side::Buy,
            ord_type: OrdType::Limit,
            tif: TimeInForce::Gtc,
            term_price_scale: 2,
            term_qty_scale: 0,
            qty: nz_qty(50, 0),
            limit_px: Some(px(400_00, 2)),
            stop_px: None,
            expire_at: None,
            exec_inst: ExecInstFlags::NONE,
            display_qty: None,
            min_qty: None,
            price_spec: PriceSpec::None,
            user_data: UserData(2),
            ts: Timestamp(200),
        },
        Outcome::Applied,
    );
    let k2 = r2.key.unwrap();
    tape.expect_ok(
        "d2_ack",
        ClientInput::OnAckNew {
            target: OrderRef::Key(k2),
            cl_ord_id: Some(cl_id("D2-1")),
            venue_order_id: Some(venue_id("VD2-1")),
            obs_boundary: Some(obs(1, 1)),
            ts: Timestamp(210),
        },
        Outcome::Applied,
    );
    tape.expect_ok(
        "d2_part_fill",
        ClientInput::OnExecution {
            target: OrderRef::Key(k2),
            cl_ord_id: Some(cl_id("D2-1")),
            venue_order_id: Some(venue_id("VD2-1")),
            obs_boundary: Some(obs(1, 2)),
            exec_id: exec_id("ED2-F1"),
            last_qty: nz_qty(10, 0),
            last_px: px(399_50, 2),
            reported_cum: Some(qty(10, 0)),
            reported_leaves: Some(qty(40, 0)),
            reported_avg_px: Some(px(399_50, 2)),
            reported_status: Some(ReportedStatus::new(b'1')),
            alias_segment: None,
            freshness_proven: false,
            ts: Timestamp(220),
        },
        Outcome::Applied,
    );
    tape.expect_ok(
        "d2_send_replace",
        ClientInput::SendReplace {
            req_cl_ord_id: cl_id("D2-REP"),
            target: OrderRef::Key(k2),
            new_qty: nz_qty(60, 0),
            new_limit_px: FieldUpdate::Set(px(401_00, 2)),
            new_stop_px: FieldUpdate::Keep,
            new_expire_at: FieldUpdate::Keep,
            new_display_qty: FieldUpdate::Keep,
            new_min_qty: FieldUpdate::Keep,
            new_price_spec: FieldUpdate::Keep,
            ts: Timestamp(230),
        },
        Outcome::Applied,
    );
    tape.expect_ok(
        "d2_send_cancel_too",
        ClientInput::SendCancel {
            req_cl_ord_id: cl_id("D2-CXL"),
            target: OrderRef::Key(k2),
            ts: Timestamp(240),
        },
        Outcome::Applied,
    );
    assert_eq!(
        tape.reg.get_order(k2).unwrap().ord_status,
        OrdStatus::PendingCancel
    );

    // Reject cancel -> PendingReplace; reject replace -> PartiallyFilled!
    tape.expect_ok(
        "d2_rej_cxl",
        ClientInput::OnCancelReject {
            target: OrderRef::Key(k2),
            cl_ord_id: Some(cl_id("D2-CXL")),
            venue_order_id: Some(venue_id("VD2-1")),
            obs_boundary: Some(obs(1, 3)),
            req_cl_ord_id: cl_id("D2-CXL"),
            response_to: CxlRejResponseTo::Cancel,
            reason: CxlRejReason::Other,
            reported_status: None,
            venue_code: 0,
            ts: Timestamp(250),
        },
        Outcome::Applied,
    );
    assert_eq!(
        tape.reg.get_order(k2).unwrap().ord_status,
        OrdStatus::PendingReplace
    );

    tape.expect_ok(
        "d2_rej_rep",
        ClientInput::OnCancelReject {
            target: OrderRef::Key(k2),
            cl_ord_id: Some(cl_id("D2-REP")),
            venue_order_id: Some(venue_id("VD2-1")),
            obs_boundary: Some(obs(1, 4)),
            req_cl_ord_id: cl_id("D2-REP"),
            response_to: CxlRejResponseTo::CancelReplace,
            reason: CxlRejReason::Other,
            reported_status: None,
            venue_code: 0,
            ts: Timestamp(260),
        },
        Outcome::Applied,
    );
    assert_eq!(
        tape.reg.get_order(k2).unwrap().ord_status,
        OrdStatus::PartiallyFilled
    );

    // 3. SendAmbiguous + OrderNotFound (after_completed_send = false -> Uncertain vs true -> LocalInference Rejected).
    let (r3, _) = tape.expect_ok(
        "d3_send_new",
        ClientInput::SendNew {
            cl_ord_id: cl_id("D3-1"),
            instrument_id: inst_id("NVDA"),
            side: Side::Sell,
            ord_type: OrdType::Limit,
            tif: TimeInForce::Gtc,
            term_price_scale: 2,
            term_qty_scale: 0,
            qty: nz_qty(15, 0),
            limit_px: Some(px(130_00, 2)),
            stop_px: None,
            expire_at: None,
            exec_inst: ExecInstFlags::NONE,
            display_qty: None,
            min_qty: None,
            price_spec: PriceSpec::None,
            user_data: UserData(3),
            ts: Timestamp(300),
        },
        Outcome::Applied,
    );
    let k3 = r3.key.unwrap();
    tape.expect_ok(
        "d3_send_ambiguous",
        ClientInput::SendAmbiguous {
            req_cl_ord_id: cl_id("D3-1"),
            ts: Timestamp(310),
        },
        Outcome::Applied,
    );
    // OrderNotFound BEFORE send completed -> Uncertain(AmbiguousOrderNotFound)!
    tape.expect_ok(
        "d3_not_found_ambiguous",
        ClientInput::OrderNotFound {
            target: OrderRef::Key(k3),
            req_cl_ord_id: cl_id("D3-1"),
            after_completed_send: false,
            obs_boundary: None,
            ts: Timestamp(320),
        },
        Outcome::Uncertain(UncertainReason::AmbiguousOrderNotFound),
    );
    assert_eq!(
        tape.reg.get_order(k3).unwrap().ord_status,
        OrdStatus::PendingNew
    );

    // OrderNotFound AFTER completed send -> closes as Rejected(LocalInference)!
    tape.expect_ok(
        "d3_not_found_after_send",
        ClientInput::OrderNotFound {
            target: OrderRef::Key(k3),
            req_cl_ord_id: cl_id("D3-1"),
            after_completed_send: true,
            obs_boundary: None,
            ts: Timestamp(330),
        },
        Outcome::Applied,
    );
    let v3 = tape.reg.get_order(k3).unwrap();
    assert_eq!(v3.ord_status, OrdStatus::Rejected);
    assert_eq!(v3.closure_source, Some(ClosureSource::LocalInference));

    tape.verify_replay(&[k1, k2, k3]);
    println!(
        "PASS: FIX 4.4 Appendix D races (as mapped in docs/fix-deviations.md) & OrderNotFound semantics passed ({} tape records replayed).",
        tape.entries.len()
    );
}
