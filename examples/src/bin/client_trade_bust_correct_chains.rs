//! Client Use Case 4: Trade Bust & Correction Revision Chains & Predecessor Guards.
//!
//! Exercises multi-revision `OnTradeCorrect` (`rev_num = 1 -> 2`), stale revision
//! rejection (`ConflictingCorrection`), unknown `exec_ref_id` (`UnknownExecRef`),
//! pre-anchor bust without `predecessor_proven` (`UntrustedCorrectionBase`) vs
//! with `predecessor_proven = true`, and boundaryless bust with `reported_cum: Some`
//! clearing stale `reported_leaves`.

#![forbid(unsafe_code)]
#![allow(clippy::inconsistent_digit_grouping)]

use ordstate_core::prelude::*;
use ordstate_examples::tape::{
    ClientTape, cl_id, exec_id, inst_id, nz_qty, obs, px, qty, venue_id,
};

fn main() {
    println!("=== Client Example 4: Trade Bust & Correction Revision Chains ===");
    let mut tape = ClientTape::new(RegistryConfig::for_orders(16, [0x42; 16]));

    let (r1, _) = tape.expect_ok(
        "bc_new",
        ClientInput::SendNew {
            cl_ord_id: cl_id("BC-1"),
            instrument_id: inst_id("AAPL"),
            side: Side::Buy,
            ord_type: OrdType::Limit,
            tif: TimeInForce::Gtc,
            term_price_scale: 2,
            term_qty_scale: 0,
            qty: nz_qty(100, 0),
            limit_px: Some(px(180_00, 2)),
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
        "bc_ack",
        ClientInput::OnAckNew {
            target: OrderRef::Key(k1),
            cl_ord_id: Some(cl_id("BC-1")),
            venue_order_id: Some(venue_id("VBC-1")),
            obs_boundary: Some(obs(1, 1)),
            ts: Timestamp(110),
        },
        Outcome::Applied,
    );

    // Fill 60 @ 180.00.
    tape.expect_ok(
        "bc_fill",
        ClientInput::OnExecution {
            target: OrderRef::Key(k1),
            cl_ord_id: Some(cl_id("BC-1")),
            venue_order_id: Some(venue_id("VBC-1")),
            obs_boundary: Some(obs(1, 2)),
            exec_id: exec_id("E-ORIG"),
            last_qty: nz_qty(60, 0),
            last_px: px(180_00, 2),
            reported_cum: Some(qty(60, 0)),
            reported_leaves: Some(qty(40, 0)),
            reported_avg_px: Some(px(180_00, 2)),
            reported_status: Some(ReportedStatus::new(b'1')),
            alias_segment: None,
            freshness_proven: false,
            ts: Timestamp(120),
        },
        Outcome::Applied,
    );

    // Revision 1: correct E-ORIG 60 -> 50 @ 179.50.
    tape.expect_ok(
        "bc_corr_rev1",
        ClientInput::OnTradeCorrect {
            target: OrderRef::Key(k1),
            cl_ord_id: Some(cl_id("BC-1")),
            venue_order_id: Some(venue_id("VBC-1")),
            obs_boundary: Some(obs(1, 3)),
            exec_id: exec_id("E-CORR-1"),
            exec_ref_id: exec_id("E-ORIG"),
            rev_num: Some(1),
            new_qty: nz_qty(50, 0),
            new_px: px(179_50, 2),
            reported_cum: Some(qty(50, 0)),
            reported_leaves: Some(qty(50, 0)),
            reported_status: None,
            freshness_proven: false,
            predecessor_proven: false,
            ts: Timestamp(130),
        },
        Outcome::Applied,
    );
    assert_eq!(tape.reg.get_order(k1).unwrap().cum_executed.mantissa(), 50);

    // Revision 2: correct E-ORIG 50 -> 45 @ 179.00.
    tape.expect_ok(
        "bc_corr_rev2",
        ClientInput::OnTradeCorrect {
            target: OrderRef::Key(k1),
            cl_ord_id: Some(cl_id("BC-1")),
            venue_order_id: Some(venue_id("VBC-1")),
            obs_boundary: Some(obs(1, 4)),
            exec_id: exec_id("E-CORR-2"),
            exec_ref_id: exec_id("E-ORIG"),
            rev_num: Some(2),
            new_qty: nz_qty(45, 0),
            new_px: px(179_00, 2),
            reported_cum: Some(qty(45, 0)),
            reported_leaves: Some(qty(55, 0)),
            reported_status: None,
            freshness_proven: false,
            predecessor_proven: false,
            ts: Timestamp(140),
        },
        Outcome::Applied,
    );
    assert_eq!(tape.reg.get_order(k1).unwrap().cum_executed.mantissa(), 45);

    // Out-of-order stale revision rev_num = 1 with a new ExecId -> Uncertain(ConflictingCorrection)!
    tape.expect_ok(
        "bc_corr_stale_rev",
        ClientInput::OnTradeCorrect {
            target: OrderRef::Key(k1),
            cl_ord_id: Some(cl_id("BC-1")),
            venue_order_id: Some(venue_id("VBC-1")),
            obs_boundary: Some(obs(1, 5)),
            exec_id: exec_id("E-CORR-STALE"),
            exec_ref_id: exec_id("E-ORIG"),
            rev_num: Some(1),
            new_qty: nz_qty(55, 0),
            new_px: px(179_50, 2),
            reported_cum: Some(qty(55, 0)),
            reported_leaves: Some(qty(45, 0)),
            reported_status: None,
            freshness_proven: false,
            predecessor_proven: false,
            ts: Timestamp(150),
        },
        Outcome::Uncertain(UncertainReason::ConflictingCorrection),
    );
    assert_eq!(tape.reg.get_order(k1).unwrap().cum_executed.mantissa(), 45);

    // Authoritative snapshot clears reconciliation and anchors at cutover (1, 6).
    tape.expect_ok(
        "bc_snapshot_anchor",
        ClientInput::OnOrderSnapshot {
            target: OrderRef::Key(k1),
            cl_ord_id: Some(cl_id("BC-1")),
            venue_order_id: Some(venue_id("VBC-1")),
            snapshot: OrderSnapshot {
                obs_boundary: Some(obs(1, 6)),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                ack: AckState::Acknowledged,
                closure: ClosureState::Open,
                reported_status: Some(ReportedStatus::new(b'1')),
                order_qty: nz_qty(100, 0),
                limit_px: Some(px(180_00, 2)),
                stop_px: None,
                expire_at: None,
                is_triggered: false,
                exec_inst: ExecInstFlags::NONE,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                cum_qty: qty(45, 0),
                leaves_qty: Some(qty(55, 0)),
                avg_px: Some(px(179_00, 2)),
            },
            authoritative: true,
            cutover_proven: true,
            resolved_cancel_req_id: None,
            resolved_replace_req_id: None,
            ts: Timestamp(160),
        },
        Outcome::Applied,
    );

    // Busting pre-anchor E-ORIG WITHOUT predecessor_proven -> Uncertain(UntrustedCorrectionBase)!
    tape.expect_ok(
        "bc_bust_pre_anchor_unproven",
        ClientInput::OnTradeCancel {
            target: OrderRef::Key(k1),
            cl_ord_id: Some(cl_id("BC-1")),
            venue_order_id: Some(venue_id("VBC-1")),
            obs_boundary: Some(obs(1, 7)),
            exec_id: exec_id("E-BUST-UNP"),
            exec_ref_id: exec_id("E-ORIG"),
            rev_num: Some(3),
            reported_cum: Some(qty(0, 0)),
            reported_leaves: Some(qty(100, 0)),
            reported_status: None,
            freshness_proven: false,
            predecessor_proven: false,
            ts: Timestamp(170),
        },
        Outcome::Uncertain(UncertainReason::UntrustedCorrectionBase),
    );

    // Busting an unknown exec_ref_id -> Uncertain(UnknownExecRef)!
    tape.expect_ok(
        "bc_bust_unknown_ref",
        ClientInput::OnTradeCancel {
            target: OrderRef::Key(k1),
            cl_ord_id: Some(cl_id("BC-1")),
            venue_order_id: Some(venue_id("VBC-1")),
            obs_boundary: Some(obs(1, 8)),
            exec_id: exec_id("E-BUST-UNK"),
            exec_ref_id: exec_id("DOES-NOT-EXIST"),
            rev_num: None,
            reported_cum: None,
            reported_leaves: None,
            reported_status: None,
            freshness_proven: false,
            predecessor_proven: false,
            ts: Timestamp(180),
        },
        Outcome::Uncertain(UncertainReason::UnknownExecRef),
    );

    // Busting pre-anchor E-ORIG WITH predecessor_proven = true & freshness_proven = true -> Applied!
    tape.expect_ok(
        "bc_bust_pre_anchor_proven",
        ClientInput::OnTradeCancel {
            target: OrderRef::Key(k1),
            cl_ord_id: Some(cl_id("BC-1")),
            venue_order_id: Some(venue_id("VBC-1")),
            obs_boundary: Some(obs(1, 9)),
            exec_id: exec_id("E-BUST-OK"),
            exec_ref_id: exec_id("E-ORIG"),
            rev_num: Some(3),
            reported_cum: Some(qty(0, 0)),
            reported_leaves: None,
            reported_status: None,
            freshness_proven: true,
            predecessor_proven: true,
            ts: Timestamp(190),
        },
        Outcome::Applied,
    );
    let v1 = tape.reg.get_order(k1).unwrap();
    assert_eq!(v1.cum_executed.mantissa(), 0);
    assert_eq!(v1.leaves_qty.mantissa(), 100);

    tape.verify_replay(&[k1]);
    println!(
        "PASS: client trade bust/correct revision chains & predecessor guards verified ({} tape records replayed).",
        tape.entries.len()
    );
}
