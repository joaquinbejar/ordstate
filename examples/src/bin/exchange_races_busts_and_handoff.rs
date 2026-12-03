//! Exchange Use Case 2: Races, Cancel/Replace Chains, Trade Busts/Corrections,
//! Timers, Quiesced Handoff (`export_order` / `VenueImportOrder`), and Purge.

#![forbid(unsafe_code)]
#![allow(clippy::inconsistent_digit_grouping)]

use ordstate_core::prelude::*;
use ordstate_examples::tape::{VenueTape, cl_id, exec_id, inst_id, nz_qty, px, qty, venue_id};

fn main() {
    run_exchange_races_busts_and_handoff();
}

/// Runs the full Exchange Races, Busts & Quiesced Handoff scenario.
pub fn run_exchange_races_busts_and_handoff() {
    println!("=== Exchange Example 2: Races, Busts, Corrections, Timers & Handoff ===");
    let cfg = RegistryConfig::for_orders(32, [0xB2; 16]);
    let mut tape = VenueTape::new(cfg);

    // --- Scenario A: Two-phase reject + cancel racing PendingNew ---
    let (res, _) = tape.expect_ok(
        "A_new",
        VenueInput::ClientNewOrder {
            cl_ord_id: cl_id("A-1"),
            report_exec_id: exec_id("AR-1"),
            instrument_id: inst_id("NVDA"),
            side: Side::Buy,
            ord_type: OrdType::Limit,
            tif: TimeInForce::Gtc,
            term_price_scale: 2,
            term_qty_scale: 0,
            qty: qty(50, 0),
            limit_px: Some(px(120_00, 2)),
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
    let key_a = res.key.unwrap();

    // Cancel arrives while still PendingNew -> PendingCancel.
    tape.expect_ok(
        "A_cxl_req",
        VenueInput::ClientCancelRequest {
            cl_ord_id: cl_id("A-CXL-1"),
            orig_cl_ord_id: cl_id("A-1"),
            report_exec_id: exec_id("AC-1"),
            ts: Timestamp(110),
        },
        Outcome::Applied,
    );
    assert_eq!(
        tape.reg.get_order(key_a).unwrap().ord_status,
        OrdStatus::PendingCancel
    );

    // Engine rejects the new order -> Rejected + TooLateToCancel for the pending cancel!
    let (_, outs) = tape.expect_ok(
        "A_reject_new",
        VenueInput::EngineRejectNew {
            key: key_a,
            exec_id: exec_id("AE-REJ"),
            reason: OrdRejReason::Other,
            venue_code: 4001,
            ts: Timestamp(120),
        },
        Outcome::Applied,
    );
    assert_eq!(
        tape.reg.get_order(key_a).unwrap().ord_status,
        OrdStatus::Rejected
    );
    assert!(outs.iter().any(|o| matches!(
        o,
        VenueOutput::EmitCancelReject {
            cxl_rej_reason: CxlRejReason::TooLateToCancel,
            ..
        }
    )));

    // Purge guard: confirm_discard_history = false must fail with PurgeUnconfirmed.
    let err = tape.expect_err(
        "A_purge_unconfirmed",
        VenueInput::VenuePurge {
            key: key_a,
            confirm_discard_history: false,
            ts: Timestamp(125),
        },
    );
    assert!(matches!(
        err,
        OrdstateError::Transition(TransitionError::PurgeUnconfirmed)
    ));
    tape.expect_ok(
        "A_purge_confirmed",
        VenueInput::VenuePurge {
            key: key_a,
            confirm_discard_history: true,
            ts: Timestamp(130),
        },
        Outcome::Applied,
    );

    // --- Scenario B: PendingReplace + PendingCancel race, EngineRejectCancel -> PendingReplace, downsize to Filled ---
    let (res, _) = tape.expect_ok(
        "B_new",
        VenueInput::ClientNewOrder {
            cl_ord_id: cl_id("B-1"),
            report_exec_id: exec_id("BR-1"),
            instrument_id: inst_id("MSFT"),
            side: Side::Buy,
            ord_type: OrdType::Limit,
            tif: TimeInForce::Day,
            term_price_scale: 2,
            term_qty_scale: 0,
            qty: qty(100, 0),
            limit_px: Some(px(400_00, 2)),
            stop_px: None,
            expire_at: Some(Timestamp(10_000)),
            exec_inst: ExecInstFlags::NONE,
            display_qty: None,
            min_qty: None,
            price_spec: PriceSpec::None,
            user_data: UserData(2),
            ts: Timestamp(200),
        },
        Outcome::Applied,
    );
    let key_b = res.key.unwrap();

    tape.expect_ok(
        "B_ack",
        VenueInput::EngineAcceptNew {
            key: key_b,
            exec_id: exec_id("BA-1"),
            venue_order_id: venue_id("VB-1"),
            ts: Timestamp(210),
        },
        Outcome::Applied,
    );

    // Partial fill of 40.
    tape.expect_ok(
        "B_fill_40",
        VenueInput::EngineFill {
            key: key_b,
            exec_id: exec_id("BF-1"),
            last_qty: nz_qty(40, 0),
            last_px: px(400_00, 2),
            ts: Timestamp(220),
        },
        Outcome::Applied,
    );

    // Client requests replace to qty 40 (downsize to cum_executed).
    tape.expect_ok(
        "B_rep_req",
        VenueInput::ClientReplaceRequest {
            cl_ord_id: cl_id("B-2"),
            orig_cl_ord_id: cl_id("B-1"),
            report_exec_id: exec_id("BR-2"),
            new_qty: qty(40, 0),
            new_limit_px: FieldUpdate::Set(px(401_00, 2)),
            new_stop_px: FieldUpdate::Keep,
            new_expire_at: FieldUpdate::Set(Timestamp(20_000)),
            new_display_qty: FieldUpdate::Keep,
            new_min_qty: FieldUpdate::Keep,
            new_price_spec: FieldUpdate::Keep,
            ts: Timestamp(230),
        },
        Outcome::Applied,
    );
    assert_eq!(
        tape.reg.get_order(key_b).unwrap().ord_status,
        OrdStatus::PendingReplace
    );

    // Client ALSO sends a cancel while replace is pending -> PendingCancel takes precedence.
    tape.expect_ok(
        "B_cxl_while_rep",
        VenueInput::ClientCancelRequest {
            cl_ord_id: cl_id("B-CXL"),
            orig_cl_ord_id: cl_id("B-1"),
            report_exec_id: exec_id("BC-1"),
            ts: Timestamp(240),
        },
        Outcome::Applied,
    );
    assert_eq!(
        tape.reg.get_order(key_b).unwrap().ord_status,
        OrdStatus::PendingCancel
    );

    // Engine rejects the cancel -> order returns to PendingReplace (NOT PartiallyFilled)!
    tape.expect_ok(
        "B_reject_cxl",
        VenueInput::EngineRejectCancel {
            key: key_b,
            req_cl_ord_id: cl_id("B-CXL"),
            reason: CxlRejReason::Other,
            venue_code: 0,
            ts: Timestamp(250),
        },
        Outcome::Applied,
    );
    assert_eq!(
        tape.reg.get_order(key_b).unwrap().ord_status,
        OrdStatus::PendingReplace
    );

    // Engine accepts the downsize replace (new_qty == 40 == cum_executed) -> Filled!
    tape.expect_ok(
        "B_accept_rep_to_filled",
        VenueInput::EngineAcceptReplace {
            key: key_b,
            exec_id: exec_id("BA-2"),
            req_cl_ord_id: cl_id("B-2"),
            new_venue_order_id: Some(venue_id("VB-2")),
            ts: Timestamp(260),
        },
        Outcome::Applied,
    );
    let view_b = tape.reg.get_order(key_b).unwrap();
    assert_eq!(view_b.ord_status, OrdStatus::Filled);
    assert_eq!(view_b.order_qty.mantissa(), 40);
    assert_eq!(view_b.leaves_qty.mantissa(), 0);

    // --- Scenario C: Trade Correct (overflow rejected + valid downward reopen) & Trade Bust (reopen=false -> Canceled) ---
    // Attempting to correct fill 40 -> 50 exceeds order_qty 40 -> Overfill with zero mutation!
    let err_corr = tape.expect_err(
        "B_correct_overfill",
        VenueInput::EngineCorrect {
            key: key_b,
            exec_id: exec_id("BCORR-BAD"),
            exec_ref_id: exec_id("BF-1"),
            new_qty: nz_qty(50, 0),
            new_px: px(400_00, 2),
            reopen: true,
            ts: Timestamp(270),
        },
    );
    assert!(matches!(
        err_corr,
        OrdstateError::Transition(TransitionError::Overfill)
    ));
    assert_eq!(
        tape.reg.get_order(key_b).unwrap().cum_executed.mantissa(),
        40
    );

    // Valid downward correction 40 -> 25 with reopen = true -> reopens to PartiallyFilled!
    tape.expect_ok(
        "B_correct_reopen",
        VenueInput::EngineCorrect {
            key: key_b,
            exec_id: exec_id("BCORR-OK"),
            exec_ref_id: exec_id("BF-1"),
            new_qty: nz_qty(25, 0),
            new_px: px(399_00, 2),
            reopen: true,
            ts: Timestamp(280),
        },
        Outcome::Applied,
    );
    let view_b2 = tape.reg.get_order(key_b).unwrap();
    assert_eq!(view_b2.ord_status, OrdStatus::PartiallyFilled);
    assert_eq!(view_b2.cum_executed.mantissa(), 25);
    assert_eq!(view_b2.leaves_qty.mantissa(), 15);
    assert_eq!(view_b2.avg_px, Some(px(399_00, 2)));

    // Complete remaining 15 -> Filled, then bust BF-1 with reopen = false -> Canceled!
    tape.expect_ok(
        "B_fill_15",
        VenueInput::EngineFill {
            key: key_b,
            exec_id: exec_id("BF-2"),
            last_qty: nz_qty(15, 0),
            last_px: px(401_00, 2),
            ts: Timestamp(290),
        },
        Outcome::Applied,
    );
    assert_eq!(
        tape.reg.get_order(key_b).unwrap().ord_status,
        OrdStatus::Filled
    );

    tape.expect_ok(
        "B_bust_no_reopen",
        VenueInput::EngineBust {
            key: key_b,
            exec_id: exec_id("BBUST-1"),
            exec_ref_id: exec_id("BF-1"),
            reopen: false,
            ts: Timestamp(300),
        },
        Outcome::Applied,
    );
    let view_b3 = tape.reg.get_order(key_b).unwrap();
    assert_eq!(view_b3.ord_status, OrdStatus::Canceled);
    assert_eq!(view_b3.cum_executed.mantissa(), 15);

    // --- Scenario D: Timer (NotDue -> ExpiryDue -> EngineExpire) + Quiesced Export/Import ---
    let (res, _) = tape.expect_ok(
        "D_new",
        VenueInput::ClientNewOrder {
            cl_ord_id: cl_id("D-1"),
            report_exec_id: exec_id("DR-1"),
            instrument_id: inst_id("TSLA"),
            side: Side::Sell,
            ord_type: OrdType::Limit,
            tif: TimeInForce::Gtd,
            term_price_scale: 2,
            term_qty_scale: 0,
            qty: qty(20, 0),
            limit_px: Some(px(250_00, 2)),
            stop_px: None,
            expire_at: Some(Timestamp(5_000)),
            exec_inst: ExecInstFlags::NONE,
            display_qty: None,
            min_qty: None,
            price_spec: PriceSpec::None,
            user_data: UserData(4),
            ts: Timestamp(400),
        },
        Outcome::Applied,
    );
    let key_d = res.key.unwrap();
    tape.expect_ok(
        "D_ack",
        VenueInput::EngineAcceptNew {
            key: key_d,
            exec_id: exec_id("DA-1"),
            venue_order_id: venue_id("VD-1"),
            ts: Timestamp(410),
        },
        Outcome::Applied,
    );
    let rev = tape.reg.get_order(key_d).unwrap().deadline_rev;

    // Early timer -> Ignored(NotDue).
    tape.expect_ok(
        "D_timer_early",
        VenueInput::VenueTimer {
            key: key_d,
            deadline_rev: rev,
            now: Timestamp(4_999),
        },
        Outcome::Ignored(IgnoreReason::NotDue),
    );
    // Due timer -> Applied + Notification::ExpiryDue.
    let (_, outs_due) = tape.expect_ok(
        "D_timer_due",
        VenueInput::VenueTimer {
            key: key_d,
            deadline_rev: rev,
            now: Timestamp(5_000),
        },
        Outcome::Applied,
    );
    assert!(
        outs_due
            .iter()
            .any(|o| matches!(o, VenueOutput::ExpiryDue { .. }))
    );

    // Export order D BEFORE expiry and import it into a fresh standby engine (quiesced handoff).
    let exported = tape.reg.export_order(key_d).expect("export_order");
    let mut standby = VenueTape::new(cfg);
    let (imp_res, _) = standby.expect_ok(
        "standby_import_D",
        VenueInput::VenueImportOrder {
            snapshot: exported,
            ts: Timestamp(5_000),
        },
        Outcome::Applied,
    );
    let key_d_standby = imp_res.key.unwrap();
    assert_eq!(
        standby.reg.get_order(key_d_standby).unwrap().ord_status,
        OrdStatus::New
    );

    // Expire on original engine with stale rev -> Ignored(StaleTimer), then exact rev -> Expired.
    tape.expect_ok(
        "D_expire_stale_rev",
        VenueInput::EngineExpire {
            key: key_d,
            exec_id: exec_id("DE-STALE"),
            expected_deadline_rev: Some(DeadlineRev::new(rev.get() + 99)),
            ts: Timestamp(5_001),
        },
        Outcome::Ignored(IgnoreReason::StaleTimer),
    );
    tape.expect_ok(
        "D_expire_ok",
        VenueInput::EngineExpire {
            key: key_d,
            exec_id: exec_id("DE-OK"),
            expected_deadline_rev: Some(rev),
            ts: Timestamp(5_002),
        },
        Outcome::Applied,
    );
    assert_eq!(
        tape.reg.get_order(key_d).unwrap().ord_status,
        OrdStatus::Expired
    );

    // Verify replay on both primary and standby tapes!
    tape.verify_replay(&[key_b, key_d]);
    standby.verify_replay(&[key_d_standby]);
    println!(
        "PASS: all venue races, busts, corrections, timers, handoff & purge verified ({} + {} tape records replayed).",
        tape.entries.len(),
        standby.entries.len()
    );
}
