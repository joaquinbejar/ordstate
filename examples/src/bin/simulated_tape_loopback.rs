//! Simulated Market Tape Loopback: Exchange (`VenueRegistry`) ↔ Wire ↔ Client (`ClientRegistry`).
//!
//! Runs a realistic multi-order simulated trading tape through an authoritative
//! `VenueRegistry`, translates every emitted `VenueOutput` (`EmitExecReport`,
//! `EmitCancelReject`) into `ClientInput` (including controlled duplicate wire
//! delivery to verify idempotency), asserts exact state convergence between
//! Venue and Client at every checkpoint, and verifies deterministic binary tape
//! replay on both registries.

#![forbid(unsafe_code)]
#![allow(clippy::inconsistent_digit_grouping)]

use ordstate_core::prelude::*;
use ordstate_examples::tape::{
    ClientTape, VenueTape, cl_id, exec_id, inst_id, nz_qty, obs, px, qty, venue_id,
};

fn assert_converged(
    label: &str,
    venue: &VenueTape,
    vk: OrderKey,
    client: &ClientTape,
    ck: OrderKey,
) {
    let vv = venue
        .reg
        .get_order(vk)
        .unwrap_or_else(|e| panic!("[{label}] missing venue order {vk:?}: {e}"));
    let cv = client
        .reg
        .get_order(ck)
        .unwrap_or_else(|e| panic!("[{label}] missing client order {ck:?}: {e}"));
    assert_eq!(vv.ord_status, cv.ord_status, "[{label}] OrdStatus diverged");
    assert_eq!(
        vv.cum_executed, cv.cum_executed,
        "[{label}] cum_executed diverged"
    );
    assert_eq!(
        vv.leaves_qty, cv.leaves_qty,
        "[{label}] leaves_qty diverged"
    );
    assert_eq!(vv.avg_px, cv.avg_px, "[{label}] avg_px diverged");
    assert_eq!(vv.order_qty, cv.order_qty, "[{label}] order_qty diverged");
    assert!(
        !cv.needs_reconciliation,
        "[{label}] unexpected reconciliation flag"
    );
}

fn main() {
    run_simulated_tape_loopback();
}

