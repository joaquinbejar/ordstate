//! Client Use Case 2: Order Adoption, Observation-Boundary Watermarks,
//! Freshness Barriers, Authoritative Snapshot Cutover & AliasCollision Detection.

#![forbid(unsafe_code)]
#![allow(clippy::inconsistent_digit_grouping)]

use ordstate_core::prelude::*;
use ordstate_examples::tape::{
    ClientTape, cl_id, exec_id, inst_id, nz_qty, obs, px, qty, venue_id,
};

fn main() {
    run_client_reconcile_watermarks_and_snapshots();
}

/// Runs the Client Reconciliation, Watermarks & Snapshots scenario.
pub fn run_client_reconcile_watermarks_and_snapshots() {
    println!("=== Client Example 2: Adoption, Watermarks, Freshness Barrier & Snapshots ===");
    let cfg = RegistryConfig::for_orders(32, [0xC2; 16]);
    let mut tape = ClientTape::new(cfg);

    // 1. Adopt a pre-existing resting order discovered on OMS restart (history_incomplete = true).
    let (res, _) = tape.expect_ok(
        "adopt_resting_order",
        ClientInput::AdoptOrder {
            cl_ord_id: Some(cl_id("ADOPT-1")),
            venue_order_id: Some(venue_id("VADOPT-1")),
            instrument_id: inst_id("ES-FUT"),
            snapshot: OrderSnapshot {
                obs_boundary: Some(obs(1, 10)),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                ack: AckState::Acknowledged,
                closure: ClosureState::Open,
                reported_status: Some(ReportedStatus::new(b'1')),
                order_qty: nz_qty(100, 0),
                limit_px: Some(px(5500_25, 2)),
                stop_px: None,
                expire_at: None,
                is_triggered: false,
                exec_inst: ExecInstFlags::NONE,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                cum_qty: qty(40, 0),
                leaves_qty: Some(qty(60, 0)),
                avg_px: Some(px(5500_00, 2)),
            },
            user_data: UserData(777),
            ts: Timestamp(1_000),
        },
        Outcome::Applied,
    );
    let key1 = res.key.unwrap();
    let v1 = tape.reg.get_order(key1).unwrap();
    assert!(v1.history_incomplete);
    assert_eq!(v1.ord_status, OrdStatus::PartiallyFilled);
    assert_eq!(v1.cum_accounted.mantissa(), 40);

    // 2. Pre-cutover backfill execution (seq 9 <= cutover seq 10) -> pure Ignored(PreCutoverBackfill)!
    tape.expect_ok(
        "pre_cutover_fill_ignored",
        ClientInput::OnExecution {
            target: OrderRef::Key(key1),
            cl_ord_id: Some(cl_id("ADOPT-1")),
            venue_order_id: Some(venue_id("VADOPT-1")),
            obs_boundary: Some(obs(1, 9)),
            exec_id: exec_id("E-OLD-9"),
            last_qty: nz_qty(20, 0),
            last_px: px(5500_00, 2),
            reported_cum: Some(qty(40, 0)),
            reported_leaves: Some(qty(60, 0)),
            reported_avg_px: Some(px(5500_00, 2)),
            reported_status: None,
            alias_segment: None,
            freshness_proven: false,
            ts: Timestamp(1_010),
        },
        Outcome::Ignored(IgnoreReason::PreCutoverBackfill),
    );
    assert_eq!(
        tape.reg.get_order(key1).unwrap().cum_accounted.mantissa(),
        40
    );

    // 3. Unprovable execution on a different epoch (epoch 2 != cutover epoch 1, freshness_proven = false)
    //    -> Freshness barrier fires: Outcome::Uncertain(NeedsReconciliation) + needs_reconciliation = true!
    tape.expect_ok(
        "unprovable_epoch_triggers_reconcile",
        ClientInput::OnExecution {
            target: OrderRef::Key(key1),
            cl_ord_id: Some(cl_id("ADOPT-1")),
            venue_order_id: Some(venue_id("VADOPT-1")),
            obs_boundary: Some(obs(2, 1)),
            exec_id: exec_id("E-EP2-1"),
            last_qty: nz_qty(10, 0),
            last_px: px(5500_25, 2),
            reported_cum: Some(qty(50, 0)),
            reported_leaves: Some(qty(50, 0)),
            reported_avg_px: None,
            reported_status: None,
            alias_segment: None,
            freshness_proven: false,
            ts: Timestamp(1_020),
        },
        Outcome::Uncertain(UncertainReason::EvictedLedgerUnproven),
    );
    assert!(tape.reg.get_order(key1).unwrap().needs_reconciliation);

    // While needs_reconciliation == true, local SendReplace must be refused!
    let err_rep = tape.expect_err(
        "replace_blocked_while_reconciling",
        ClientInput::SendReplace {
            req_cl_ord_id: cl_id("ADOPT-REP-1"),
            target: OrderRef::Key(key1),
            new_qty: nz_qty(90, 0),
            new_limit_px: FieldUpdate::Set(px(5500_50, 2)),
            new_stop_px: FieldUpdate::Keep,
            new_expire_at: FieldUpdate::Keep,
            new_display_qty: FieldUpdate::Keep,
            new_min_qty: FieldUpdate::Keep,
            new_price_spec: FieldUpdate::Keep,
            ts: Timestamp(1_030),
        },
    );
    assert!(matches!(
        err_rep,
        OrdstateError::Transition(TransitionError::ReconciliationPending)
    ));

    // 4. Authoritative snapshot on epoch 2 with cutover_proven = true clears needs_reconciliation and converges!
    tape.expect_ok(
        "authoritative_snapshot_recovers",
        ClientInput::OnOrderSnapshot {
            target: OrderRef::Key(key1),
            cl_ord_id: Some(cl_id("ADOPT-1")),
            venue_order_id: Some(venue_id("VADOPT-1")),
            snapshot: OrderSnapshot {
                obs_boundary: Some(obs(2, 5)),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                ack: AckState::Acknowledged,
                closure: ClosureState::Open,
                reported_status: Some(ReportedStatus::new(b'1')),
                order_qty: nz_qty(100, 0),
                limit_px: Some(px(5500_25, 2)),
                stop_px: None,
                expire_at: None,
                is_triggered: false,
                exec_inst: ExecInstFlags::NONE,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                cum_qty: qty(50, 0),
                leaves_qty: Some(qty(50, 0)),
                avg_px: Some(px(5500_05, 2)),
            },
            authoritative: true,
            cutover_proven: true,
            resolved_cancel_req_id: None,
            resolved_replace_req_id: None,
            ts: Timestamp(1_040),
        },
        Outcome::Applied,
    );
    let v1_rec = tape.reg.get_order(key1).unwrap();
    assert!(!v1_rec.needs_reconciliation);
    assert_eq!(v1_rec.cum_accounted.mantissa(), 50);
    assert_eq!(v1_rec.leaves_qty.mantissa(), 50);

    // Post-cutover execution on epoch 2 (seq 6 > cutover 5) applies cleanly!
    tape.expect_ok(
        "post_cutover_fill_applies",
        ClientInput::OnExecution {
            target: OrderRef::Key(key1),
            cl_ord_id: Some(cl_id("ADOPT-1")),
            venue_order_id: Some(venue_id("VADOPT-1")),
            obs_boundary: Some(obs(2, 6)),
            exec_id: exec_id("E-EP2-6"),
            last_qty: nz_qty(50, 0),
            last_px: px(5500_25, 2),
            reported_cum: Some(qty(100, 0)),
            reported_leaves: Some(qty(0, 0)),
            reported_avg_px: Some(px(5500_15, 2)),
            reported_status: Some(ReportedStatus::new(b'2')),
            alias_segment: None,
            freshness_proven: false,
            ts: Timestamp(1_050),
        },
        Outcome::Applied,
    );
    assert_eq!(
        tape.reg.get_order(key1).unwrap().ord_status,
        OrdStatus::Filled
    );

    // 5. AliasCollision detection: second order exists, broker report tries to bind key1's VenueOrderId to key2 -> Uncertain(AliasCollision), neither order mutated!
    let (res2, _) = tape.expect_ok(
        "second_order_new",
        ClientInput::SendNew {
            cl_ord_id: cl_id("ORD-2"),
            instrument_id: inst_id("ES-FUT"),
            side: Side::Sell,
            ord_type: OrdType::Limit,
            tif: TimeInForce::Gtc,
            term_price_scale: 2,
            term_qty_scale: 0,
            qty: nz_qty(10, 0),
            limit_px: Some(px(5510_00, 2)),
            stop_px: None,
            expire_at: None,
            exec_inst: ExecInstFlags::NONE,
            display_qty: None,
            min_qty: None,
            price_spec: PriceSpec::None,
            user_data: UserData(888),
            ts: Timestamp(1_060),
        },
        Outcome::Applied,
    );
    let key2 = res2.key.unwrap();

    let (_, col_outs) = tape.expect_ok(
        "alias_collision_detected",
        ClientInput::OnAckNew {
            target: OrderRef::Key(key2),
            cl_ord_id: Some(cl_id("ORD-2")),
            venue_order_id: Some(venue_id("VADOPT-1")), // already owned by key1!
            obs_boundary: Some(obs(2, 7)),
            ts: Timestamp(1_070),
        },
        Outcome::Uncertain(UncertainReason::AliasCollision),
    );
    assert!(
        col_outs
            .iter()
            .any(|o| matches!(o, ClientOutput::AliasCollision { .. }))
    );
    assert_eq!(
        tape.reg.get_order(key2).unwrap().ord_status,
        OrdStatus::PendingNew
    );

    // Verify full binary tape replay!
    tape.verify_replay(&[key1, key2]);
    println!(
        "PASS: adoption, watermarks, freshness barrier, authoritative cutover & alias collision verified ({} tape records replayed).",
        tape.entries.len()
    );
}
