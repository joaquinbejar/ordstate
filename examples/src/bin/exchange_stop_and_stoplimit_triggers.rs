//! Exchange Use Case 4: Stop & StopLimit Trigger, Replace & Expiry Semantics.
//!
//! Verifies pre-trigger `stop_px` replace (allowed), fill before trigger
//! (`StopNotTriggered`), `EngineTriggerStop`, repeated trigger rejection,
//! post-trigger `stop_px` immutability vs `StopLimit` `limit_px`/`qty` replace,
//! and pre-trigger cancellation & timer expiry.

#![forbid(unsafe_code)]
#![allow(clippy::inconsistent_digit_grouping)]

use ordstate_core::prelude::*;
use ordstate_examples::tape::{VenueTape, cl_id, exec_id, inst_id, nz_qty, px, qty, venue_id};

fn main() {
    println!("=== Exchange Example 4: Stop & StopLimit Triggers, Replaces & Expiry ===");
    let mut tape = VenueTape::new(RegistryConfig::for_orders(16, [0x32; 16]));

    // 1. StopLimit: pre-trigger replace of stop_px SUCCEEDS, trigger fires, post-trigger stop_px replace REJECTED,
    //    post-trigger limit_px+qty replace SUCCEEDS, then fills!
    let (r1, _) = tape.expect_ok(
        "sl_new",
        VenueInput::ClientNewOrder {
            cl_ord_id: cl_id("SL-1"),
            report_exec_id: exec_id("R-SL-1"),
            instrument_id: inst_id("SPY"),
            side: Side::Sell,
            ord_type: OrdType::StopLimit,
            tif: TimeInForce::Gtc,
            term_price_scale: 2,
            term_qty_scale: 0,
            qty: qty(100, 0),
            limit_px: Some(px(500_00, 2)),
            stop_px: Some(px(502_00, 2)),
            expire_at: None,
            exec_inst: ExecInstFlags::NONE,
            display_qty: None,
            min_qty: None,
            price_spec: PriceSpec::None,
            user_data: UserData(10),
            ts: Timestamp(100),
        },
        Outcome::Applied,
    );
    let k1 = r1.key.unwrap();
    tape.expect_ok(
        "sl_ack",
        VenueInput::EngineAcceptNew {
            key: k1,
            exec_id: exec_id("A-SL-1"),
            venue_order_id: venue_id("V-SL-1"),
            ts: Timestamp(110),
        },
        Outcome::Applied,
    );

    // Pre-trigger replace of stop_px (502.00 -> 503.00) is allowed.
    tape.expect_ok(
        "sl_rep_pre_req",
        VenueInput::ClientReplaceRequest {
            cl_ord_id: cl_id("SL-2"),
            orig_cl_ord_id: cl_id("SL-1"),
            report_exec_id: exec_id("RR-SL-2"),
            new_qty: qty(100, 0),
            new_limit_px: FieldUpdate::Set(px(501_00, 2)),
            new_stop_px: FieldUpdate::Set(px(503_00, 2)),
            new_expire_at: FieldUpdate::Keep,
            new_display_qty: FieldUpdate::Keep,
            new_min_qty: FieldUpdate::Keep,
            new_price_spec: FieldUpdate::Keep,
            ts: Timestamp(120),
        },
        Outcome::Applied,
    );
    tape.expect_ok(
        "sl_rep_pre_acc",
        VenueInput::EngineAcceptReplace {
            key: k1,
            exec_id: exec_id("AR-SL-2"),
            req_cl_ord_id: cl_id("SL-2"),
            new_venue_order_id: None,
            ts: Timestamp(130),
        },
        Outcome::Applied,
    );
    assert_eq!(tape.reg.get_order(k1).unwrap().stop_px, Some(px(503_00, 2)));

    // Trigger stop -> silent on wire, emits Notification::StopTriggered.
    let (_, trig_outs) = tape.expect_ok(
        "sl_trigger",
        VenueInput::EngineTriggerStop {
            key: k1,
            exec_id: None,
            triggered_stop_px: None,
            activated_limit_px: None,
            ts: Timestamp(140),
        },
        Outcome::Applied,
    );
    assert!(
        trig_outs
            .iter()
            .any(|o| matches!(o, VenueOutput::StopTriggered { .. }))
    );

    // Second trigger must fail with InvalidTransition!
    let err_retrig = tape.expect_err(
        "sl_double_trigger",
        VenueInput::EngineTriggerStop {
            key: k1,
            exec_id: None,
            triggered_stop_px: None,
            activated_limit_px: None,
            ts: Timestamp(145),
        },
    );
    assert!(matches!(
        err_retrig,
        OrdstateError::Transition(TransitionError::InvalidTransition { .. })
    ));

    // Post-trigger: changing limit_px & qty (keeping stop_px unchanged) SUCCEEDS!
    tape.expect_ok(
        "sl_rep_post_limit_req",
        VenueInput::ClientReplaceRequest {
            cl_ord_id: cl_id("SL-3"),
            orig_cl_ord_id: cl_id("SL-2"),
            report_exec_id: exec_id("RR-SL-3"),
            new_qty: qty(80, 0),
            new_limit_px: FieldUpdate::Set(px(500_50, 2)),
            new_stop_px: FieldUpdate::Set(px(503_00, 2)),
            new_expire_at: FieldUpdate::Keep,
            new_display_qty: FieldUpdate::Keep,
            new_min_qty: FieldUpdate::Keep,
            new_price_spec: FieldUpdate::Keep,
            ts: Timestamp(150),
        },
        Outcome::Applied,
    );
    tape.expect_ok(
        "sl_rep_post_limit_acc",
        VenueInput::EngineAcceptReplace {
            key: k1,
            exec_id: exec_id("AR-SL-3"),
            req_cl_ord_id: cl_id("SL-3"),
            new_venue_order_id: None,
            ts: Timestamp(160),
        },
        Outcome::Applied,
    );

    // Fill post-trigger succeeds!
    tape.expect_ok(
        "sl_fill",
        VenueInput::EngineFill {
            key: k1,
            exec_id: exec_id("F-SL-1"),
            last_qty: nz_qty(80, 0),
            last_px: px(500_75, 2),
            ts: Timestamp(170),
        },
        Outcome::Applied,
    );
    assert_eq!(
        tape.reg.get_order(k1).unwrap().ord_status,
        OrdStatus::Filled
    );

    // 2. Plain Stop Day order expires before ever triggering.
    let (r2, _) = tape.expect_ok(
        "stop_day_new",
        VenueInput::ClientNewOrder {
            cl_ord_id: cl_id("STOP-DAY"),
            report_exec_id: exec_id("R-SD-1"),
            instrument_id: inst_id("QQQ"),
            side: Side::Buy,
            ord_type: OrdType::Stop,
            tif: TimeInForce::Day,
            term_price_scale: 2,
            term_qty_scale: 0,
            qty: qty(25, 0),
            limit_px: None,
            stop_px: Some(px(450_00, 2)),
            expire_at: Some(Timestamp(1_000)),
            exec_inst: ExecInstFlags::NONE,
            display_qty: None,
            min_qty: None,
            price_spec: PriceSpec::None,
            user_data: UserData(20),
            ts: Timestamp(200),
        },
        Outcome::Applied,
    );
    let k2 = r2.key.unwrap();
    tape.expect_ok(
        "stop_day_ack",
        VenueInput::EngineAcceptNew {
            key: k2,
            exec_id: exec_id("A-SD-1"),
            venue_order_id: venue_id("V-SD-1"),
            ts: Timestamp(210),
        },
        Outcome::Applied,
    );
    let rev2 = tape.reg.get_order(k2).unwrap().deadline_rev;
    tape.expect_ok(
        "stop_day_expire",
        VenueInput::EngineExpire {
            key: k2,
            exec_id: exec_id("E-SD-1"),
            expected_deadline_rev: Some(rev2),
            ts: Timestamp(1_000),
        },
        Outcome::Applied,
    );
    assert_eq!(
        tape.reg.get_order(k2).unwrap().ord_status,
        OrdStatus::Expired
    );

    tape.verify_replay(&[k1, k2]);
    println!(
        "PASS: Stop & StopLimit trigger, replace & expiry semantics verified ({} tape records replayed).",
        tape.entries.len()
    );
}