/// Runs the full Exchange ↔ Client simulated tape loopback.
pub fn run_simulated_tape_loopback() {
    println!("=== Simulated Market Tape: Exchange <-> Wire <-> Client Loopback ===");
    let v_cfg = RegistryConfig::for_orders(32, [0xE1; 16]);
    let c_cfg = RegistryConfig::for_orders(32, [0xE2; 16]);
    let mut venue = VenueTape::new(v_cfg);
    let mut client = ClientTape::new(c_cfg);
    let mut seq = 0u64;
    let mut next_obs = || {
        seq += 1;
        Some(obs(1, seq))
    };

    // --- Order 1: Limit Day -> Ack -> Partial Fill (with duplicate wire delivery!) -> Replace -> Fill -> TradeCorrect (reopen) -> Unsolicited Cancel ---
    let (c1_res, _) = client.expect_ok(
        "O1_client_send_new",
        ClientInput::SendNew {
            cl_ord_id: cl_id("TAPE-1"),
            instrument_id: inst_id("AAPL"),
            side: Side::Buy,
            ord_type: OrdType::Limit,
            tif: TimeInForce::Day,
            term_price_scale: 2,
            term_qty_scale: 0,
            qty: nz_qty(100, 0),
            limit_px: Some(px(180_00, 2)),
            stop_px: None,
            expire_at: Some(Timestamp(50_000)),
            exec_inst: ExecInstFlags::NONE,
            display_qty: None,
            min_qty: None,
            price_spec: PriceSpec::None,
            user_data: UserData(1),
            ts: Timestamp(1_000),
        },
        Outcome::Applied,
    );
    let ck1 = c1_res.key.unwrap();

    let (v1_res, _) = venue.expect_ok(
        "O1_venue_new",
        VenueInput::ClientNewOrder {
            cl_ord_id: cl_id("TAPE-1"),
            report_exec_id: exec_id("VR-1"),
            instrument_id: inst_id("AAPL"),
            side: Side::Buy,
            ord_type: OrdType::Limit,
            tif: TimeInForce::Day,
            term_price_scale: 2,
            term_qty_scale: 0,
            qty: qty(100, 0),
            limit_px: Some(px(180_00, 2)),
            stop_px: None,
            expire_at: Some(Timestamp(50_000)),
            exec_inst: ExecInstFlags::NONE,
            display_qty: None,
            min_qty: None,
            price_spec: PriceSpec::None,
            user_data: UserData(1),
            ts: Timestamp(1_005),
        },
        Outcome::Applied,
    );
    let vk1 = v1_res.key.unwrap();
    assert_converged("O1_pending_new", &venue, vk1, &client, ck1);

    // Venue accepts new -> delivers OnAckNew to client.
    venue.expect_ok(
        "O1_venue_ack",
        VenueInput::EngineAcceptNew {
            key: vk1,
            exec_id: exec_id("VA-1"),
            venue_order_id: venue_id("EX-1"),
            ts: Timestamp(1_010),
        },
        Outcome::Applied,
    );
    client.expect_ok(
        "O1_client_ack",
        ClientInput::OnAckNew {
            target: OrderRef::ClOrdId(cl_id("TAPE-1")),
            cl_ord_id: Some(cl_id("TAPE-1")),
            venue_order_id: Some(venue_id("EX-1")),
            obs_boundary: next_obs(),
            ts: Timestamp(1_015),
        },
        Outcome::Applied,
    );
    assert_converged("O1_new", &venue, vk1, &client, ck1);

    // Partial fill of 40 @ 179.50 -> delivered TWICE over the wire (second must be Ignored(DuplicateExecId)).
    venue.expect_ok(
        "O1_venue_fill_40",
        VenueInput::EngineFill {
            key: vk1,
            exec_id: exec_id("VF-1"),
            last_qty: nz_qty(40, 0),
            last_px: px(179_50, 2),
            ts: Timestamp(1_020),
        },
        Outcome::Applied,
    );
    let fill1_msg = ClientInput::OnExecution {
        target: OrderRef::VenueOrderId(venue_id("EX-1")),
        cl_ord_id: Some(cl_id("TAPE-1")),
        venue_order_id: Some(venue_id("EX-1")),
        obs_boundary: next_obs(),
        exec_id: exec_id("VF-1"),
        last_qty: nz_qty(40, 0),
        last_px: px(179_50, 2),
        reported_cum: Some(qty(40, 0)),
        reported_leaves: Some(qty(60, 0)),
        reported_avg_px: Some(px(179_50, 2)),
        reported_status: Some(ReportedStatus::new(b'1')),
        alias_segment: None,
        freshness_proven: false,
        ts: Timestamp(1_025),
    };
    client.expect_ok("O1_client_fill_40", fill1_msg, Outcome::Applied);
    client.expect_ok(
        "O1_client_fill_40_dup_wire",
        fill1_msg,
        Outcome::Ignored(IgnoreReason::Duplicate),
    );
    assert_converged("O1_part_fill_40", &venue, vk1, &client, ck1);

    // Replace qty 100 -> 80, px 180.00 -> 180.50.
    client.expect_ok(
        "O1_client_send_replace",
        ClientInput::SendReplace {
            req_cl_ord_id: cl_id("TAPE-1R"),
            target: OrderRef::Key(ck1),
            new_qty: nz_qty(80, 0),
            new_limit_px: FieldUpdate::Set(px(180_50, 2)),
            new_stop_px: FieldUpdate::Keep,
            new_expire_at: FieldUpdate::Set(Timestamp(50_000)),
            new_display_qty: FieldUpdate::Keep,
            new_min_qty: FieldUpdate::Keep,
            new_price_spec: FieldUpdate::Keep,
            ts: Timestamp(1_030),
        },
        Outcome::Applied,
    );
    venue.expect_ok(
        "O1_venue_rep_req",
        VenueInput::ClientReplaceRequest {
            cl_ord_id: cl_id("TAPE-1R"),
            orig_cl_ord_id: cl_id("TAPE-1"),
            report_exec_id: exec_id("VRR-1"),
            new_qty: qty(80, 0),
            new_limit_px: FieldUpdate::Set(px(180_50, 2)),
            new_stop_px: FieldUpdate::Keep,
            new_expire_at: FieldUpdate::Set(Timestamp(50_000)),
            new_display_qty: FieldUpdate::Keep,
            new_min_qty: FieldUpdate::Keep,
            new_price_spec: FieldUpdate::Keep,
            ts: Timestamp(1_035),
        },
        Outcome::Applied,
    );
    venue.expect_ok(
        "O1_venue_accept_rep",
        VenueInput::EngineAcceptReplace {
            key: vk1,
            exec_id: exec_id("VAR-1"),
            req_cl_ord_id: cl_id("TAPE-1R"),
            new_venue_order_id: None,
            ts: Timestamp(1_040),
        },
        Outcome::Applied,
    );
    client.expect_ok(
        "O1_client_on_replaced",
        ClientInput::OnReplaced {
            target: OrderRef::VenueOrderId(venue_id("EX-1")),
            cl_ord_id: Some(cl_id("TAPE-1R")),
            venue_order_id: Some(venue_id("EX-1")),
            obs_boundary: next_obs(),
            req_cl_ord_id: Some(cl_id("TAPE-1R")),
            unsolicited: false,
            new_venue_order_id: None,
            new_qty: nz_qty(80, 0),
            new_limit_px: FieldUpdate::Set(px(180_50, 2)),
            new_stop_px: FieldUpdate::Keep,
            new_expire_at: FieldUpdate::Set(Timestamp(50_000)),
            new_display_qty: FieldUpdate::Keep,
            new_min_qty: FieldUpdate::Keep,
            new_price_spec: FieldUpdate::Keep,
            resets_cum_baseline: false,
            ts: Timestamp(1_045),
        },
        Outcome::Applied,
    );
    assert_converged("O1_replaced", &venue, vk1, &client, ck1);

    // Remaining fill of 40 -> Filled on both sides!
    venue.expect_ok(
        "O1_venue_fill_final",
        VenueInput::EngineFill {
            key: vk1,
            exec_id: exec_id("VF-2"),
            last_qty: nz_qty(40, 0),
            last_px: px(180_50, 2),
            ts: Timestamp(1_050),
        },
        Outcome::Applied,
    );
    client.expect_ok(
        "O1_client_fill_final",
        ClientInput::OnExecution {
            target: OrderRef::VenueOrderId(venue_id("EX-1")),
            cl_ord_id: Some(cl_id("TAPE-1R")),
            venue_order_id: Some(venue_id("EX-1")),
            obs_boundary: next_obs(),
            exec_id: exec_id("VF-2"),
            last_qty: nz_qty(40, 0),
            last_px: px(180_50, 2),
            reported_cum: Some(qty(80, 0)),
            reported_leaves: Some(qty(0, 0)),
            reported_avg_px: Some(px(180_00, 2)),
            reported_status: Some(ReportedStatus::new(b'2')),
            alias_segment: None,
            freshness_proven: false,
            ts: Timestamp(1_055),
        },
        Outcome::Applied,
    );
    assert_converged("O1_filled", &venue, vk1, &client, ck1);
    assert_eq!(
        venue.reg.get_order(vk1).unwrap().avg_px,
        Some(px(180_00, 2))
    );

    // TradeCorrect on VF-2 (40 -> 30 @ 180.50) with reopen = true -> both sides reopen to PartiallyFilled!
    venue.expect_ok(
        "O1_venue_correct_reopen",
        VenueInput::EngineCorrect {
            key: vk1,
            exec_id: exec_id("VCORR-1"),
            exec_ref_id: exec_id("VF-2"),
            new_qty: nz_qty(30, 0),
            new_px: px(180_50, 2),
            reopen: true,
            ts: Timestamp(1_060),
        },
        Outcome::Applied,
    );
    client.expect_ok(
        "O1_client_correct_reopen",
        ClientInput::OnTradeCorrect {
            target: OrderRef::VenueOrderId(venue_id("EX-1")),
            cl_ord_id: Some(cl_id("TAPE-1R")),
            venue_order_id: Some(venue_id("EX-1")),
            obs_boundary: next_obs(),
            exec_id: exec_id("VCORR-1"),
            exec_ref_id: exec_id("VF-2"),
            rev_num: Some(1),
            new_qty: nz_qty(30, 0),
            new_px: px(180_50, 2),
            reported_cum: Some(qty(70, 0)),
            reported_leaves: Some(qty(10, 0)),
            reported_status: Some(ReportedStatus::new(b'1')),
            freshness_proven: false,
            predecessor_proven: false,
            ts: Timestamp(1_065),
        },
        Outcome::Applied,
    );
    assert_converged("O1_reopened", &venue, vk1, &client, ck1);

    // Unsolicited venue cancel closes the remaining 10 -> both sides converge to Canceled!
    venue.expect_ok(
        "O1_venue_unsolicited_cancel",
        VenueInput::EngineAcceptCancel {
            key: vk1,
            exec_id: exec_id("VCXL-1"),
            req_cl_ord_id: None,
            ts: Timestamp(1_070),
        },
        Outcome::Applied,
    );
    client.expect_ok(
        "O1_client_canceled",
        ClientInput::OnCanceled {
            target: OrderRef::VenueOrderId(venue_id("EX-1")),
            cl_ord_id: Some(cl_id("TAPE-1R")),
            venue_order_id: Some(venue_id("EX-1")),
            obs_boundary: next_obs(),
            reported_cum: Some(qty(70, 0)),
            reported_leaves: Some(qty(0, 0)),
            reported_avg_px: None,
            ts: Timestamp(1_075),
        },
        Outcome::Applied,
    );
    assert_converged("O1_canceled", &venue, vk1, &client, ck1);

    // --- Order 2: StopLimit GTC -> Ack -> Trigger -> Full Fill ---
    let (c2_res, _) = client.expect_ok(
        "O2_client_send_new",
        ClientInput::SendNew {
            cl_ord_id: cl_id("TAPE-2"),
            instrument_id: inst_id("BTC-USD"),
            side: Side::Sell,
            ord_type: OrdType::StopLimit,
            tif: TimeInForce::Gtc,
            term_price_scale: 2,
            term_qty_scale: 4,
            qty: nz_qty(1_5000, 4),
            limit_px: Some(px(60_000_00, 2)),
            stop_px: Some(px(60_500_00, 2)),
            expire_at: None,
            exec_inst: ExecInstFlags::NONE,
            display_qty: None,
            min_qty: None,
            price_spec: PriceSpec::None,
            user_data: UserData(2),
            ts: Timestamp(2_000),
        },
        Outcome::Applied,
    );
    let ck2 = c2_res.key.unwrap();
    let (v2_res, _) = venue.expect_ok(
        "O2_venue_new",
        VenueInput::ClientNewOrder {
            cl_ord_id: cl_id("TAPE-2"),
            report_exec_id: exec_id("VR-2"),
            instrument_id: inst_id("BTC-USD"),
            side: Side::Sell,
            ord_type: OrdType::StopLimit,
            tif: TimeInForce::Gtc,
            term_price_scale: 2,
            term_qty_scale: 4,
            qty: qty(1_5000, 4),
            limit_px: Some(px(60_000_00, 2)),
            stop_px: Some(px(60_500_00, 2)),
            expire_at: None,
            exec_inst: ExecInstFlags::NONE,
            display_qty: None,
            min_qty: None,
            price_spec: PriceSpec::None,
            user_data: UserData(2),
            ts: Timestamp(2_005),
        },
        Outcome::Applied,
    );
    let vk2 = v2_res.key.unwrap();

    venue.expect_ok(
        "O2_venue_ack",
        VenueInput::EngineAcceptNew {
            key: vk2,
            exec_id: exec_id("VA-2"),
            venue_order_id: venue_id("EX-2"),
            ts: Timestamp(2_010),
        },
        Outcome::Applied,
    );
    client.expect_ok(
        "O2_client_ack",
        ClientInput::OnAckNew {
            target: OrderRef::ClOrdId(cl_id("TAPE-2")),
            cl_ord_id: Some(cl_id("TAPE-2")),
            venue_order_id: Some(venue_id("EX-2")),
            obs_boundary: next_obs(),
            ts: Timestamp(2_015),
        },
        Outcome::Applied,
    );
    venue.expect_ok(
        "O2_venue_trigger",
        VenueInput::EngineTriggerStop {
            key: vk2,
            exec_id: None,
            triggered_stop_px: None,
            activated_limit_px: None,
            ts: Timestamp(2_020),
        },
        Outcome::Applied,
    );
    venue.expect_ok(
        "O2_venue_fill",
        VenueInput::EngineFill {
            key: vk2,
            exec_id: exec_id("VF-20"),
            last_qty: nz_qty(1_5000, 4),
            last_px: px(60_100_00, 2),
            ts: Timestamp(2_030),
        },
        Outcome::Applied,
    );
    client.expect_ok(
        "O2_client_fill",
        ClientInput::OnExecution {
            target: OrderRef::VenueOrderId(venue_id("EX-2")),
            cl_ord_id: Some(cl_id("TAPE-2")),
            venue_order_id: Some(venue_id("EX-2")),
            obs_boundary: next_obs(),
            exec_id: exec_id("VF-20"),
            last_qty: nz_qty(1_5000, 4),
            last_px: px(60_100_00, 2),
            reported_cum: Some(qty(1_5000, 4)),
            reported_leaves: Some(qty(0, 4)),
            reported_avg_px: Some(px(60_100_00, 2)),
            reported_status: Some(ReportedStatus::new(b'2')),
            alias_segment: None,
            freshness_proven: false,
            ts: Timestamp(2_035),
        },
        Outcome::Applied,
    );
    assert_converged("O2_stoplimit_filled", &venue, vk2, &client, ck2);

    // Replay BOTH binary tapes from scratch and verify bit-for-bit identical states!
    venue.verify_replay(&[vk1, vk2]);
    client.verify_replay(&[ck1, ck2]);
    println!(
        "PASS: Exchange <-> Client simulated tape converged at every checkpoint ({} venue + {} client records replayed).",
        venue.entries.len(),
        client.entries.len()
    );
}
