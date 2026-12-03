//! Simulated Market Tape 3: Adversarial Network Simulator (Exchange ↔ Lossy Wire ↔ Client).
//!
//! Feeds a real session into `VenueRegistry`, then delivers wire reports to
//! `ClientRegistry` through an adversarial network that:
//! - Drops `OnAckNew` (fill arrives first)
//! - Delivers duplicate execution reports
//! - Reorders an older report behind a newer watermark
//! - Drops an intermediate fill during a simulated disconnect, then recovers via
//!   an authoritative `OnOrderSnapshot` (`cutover_proven = true`)
//!
//! Asserts that `ClientRegistry` converges to `VenueRegistry`'s exact final state
//! AND that both binary tapes replay bit-for-bit identically.

#![forbid(unsafe_code)]
#![allow(clippy::inconsistent_digit_grouping)]

use ordstate_core::prelude::*;
use ordstate_examples::tape::{
    ClientTape, VenueTape, cl_id, exec_id, inst_id, nz_qty, obs, px, qty, venue_id,
};

fn main() {
    println!(
        "=== Simulated Market Tape 3: Adversarial Network (Drops, Reordering, Disconnect & Recovery) ==="
    );
    let mut venue = VenueTape::new(RegistryConfig::for_orders(16, [0x52; 16]));
    let mut client = ClientTape::new(RegistryConfig::for_orders(16, [0x53; 16]));

    // 1. Both sides start with Order ADV-1 (qty 100 @ 250.00).
    let (cr, _) = client.expect_ok(
        "adv_client_new",
        ClientInput::SendNew {
            cl_ord_id: cl_id("ADV-1"),
            instrument_id: inst_id("NVDA"),
            side: Side::Buy,
            ord_type: OrdType::Limit,
            tif: TimeInForce::Gtc,
            term_price_scale: 2,
            term_qty_scale: 0,
            qty: nz_qty(100, 0),
            limit_px: Some(px(250_00, 2)),
            stop_px: None,
            expire_at: None,
            exec_inst: ExecInstFlags::NONE,
            display_qty: None,
            min_qty: None,
            price_spec: PriceSpec::None,
            user_data: UserData(99),
            ts: Timestamp(100),
        },
        Outcome::Applied,
    );
    let ck = cr.key.unwrap();

    let (vr, _) = venue.expect_ok(
        "adv_venue_new",
        VenueInput::ClientNewOrder {
            cl_ord_id: cl_id("ADV-1"),
            report_exec_id: exec_id("VR-ADV"),
            instrument_id: inst_id("NVDA"),
            side: Side::Buy,
            ord_type: OrdType::Limit,
            tif: TimeInForce::Gtc,
            term_price_scale: 2,
            term_qty_scale: 0,
            qty: qty(100, 0),
            limit_px: Some(px(250_00, 2)),
            stop_px: None,
            expire_at: None,
            exec_inst: ExecInstFlags::NONE,
            display_qty: None,
            min_qty: None,
            price_spec: PriceSpec::None,
            user_data: UserData(99),
            ts: Timestamp(105),
        },
        Outcome::Applied,
    );
    let vk = vr.key.unwrap();

    // 2. Venue accepts (seq 1), fills 25 (seq 2), fills 25 (seq 3 - DROPPED by network!), fills 25 (seq 4).
    venue.expect_ok(
        "adv_venue_ack",
        VenueInput::EngineAcceptNew {
            key: vk,
            exec_id: exec_id("VA-1"),
            venue_order_id: venue_id("VADV-1"),
            ts: Timestamp(110),
        },
        Outcome::Applied,
    );
    venue.expect_ok(
        "adv_venue_fill_1",
        VenueInput::EngineFill {
            key: vk,
            exec_id: exec_id("VF-1"),
            last_qty: nz_qty(25, 0),
            last_px: px(249_80, 2),
            ts: Timestamp(120),
        },
        Outcome::Applied,
    );
    venue.expect_ok(
        "adv_venue_fill_2_dropped_on_wire",
        VenueInput::EngineFill {
            key: vk,
            exec_id: exec_id("VF-2"),
            last_qty: nz_qty(25, 0),
            last_px: px(249_90, 2),
            ts: Timestamp(130),
        },
        Outcome::Applied,
    );
    venue.expect_ok(
        "adv_venue_fill_3",
        VenueInput::EngineFill {
            key: vk,
            exec_id: exec_id("VF-3"),
            last_qty: nz_qty(25, 0),
            last_px: px(250_00, 2),
            ts: Timestamp(140),
        },
        Outcome::Applied,
    );

    // 3. Adversarial wire delivers:
    //    - Fill 1 (seq 2) BEFORE Ack (seq 1)!
    //    - Duplicate Fill 1 (seq 2)!
    //    - Stale Ack (seq 1 < 2)!
    //    - Fill 3 (seq 4) with reported_cum = 75 while client only has 25 + 25 = 50 -> detects FillGap!
    let msg_f1 = ClientInput::OnExecution {
        target: OrderRef::ClOrdId(cl_id("ADV-1")),
        cl_ord_id: Some(cl_id("ADV-1")),
        venue_order_id: Some(venue_id("VADV-1")),
        obs_boundary: Some(obs(1, 2)),
        exec_id: exec_id("VF-1"),
        last_qty: nz_qty(25, 0),
        last_px: px(249_80, 2),
        reported_cum: Some(qty(25, 0)),
        reported_leaves: Some(qty(75, 0)),
        reported_avg_px: Some(px(249_80, 2)),
        reported_status: Some(ReportedStatus::new(b'1')),
        alias_segment: None,
        freshness_proven: false,
        ts: Timestamp(125),
    };
    client.expect_ok("wire_fill_1_before_ack", msg_f1, Outcome::Applied);
    client.expect_ok(
        "wire_fill_1_duplicate",
        msg_f1,
        Outcome::Ignored(IgnoreReason::Duplicate),
    );
    client.expect_ok(
        "wire_stale_ack_ignored",
        ClientInput::OnAckNew {
            target: OrderRef::VenueOrderId(venue_id("VADV-1")),
            cl_ord_id: Some(cl_id("ADV-1")),
            venue_order_id: Some(venue_id("VADV-1")),
            obs_boundary: Some(obs(1, 1)),
            ts: Timestamp(128),
        },
        Outcome::Ignored(IgnoreReason::Stale),
    );

    // Fill 3 arrives after dropped Fill 2 -> client detects FillGap (missing_qty = 25) and emits QueryOrder!
    let (_, gap_outs) = client.expect_ok(
        "wire_fill_3_detects_gap",
        ClientInput::OnExecution {
            target: OrderRef::VenueOrderId(venue_id("VADV-1")),
            cl_ord_id: Some(cl_id("ADV-1")),
            venue_order_id: Some(venue_id("VADV-1")),
            obs_boundary: Some(obs(1, 4)),
            exec_id: exec_id("VF-3"),
            last_qty: nz_qty(25, 0),
            last_px: px(250_00, 2),
            reported_cum: Some(qty(75, 0)),
            reported_leaves: Some(qty(25, 0)),
            reported_avg_px: Some(px(249_90, 2)),
            reported_status: Some(ReportedStatus::new(b'1')),
            alias_segment: None,
            freshness_proven: false,
            ts: Timestamp(145),
        },
        Outcome::Applied,
    );
    assert!(
        gap_outs
            .iter()
            .any(|o| matches!(o, ClientOutput::Gap { .. })),
        "dropped fill must trigger Gap anomaly"
    );

    // 4. Client queries venue on new session epoch 2 and receives authoritative snapshot matching venue!
    let vv_mid = venue.reg.get_order(vk).unwrap();
    client.expect_ok(
        "wire_reconnect_snapshot_converges",
        ClientInput::OnOrderSnapshot {
            target: OrderRef::VenueOrderId(venue_id("VADV-1")),
            cl_ord_id: Some(cl_id("ADV-1")),
            venue_order_id: Some(venue_id("VADV-1")),
            snapshot: OrderSnapshot {
                obs_boundary: Some(obs(2, 1)),
                side: vv_mid.side,
                ord_type: vv_mid.ord_type,
                tif: vv_mid.tif,
                ack: vv_mid.ack,
                closure: vv_mid.closure,
                reported_status: Some(ReportedStatus::new(vv_mid.ord_status.to_fix_byte())),
                order_qty: NonZeroQty::try_new(
                    vv_mid.order_qty.mantissa(),
                    vv_mid.order_qty.scale(),
                )
                .unwrap(),
                limit_px: vv_mid.limit_px,
                stop_px: vv_mid.stop_px,
                expire_at: vv_mid.expire_at,
                is_triggered: false,
                exec_inst: ExecInstFlags::NONE,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                cum_qty: vv_mid.cum_executed,
                leaves_qty: Some(vv_mid.leaves_qty),
                avg_px: vv_mid.avg_px,
            },
            authoritative: true,
            cutover_proven: true,
            resolved_cancel_req_id: None,
            resolved_replace_req_id: None,
            ts: Timestamp(160),
        },
        Outcome::Applied,
    );

    // 5. Final fill of 25 on epoch 2 -> both sides reach Filled with exact same cum_accounted/cum_executed & avg_px!
    venue.expect_ok(
        "adv_venue_fill_4",
        VenueInput::EngineFill {
            key: vk,
            exec_id: exec_id("VF-4"),
            last_qty: nz_qty(25, 0),
            last_px: px(249_90, 2),
            ts: Timestamp(170),
        },
        Outcome::Applied,
    );
    let vv_final = venue.reg.get_order(vk).unwrap();
    client.expect_ok(
        "wire_fill_4_epoch2",
        ClientInput::OnExecution {
            target: OrderRef::VenueOrderId(venue_id("VADV-1")),
            cl_ord_id: Some(cl_id("ADV-1")),
            venue_order_id: Some(venue_id("VADV-1")),
            obs_boundary: Some(obs(2, 2)),
            exec_id: exec_id("VF-4"),
            last_qty: nz_qty(25, 0),
            last_px: px(249_90, 2),
            reported_cum: Some(vv_final.cum_executed),
            reported_leaves: Some(vv_final.leaves_qty),
            reported_avg_px: vv_final.avg_px,
            reported_status: Some(ReportedStatus::new(b'2')),
            alias_segment: None,
            freshness_proven: false,
            ts: Timestamp(175),
        },
        Outcome::Applied,
    );

    let cv_final = client.reg.get_order(ck).unwrap();
    assert_eq!(vv_final.ord_status, cv_final.ord_status);
    assert_eq!(vv_final.cum_executed, cv_final.cum_accounted);
    assert_eq!(vv_final.leaves_qty, cv_final.leaves_qty);
    assert_eq!(vv_final.avg_px, cv_final.avg_px);
    assert!(!cv_final.needs_reconciliation);

    venue.verify_replay(&[vk]);
    client.verify_replay(&[ck]);
    println!(
        "PASS: adversarial network (dropped ack, duplicate, stale reorder, dropped fill + FillGap, epoch-2 snapshot cutover) converged cleanly ({} + {} records replayed).",
        venue.entries.len(),
        client.entries.len()
    );
}
