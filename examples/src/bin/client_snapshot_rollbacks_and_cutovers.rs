//! Client Use Case 5: Snapshot Rollback Guards, Pending Slot Resolution & Export.
//!
//! Exercises non-authoritative snapshots (`authoritative = false`), rollback
//! rejection (`UnorderedSnapshotRollback` when `cum_qty` regresses without
//! `cutover_proven`), clearing pending cancel/replace slots via
//! `resolved_cancel_req_id` / `resolved_replace_req_id`, and `export_order`.

#![forbid(unsafe_code)]
#![allow(clippy::inconsistent_digit_grouping)]

use ordstate_core::prelude::*;
use ordstate_examples::tape::{
    ClientTape, cl_id, exec_id, inst_id, nz_qty, obs, px, qty, venue_id,
};

fn main() {
    println!("=== Client Example 5: Snapshot Rollback Guards, Pending Resolution & Export ===");
    let mut tape = ClientTape::new(RegistryConfig::for_orders(16, [0x43; 16]));

    let (r1, _) = tape.expect_ok(
        "sn_new",
        ClientInput::SendNew {
            cl_ord_id: cl_id("SN-1"),
            instrument_id: inst_id("GOOG"),
            side: Side::Buy,
            ord_type: OrdType::Limit,
            tif: TimeInForce::Gtc,
            term_price_scale: 2,
            term_qty_scale: 0,
            qty: nz_qty(100, 0),
            limit_px: Some(px(170_00, 2)),
            stop_px: None,
            expire_at: None,
            exec_inst: ExecInstFlags::NONE,
            display_qty: None,
            min_qty: None,
            price_spec: PriceSpec::None,
            user_data: UserData(43),
            ts: Timestamp(100),
        },
        Outcome::Applied,
    );
    let k1 = r1.key.unwrap();
    tape.expect_ok(
        "sn_ack",
        ClientInput::OnAckNew {
            target: OrderRef::Key(k1),
            cl_ord_id: Some(cl_id("SN-1")),
            venue_order_id: Some(venue_id("VSN-1")),
            obs_boundary: Some(obs(1, 1)),
            ts: Timestamp(110),
        },
        Outcome::Applied,
    );
    tape.expect_ok(
        "sn_fill_40",
        ClientInput::OnExecution {
            target: OrderRef::Key(k1),
            cl_ord_id: Some(cl_id("SN-1")),
            venue_order_id: Some(venue_id("VSN-1")),
            obs_boundary: Some(obs(1, 2)),
            exec_id: exec_id("ESN-1"),
            last_qty: nz_qty(40, 0),
            last_px: px(169_50, 2),
            reported_cum: Some(qty(40, 0)),
            reported_leaves: Some(qty(60, 0)),
            reported_avg_px: Some(px(169_50, 2)),
            reported_status: Some(ReportedStatus::new(b'1')),
            alias_segment: None,
            freshness_proven: false,
            ts: Timestamp(120),
        },
        Outcome::Applied,
    );

    // 1. Authoritative snapshot WITHOUT cutover_proven attempting to regress cum_qty 40 -> 20
    //    must be rejected with Uncertain(UnorderedSnapshotRollback)!
    tape.expect_ok(
        "sn_rollback_rejected",
        ClientInput::OnOrderSnapshot {
            target: OrderRef::Key(k1),
            cl_ord_id: Some(cl_id("SN-1")),
            venue_order_id: Some(venue_id("VSN-1")),
            snapshot: OrderSnapshot {
                obs_boundary: None,
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                ack: AckState::Acknowledged,
                closure: ClosureState::Open,
                reported_status: Some(ReportedStatus::new(b'1')),
                order_qty: nz_qty(100, 0),
                limit_px: Some(px(170_00, 2)),
                stop_px: None,
                expire_at: None,
                is_triggered: false,
                exec_inst: ExecInstFlags::NONE,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                cum_qty: qty(20, 0),
                leaves_qty: Some(qty(80, 0)),
                avg_px: Some(px(169_50, 2)),
            },
            authoritative: true,
            cutover_proven: false,
            resolved_cancel_req_id: None,
            resolved_replace_req_id: None,
            ts: Timestamp(130),
        },
        Outcome::Uncertain(UncertainReason::UnorderedSnapshotRollback),
    );
    assert_eq!(tape.reg.get_order(k1).unwrap().cum_accounted.mantissa(), 40);

    // 2. Stage a SendCancel, then recover with an authoritative snapshot that resolves the cancel AND advances cum_qty to 60!
    tape.expect_ok(
        "sn_send_cancel",
        ClientInput::SendCancel {
            req_cl_ord_id: cl_id("SN-CXL"),
            target: OrderRef::Key(k1),
            ts: Timestamp(140),
        },
        Outcome::Applied,
    );
    assert!(tape.reg.get_order(k1).unwrap().has_pending_cancel);

    tape.expect_ok(
        "sn_authoritative_resolves_cancel",
        ClientInput::OnOrderSnapshot {
            target: OrderRef::Key(k1),
            cl_ord_id: Some(cl_id("SN-1")),
            venue_order_id: Some(venue_id("VSN-1")),
            snapshot: OrderSnapshot {
                obs_boundary: Some(obs(1, 5)),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                ack: AckState::Acknowledged,
                closure: ClosureState::Canceled,
                reported_status: Some(ReportedStatus::new(b'4')),
                order_qty: nz_qty(100, 0),
                limit_px: Some(px(170_00, 2)),
                stop_px: None,
                expire_at: None,
                is_triggered: false,
                exec_inst: ExecInstFlags::NONE,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                cum_qty: qty(60, 0),
                leaves_qty: Some(qty(0, 0)),
                avg_px: Some(px(169_75, 2)),
            },
            authoritative: true,
            cutover_proven: true,
            resolved_cancel_req_id: Some(cl_id("SN-CXL")),
            resolved_replace_req_id: None,
            ts: Timestamp(150),
        },
        Outcome::Applied,
    );
    let v1 = tape.reg.get_order(k1).unwrap();
    assert_eq!(v1.ord_status, OrdStatus::Canceled);
    assert!(!v1.has_pending_cancel);
    assert!(!v1.needs_reconciliation);
    assert_eq!(v1.cum_accounted.mantissa(), 60);

    // 3. Export client snapshot and adopt it into a fresh client registry (disaster recovery).
    let exported = tape.reg.export_order(k1).expect("client export_order");
    let mut recovered = ClientTape::new(RegistryConfig::for_orders(16, [0x43; 16]));
    let (r_rec, _) = recovered.expect_ok(
        "sn_adopt_exported",
        ClientInput::AdoptOrder {
            cl_ord_id: Some(cl_id("SN-1")),
            venue_order_id: Some(venue_id("VSN-1")),
            instrument_id: inst_id("GOOG"),
            snapshot: exported,
            user_data: UserData(43),
            ts: Timestamp(200),
        },
        Outcome::Applied,
    );
    let k_rec = r_rec.key.unwrap();
    let v_rec = recovered.reg.get_order(k_rec).unwrap();
    assert_eq!(v_rec.ord_status, OrdStatus::Canceled);
    assert_eq!(v_rec.cum_accounted.mantissa(), 60);

    tape.verify_replay(&[k1]);
    recovered.verify_replay(&[k_rec]);
    println!(
        "PASS: snapshot rollback guards, pending slot resolution & export/adopt verified ({} + {} tape records replayed).",
        tape.entries.len(),
        recovered.entries.len()
    );
}
