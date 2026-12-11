#![allow(missing_docs)]

use ordstate_core::client::inputs::ClientInput;
use ordstate_core::client::outputs::ClientOutput;
use ordstate_core::client::registry::ClientRegistry;
use ordstate_core::error::{OrdstateError, TransitionError};
use ordstate_core::types::config::RegistryConfig;
use ordstate_core::types::enums::{ClosureState, OrdStatus, OrdType, Side, TimeInForce};
use ordstate_core::types::fixed::{NonZeroQty, Price, Qty};
use ordstate_core::types::ids::{
    ClOrdId, ExecId, InstrumentId, OrderKey, OrderRef, UserData, VenueOrderId,
};
use ordstate_core::types::modifiers::{ExecInstFlags, FieldUpdate, PriceSpec};
use ordstate_core::types::outcomes::{IgnoreReason, Outcome, UncertainReason};
use ordstate_core::types::output_buf::MAX_OUTPUTS_PER_CALL;
use ordstate_core::types::time::Timestamp;

fn cid(s: &str) -> ClOrdId {
    ClOrdId::try_from_bytes(s.as_bytes()).expect("cl_ord_id")
}

fn vid(s: &str) -> VenueOrderId {
    VenueOrderId::try_from_bytes(s.as_bytes()).expect("venue_order_id")
}

fn eid(s: &str) -> ExecId {
    ExecId::try_from_bytes(s.as_bytes()).expect("exec_id")
}

fn inst() -> InstrumentId {
    InstrumentId::try_from_bytes(b"AAPL").expect("inst")
}

fn qty(m: i64, s: u8) -> Qty {
    Qty::try_new(m, s).expect("qty")
}

fn nz_qty(m: i64, s: u8) -> NonZeroQty {
    NonZeroQty::try_new(m, s).expect("nz_qty")
}

fn px(m: i64, s: u8) -> Price {
    Price::try_new(m, s).expect("px")
}

fn submit_and_ack(
    reg: &mut ClientRegistry,
    cl_id: &str,
    venue_id: &str,
    order_qty: i64,
    exec_inst: ExecInstFlags,
) -> OrderKey {
    let mut out = [None; MAX_OUTPUTS_PER_CALL];
    let r = reg
        .apply(
            ClientInput::SendNew {
                cl_ord_id: cid(cl_id),
                instrument_id: inst(),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                qty: nz_qty(order_qty, 0),
                limit_px: Some(px(10_000, 2)),
                stop_px: None,
                expire_at: None,
                exec_inst,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                term_price_scale: 2,
                term_qty_scale: 0,
                user_data: UserData::default(),
                ts: Timestamp(1),
            },
            &mut out,
        )
        .expect("send new");
    assert_eq!(r.outcome, Outcome::Applied);
    let key = r.key.expect("key");

    let ack = reg
        .apply(
            ClientInput::OnAckNew {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid(cl_id)),
                venue_order_id: Some(vid(venue_id)),
                obs_boundary: None,
                ts: Timestamp(2),
            },
            &mut out,
        )
        .expect("ack");
    assert_eq!(ack.outcome, Outcome::Applied);
    key
}

#[allow(clippy::too_many_arguments)]
fn apply_fill(
    reg: &mut ClientRegistry,
    key: OrderKey,
    cl_id: &str,
    venue_id: &str,
    exec_id: &str,
    last_qty: NonZeroQty,
    last_px: Price,
    reported_cum: Option<Qty>,
    ts: u64,
) -> Vec<ClientOutput> {
    let mut out = [None; MAX_OUTPUTS_PER_CALL];
    let r = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid(cl_id)),
                venue_order_id: Some(vid(venue_id)),
                obs_boundary: None,
                exec_id: eid(exec_id),
                last_qty,
                last_px,
                reported_cum,
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(ts),
            },
            &mut out,
        )
        .expect("execution");
    assert_eq!(r.outcome, Outcome::Applied);
    out[..r.outputs_written].iter().flatten().copied().collect()
}

fn replace_with_baseline_reset(
    reg: &mut ClientRegistry,
    key: OrderKey,
    rep_cl_id: &str,
    venue_id: &str,
    order_qty: i64,
    ts_send: u64,
    ts_ack: u64,
) {
    let mut out = [None; MAX_OUTPUTS_PER_CALL];
    let sr = reg
        .apply(
            ClientInput::SendReplace {
                target: OrderRef::Key(key),
                req_cl_ord_id: cid(rep_cl_id),
                new_qty: nz_qty(order_qty, 0),
                new_limit_px: FieldUpdate::Set(px(10_100, 2)),
                new_stop_px: FieldUpdate::Keep,
                new_display_qty: FieldUpdate::Keep,
                new_min_qty: FieldUpdate::Keep,
                new_price_spec: FieldUpdate::Keep,
                new_expire_at: FieldUpdate::Keep,
                ts: Timestamp(ts_send),
            },
            &mut out,
        )
        .expect("send replace");
    assert_eq!(sr.outcome, Outcome::Applied);

    let or = reg
        .apply(
            ClientInput::OnReplaced {
                target: OrderRef::Key(key),
                cl_ord_id: None,
                req_cl_ord_id: Some(cid(rep_cl_id)),
                unsolicited: false,
                venue_order_id: Some(vid(venue_id)),
                new_venue_order_id: None,
                new_qty: nz_qty(order_qty, 0),
                new_limit_px: FieldUpdate::Set(px(10_100, 2)),
                new_stop_px: FieldUpdate::Keep,
                new_display_qty: FieldUpdate::Keep,
                new_min_qty: FieldUpdate::Keep,
                new_price_spec: FieldUpdate::Keep,
                new_expire_at: FieldUpdate::Keep,
                resets_cum_baseline: true,
                obs_boundary: None,
                ts: Timestamp(ts_ack),
            },
            &mut out,
        )
        .expect("on replaced");
    assert_eq!(or.outcome, Outcome::Applied);
}

// ============================================================================
// Item 1: No unnecessary widening, order_qty preflight, safe leaves projection
// ============================================================================

#[test]
fn issue_139_item1_exact_finer_scale_snapshot_does_not_widen_or_make_purgeable() {
    let cfg = RegistryConfig::for_orders(4, [139; 16]);
    let mut reg = ClientRegistry::try_new(cfg).expect("reg");
    let mut out = [None; MAX_OUTPUTS_PER_CALL];

    let key = submit_and_ack(&mut reg, "I1-1", "VI1-1", 10_000_000, ExecInstFlags::NONE);
    apply_fill(
        &mut reg,
        key,
        "I1-1",
        "VI1-1",
        "EI1-1",
        nz_qty(7, 0),
        px(10_000, 2),
        Some(qty(7, 0)),
        3,
    );

    // Same value 7 written at scale 12.
    let mut snap = reg.export_order(key).expect("export");
    snap.closure = ClosureState::Open;
    snap.cum_qty = qty(7_000_000_000_000, 12);
    snap.leaves_qty = None;

    let r = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("I1-1")),
                venue_order_id: Some(vid("VI1-1")),
                snapshot: snap,
                authoritative: false,
                cutover_proven: false,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(4),
            },
            &mut out,
        )
        .expect("snapshot");
    assert_eq!(r.outcome, Outcome::Applied);
    assert_eq!(r.outputs_written, 0);

    let view = reg.get_order(key).expect("view");
    assert_eq!(view.ord_status, OrdStatus::PartiallyFilled);
    assert_eq!(view.acct_qty_scale, 0);
    assert_eq!(view.leaves_qty, qty(9_999_993, 0));
    assert!(!view.needs_reconciliation);

    // Live order must NOT be purgeable!
    let purge_err = reg
        .apply(
            ClientInput::ClientPurge {
                key,
                confirm_discard_history: true,
                ts: Timestamp(5),
            },
            &mut out,
        )
        .expect_err("live order must not purge");
    assert_eq!(
        purge_err,
        OrdstateError::Transition(TransitionError::OrderNotTerminal)
    );

    // Export + AdoptOrder in a fresh registry must succeed cleanly without widen_qty overflow.
    let exported = reg.export_order(key).expect("export after snap");
    assert_eq!(exported.cum_qty, qty(7, 0));
    let mut reg2 = ClientRegistry::try_new(cfg).expect("reg2");
    let adopted = reg2
        .apply(
            ClientInput::AdoptOrder {
                cl_ord_id: Some(cid("I1-1")),
                venue_order_id: Some(vid("VI1-1")),
                instrument_id: inst(),
                snapshot: exported,
                user_data: UserData::default(),
                ts: Timestamp(6),
            },
            &mut out,
        )
        .expect("adopt exported order");
    assert_eq!(adopted.outcome, Outcome::Applied);

    reg.check_invariants().expect("invariants");
    reg2.check_invariants().expect("invariants reg2");
}

#[test]
fn issue_139_item1_variants_zero_at_scale12_small_order_and_genuine_overflow_preflight() {
    let cfg = RegistryConfig::for_orders(8, [140; 16]);
    let mut reg = ClientRegistry::try_new(cfg).expect("reg");
    let mut out = [None; MAX_OUTPUTS_PER_CALL];

    // Variant A: New order of 10_000_000, snapshot cum_qty = Qty(0, 12) -> no widening,
    // subsequent large fills succeed without NumericOverflow.
    let k1 = submit_and_ack(&mut reg, "I1A", "VI1A", 10_000_000, ExecInstFlags::NONE);
    let mut snap0 = reg.export_order(k1).expect("export k1");
    snap0.cum_qty = qty(0, 12);
    snap0.leaves_qty = None;
    let r0 = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(k1),
                cl_ord_id: Some(cid("I1A")),
                venue_order_id: Some(vid("VI1A")),
                snapshot: snap0,
                authoritative: false,
                cutover_proven: false,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(3),
            },
            &mut out,
        )
        .expect("snap 0e-12");
    assert_eq!(r0.outcome, Outcome::Applied);
    assert_eq!(r0.outputs_written, 0);
    let v1 = reg.get_order(k1).expect("v1");
    assert_eq!(v1.acct_qty_scale, 0);
    assert_eq!(v1.leaves_qty, qty(10_000_000, 0));

    let e1 = apply_fill(
        &mut reg,
        k1,
        "I1A",
        "VI1A",
        "E1A-1",
        nz_qty(9_000_000, 0),
        px(10_000, 2),
        Some(qty(9_000_000, 0)),
        4,
    );
    assert!(
        !e1.iter()
            .any(|o| matches!(o, ClientOutput::NumericOverflow { .. }))
    );
    let e2 = apply_fill(
        &mut reg,
        k1,
        "I1A",
        "VI1A",
        "E1A-2",
        nz_qty(500_000, 0),
        px(10_000, 2),
        Some(qty(9_500_000, 0)),
        5,
    );
    assert!(
        !e2.iter()
            .any(|o| matches!(o, ClientOutput::NumericOverflow { .. }))
    );
    assert_eq!(reg.get_order(k1).expect("v1b").leaves_qty, qty(500_000, 0));

    // Variant B: Small order (qty 100), fill 7, snapshot cum_qty = Qty(7_000_000_000_000, 12)
    // must keep acct_qty_scale == 0 in view and export.
    let k2 = submit_and_ack(&mut reg, "I1B", "VI1B", 100, ExecInstFlags::NONE);
    apply_fill(
        &mut reg,
        k2,
        "I1B",
        "VI1B",
        "E1B-1",
        nz_qty(7, 0),
        px(10_000, 2),
        Some(qty(7, 0)),
        6,
    );
    let mut snap_small = reg.export_order(k2).expect("export k2");
    snap_small.cum_qty = qty(7_000_000_000_000, 12);
    snap_small.leaves_qty = None;
    let r_small = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(k2),
                cl_ord_id: Some(cid("I1B")),
                venue_order_id: Some(vid("VI1B")),
                snapshot: snap_small,
                authoritative: false,
                cutover_proven: false,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(7),
            },
            &mut out,
        )
        .expect("snap small");
    assert_eq!(r_small.outcome, Outcome::Applied);
    assert_eq!(reg.get_order(k2).expect("v2").acct_qty_scale, 0);
    assert_eq!(reg.export_order(k2).expect("exp k2").cum_qty.scale(), 0);

    // Variant C: Genuine widening needed (Qty(1, 12)) on order_qty 10_000_000 ->
    // order_qty preflight fails cleanly with NumericOverflow without mutating scale or leaves.
    let k3 = submit_and_ack(&mut reg, "I1C", "VI1C", 10_000_000, ExecInstFlags::NONE);
    let mut snap_ovf = reg.export_order(k3).expect("export k3");
    snap_ovf.cum_qty = qty(1, 12);
    snap_ovf.leaves_qty = None;
    let r_ovf = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(k3),
                cl_ord_id: Some(cid("I1C")),
                venue_order_id: Some(vid("VI1C")),
                snapshot: snap_ovf,
                authoritative: false,
                cutover_proven: false,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(8),
            },
            &mut out,
        )
        .expect("snap ovf");
    assert_eq!(r_ovf.outcome, Outcome::Applied);
    let emitted: Vec<ClientOutput> = out[..r_ovf.outputs_written]
        .iter()
        .flatten()
        .copied()
        .collect();
    assert!(
        emitted
            .iter()
            .any(|o| matches!(o, ClientOutput::NumericOverflow { .. })),
        "expected NumericOverflow, got {emitted:?}"
    );
    let v3 = reg.get_order(k3).expect("v3");
    assert_eq!(v3.acct_qty_scale, 0);
    assert_eq!(v3.ord_status, OrdStatus::New);
    assert_eq!(v3.leaves_qty, qty(10_000_000, 0));
    assert!(v3.needs_reconciliation);

    // Variant D: OnExecution with genuine scale-12 fill on order_qty 10_000_000 also
    // preflights order_qty and routes to NumericOverflow without corrupting leaves.
    let k4 = submit_and_ack(&mut reg, "I1D", "VI1D", 10_000_000, ExecInstFlags::NONE);
    let exec_ovf = apply_fill(
        &mut reg,
        k4,
        "I1D",
        "VI1D",
        "E1D-1",
        nz_qty(1, 12),
        px(10_000, 2),
        Some(qty(1, 12)),
        9,
    );
    assert!(
        exec_ovf
            .iter()
            .any(|o| matches!(o, ClientOutput::NumericOverflow { .. })),
        "expected NumericOverflow on exec, got {exec_ovf:?}"
    );
    let v4 = reg.get_order(k4).expect("v4");
    assert_eq!(v4.acct_qty_scale, 0);
    assert_eq!(v4.ord_status, OrdStatus::New);
    assert_eq!(v4.leaves_qty, qty(10_000_000, 0));

    // Variant E: accepted_qty_scale > acct_qty_scale (via OnReplaced to 100.5 at scale 1
    // while acct_qty_scale == 0) never reads order_qty mantissa (1005) at scale 0!
    let k5 = submit_and_ack(&mut reg, "I1E", "VI1E", 100, ExecInstFlags::NONE);
    let rep_res = reg
        .apply(
            ClientInput::OnReplaced {
                target: OrderRef::Key(k5),
                cl_ord_id: None,
                req_cl_ord_id: None,
                unsolicited: true,
                venue_order_id: Some(vid("VI1E")),
                new_venue_order_id: None,
                new_qty: nz_qty(1005, 1),
                new_limit_px: FieldUpdate::Keep,
                new_stop_px: FieldUpdate::Keep,
                new_display_qty: FieldUpdate::Keep,
                new_min_qty: FieldUpdate::Keep,
                new_price_spec: FieldUpdate::Keep,
                new_expire_at: FieldUpdate::Keep,
                resets_cum_baseline: false,
                obs_boundary: None,
                ts: Timestamp(10),
            },
            &mut out,
        )
        .expect("unsolicited replace");
    assert_eq!(rep_res.outcome, Outcome::Applied);
    let v5 = reg.get_order(k5).expect("v5");
    assert_eq!(v5.accepted_qty_scale, 1);
    assert_eq!(v5.acct_qty_scale, 0);
    assert_eq!(v5.leaves_qty, qty(1005, 1)); // exact 100.5 at accepted_qty_scale (Issue #155)

    reg.check_invariants().expect("invariants");
}

// ============================================================================
// Item 2: Stale / regressed check runs BEFORE overflow path
// ============================================================================

#[test]
fn issue_139_item2_stale_and_regressed_snapshots_discarded_before_overflow() {
    let cfg = RegistryConfig::for_orders(4, [141; 16]);
    let mut reg = ClientRegistry::try_new(cfg).expect("reg");
    let mut out = [None; MAX_OUTPUTS_PER_CALL];

    // Order with 1e9 filled, then canceled.
    let key = submit_and_ack(
        &mut reg,
        "I2-1",
        "VI2-1",
        10_000_000_000,
        ExecInstFlags::NONE,
    );
    apply_fill(
        &mut reg,
        key,
        "I2-1",
        "VI2-1",
        "EI2-1",
        nz_qty(1_000_000_000, 0),
        px(100, 2),
        Some(qty(1_000_000_000, 0)),
        3,
    );

    // Regressed open non-auth snapshot on OPEN order: Ignored(Stale), no overflow.
    let mut stale_snap = reg.export_order(key).expect("export");
    stale_snap.closure = ClosureState::Open;
    stale_snap.cum_qty = qty(1, 12);
    stale_snap.leaves_qty = None;

    let r_open_stale = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("I2-1")),
                venue_order_id: Some(vid("VI2-1")),
                snapshot: stale_snap,
                authoritative: false,
                cutover_proven: false,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(4),
            },
            &mut out,
        )
        .expect("regressed open snap");
    assert_eq!(r_open_stale.outcome, Outcome::Ignored(IgnoreReason::Stale));
    assert_eq!(r_open_stale.outputs_written, 0);
    assert!(!reg.get_order(key).expect("v").needs_reconciliation);

    // Cancel the order.
    let cxl = reg
        .apply(
            ClientInput::OnCanceled {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("I2-1")),
                venue_order_id: Some(vid("VI2-1")),
                obs_boundary: None,
                reported_cum: Some(qty(1_000_000_000, 0)),
                reported_leaves: Some(qty(0, 0)),
                reported_avg_px: None,
                ts: Timestamp(5),
            },
            &mut out,
        )
        .expect("cancel");
    assert_eq!(cxl.outcome, Outcome::Applied);

    // Apply stale, open, non-authoritative snapshot with cum_qty: Qty(1, 12) three times.
    for i in 0..3 {
        let r = reg
            .apply(
                ClientInput::OnOrderSnapshot {
                    target: OrderRef::Key(key),
                    cl_ord_id: Some(cid("I2-1")),
                    venue_order_id: Some(vid("VI2-1")),
                    snapshot: stale_snap,
                    authoritative: false,
                    cutover_proven: false,
                    resolved_cancel_req_id: None,
                    resolved_replace_req_id: None,
                    ts: Timestamp(6 + i),
                },
                &mut out,
            )
            .expect("stale snap on closed");
        assert_eq!(r.outcome, Outcome::Ignored(IgnoreReason::Stale));
        assert_eq!(r.outputs_written, 0);
        assert!(!reg.get_order(key).expect("v").needs_reconciliation);
    }

    // Authoritative unordered rollback snapshot with Qty(1, 12) must emit UnorderedSnapshotRollback,
    // NOT NumericOverflow.
    let r_auth = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("I2-1")),
                venue_order_id: Some(vid("VI2-1")),
                snapshot: stale_snap,
                authoritative: true,
                cutover_proven: false,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(10),
            },
            &mut out,
        )
        .expect("auth rollback");
    assert_eq!(
        r_auth.outcome,
        Outcome::Uncertain(UncertainReason::UnorderedSnapshotRollback)
    );

    reg.check_invariants().expect("invariants");
}

// ============================================================================
// Item 3: cum_baseline consistency across snapshots, busts, corrects, and
//         fills without reported_cum
// ============================================================================

#[test]
fn issue_139_item3_authoritative_and_non_auth_snapshots_agree_under_cum_baseline() {
    let cfg = RegistryConfig::for_orders(4, [142; 16]);
    let mut reg = ClientRegistry::try_new(cfg).expect("reg");
    let mut out = [None; MAX_OUTPUTS_PER_CALL];

    let key = submit_and_ack(&mut reg, "I3A", "VI3A", 100, ExecInstFlags::NONE);
    apply_fill(
        &mut reg,
        key,
        "I3A",
        "VI3A",
        "E3A-PRE",
        nz_qty(10, 0),
        px(10_000, 2),
        Some(qty(10, 0)),
        3,
    );
    replace_with_baseline_reset(&mut reg, key, "I3A-R", "VI3A", 100, 4, 5);
    apply_fill(
        &mut reg,
        key,
        "I3A-R",
        "VI3A",
        "E3A-POST",
        nz_qty(5, 0),
        px(10_100, 2),
        Some(qty(5, 0)),
        6,
    );

    // Venue reports cum_qty = 5 since replace (true total = 10 + 5 = 15).
    let mut snap = reg.export_order(key).expect("export");
    snap.cum_qty = qty(5, 0);
    snap.leaves_qty = Some(qty(85, 0));

    // Authoritative snapshot (cutover_proven = true): no LevelAdjusted, accounted stays 15!
    let r_auth = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("I3A-R")),
                venue_order_id: Some(vid("VI3A")),
                snapshot: snap,
                authoritative: true,
                cutover_proven: true,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(7),
            },
            &mut out,
        )
        .expect("auth snap");
    assert_eq!(r_auth.outcome, Outcome::Applied);
    assert_eq!(r_auth.outputs_written, 0);
    let v_auth = reg.get_order(key).expect("v_auth");
    assert_eq!(v_auth.cum_accounted, qty(15, 0));
    assert_eq!(v_auth.cum_reported, qty(15, 0));

    // Same snapshot non-authoritative right after: Applied [], no Gap, cum_reported stays 15!
    let r_non_auth = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("I3A-R")),
                venue_order_id: Some(vid("VI3A")),
                snapshot: snap,
                authoritative: false,
                cutover_proven: false,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(8),
            },
            &mut out,
        )
        .expect("non-auth snap");
    assert_eq!(r_non_auth.outcome, Outcome::Applied);
    assert_eq!(r_non_auth.outputs_written, 0);
    let v_non_auth = reg.get_order(key).expect("v_non_auth");
    assert_eq!(v_non_auth.cum_accounted, qty(15, 0));
    assert_eq!(v_non_auth.cum_reported, qty(15, 0));

    reg.check_invariants().expect("invariants");
}

#[test]
fn issue_139_item3_bust_and_correct_of_pre_reset_fill_adjust_cum_baseline() {
    let cfg = RegistryConfig::for_orders(8, [143; 16]);
    let mut reg = ClientRegistry::try_new(cfg).expect("reg");
    let mut out = [None; MAX_OUTPUTS_PER_CALL];

    // Case 1: Bust pre-reset fill, then closing non-auth snapshot with cum_qty = 5 -> no Gap!
    let k1 = submit_and_ack(&mut reg, "I3B1", "VI3B1", 100, ExecInstFlags::NONE);
    apply_fill(
        &mut reg,
        k1,
        "I3B1",
        "VI3B1",
        "E3B1-PRE",
        nz_qty(10, 0),
        px(10_000, 2),
        Some(qty(10, 0)),
        3,
    );
    replace_with_baseline_reset(&mut reg, k1, "I3B1-R", "VI3B1", 100, 4, 5);
    apply_fill(
        &mut reg,
        k1,
        "I3B1-R",
        "VI3B1",
        "E3B1-POST",
        nz_qty(5, 0),
        px(10_100, 2),
        Some(qty(5, 0)),
        6,
    );

    let bust = reg
        .apply(
            ClientInput::OnTradeCancel {
                target: OrderRef::Key(k1),
                cl_ord_id: Some(cid("I3B1-R")),
                venue_order_id: Some(vid("VI3B1")),
                obs_boundary: None,
                exec_id: eid("E3B1-BUST"),
                exec_ref_id: eid("E3B1-PRE"),
                rev_num: None,
                reported_cum: None,
                reported_leaves: None,
                reported_status: None,
                freshness_proven: false,
                predecessor_proven: false,
                ts: Timestamp(7),
            },
            &mut out,
        )
        .expect("bust pre-reset");
    assert_eq!(bust.outcome, Outcome::Applied);

    let mut snap1 = reg.export_order(k1).expect("export k1");
    snap1.closure = ClosureState::Canceled;
    snap1.cum_qty = qty(5, 0);
    snap1.leaves_qty = Some(qty(0, 0));
    let r1 = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(k1),
                cl_ord_id: Some(cid("I3B1-R")),
                venue_order_id: Some(vid("VI3B1")),
                snapshot: snap1,
                authoritative: false,
                cutover_proven: false,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(8),
            },
            &mut out,
        )
        .expect("snap after bust");
    assert_eq!(r1.outcome, Outcome::Applied);
    let emitted1: Vec<ClientOutput> = out[..r1.outputs_written]
        .iter()
        .flatten()
        .copied()
        .collect();
    assert!(
        !emitted1
            .iter()
            .any(|o| matches!(o, ClientOutput::Gap { .. })),
        "unexpected Gap after pre-reset bust: {emitted1:?}"
    );
    let v1 = reg.get_order(k1).expect("v1");
    assert_eq!(v1.cum_accounted, qty(5, 0));
    assert_eq!(v1.cum_reported, qty(5, 0));

    // Case 2: Same bust followed by OnCanceled { reported_cum: Some(5) } -> no Gap!
    let k2 = submit_and_ack(&mut reg, "I3B2", "VI3B2", 100, ExecInstFlags::NONE);
    apply_fill(
        &mut reg,
        k2,
        "I3B2",
        "VI3B2",
        "E3B2-PRE",
        nz_qty(10, 0),
        px(10_000, 2),
        Some(qty(10, 0)),
        10,
    );
    replace_with_baseline_reset(&mut reg, k2, "I3B2-R", "VI3B2", 100, 11, 12);
    apply_fill(
        &mut reg,
        k2,
        "I3B2-R",
        "VI3B2",
        "E3B2-POST",
        nz_qty(5, 0),
        px(10_100, 2),
        Some(qty(5, 0)),
        13,
    );
    let _ = reg
        .apply(
            ClientInput::OnTradeCancel {
                target: OrderRef::Key(k2),
                cl_ord_id: Some(cid("I3B2-R")),
                venue_order_id: Some(vid("VI3B2")),
                obs_boundary: None,
                exec_id: eid("E3B2-BUST"),
                exec_ref_id: eid("E3B2-PRE"),
                rev_num: None,
                reported_cum: None,
                reported_leaves: None,
                reported_status: None,
                freshness_proven: false,
                predecessor_proven: false,
                ts: Timestamp(14),
            },
            &mut out,
        )
        .expect("bust k2");
    let cxl2 = reg
        .apply(
            ClientInput::OnCanceled {
                target: OrderRef::Key(k2),
                cl_ord_id: Some(cid("I3B2-R")),
                venue_order_id: Some(vid("VI3B2")),
                obs_boundary: None,
                reported_cum: Some(qty(5, 0)),
                reported_leaves: Some(qty(0, 0)),
                reported_avg_px: None,
                ts: Timestamp(15),
            },
            &mut out,
        )
        .expect("cancel k2");
    let emitted2: Vec<ClientOutput> = out[..cxl2.outputs_written]
        .iter()
        .flatten()
        .copied()
        .collect();
    assert!(
        !emitted2
            .iter()
            .any(|o| matches!(o, ClientOutput::Gap { .. })),
        "unexpected Gap on cancel after pre-reset bust: {emitted2:?}"
    );
    assert_eq!(reg.get_order(k2).expect("v2").cum_reported, qty(5, 0));

    // Case 3: Correct pre-reset fill from 10 to 4 -> baseline becomes 4; snapshot cum 5 -> total 9, no Gap!
    let k3 = submit_and_ack(&mut reg, "I3B3", "VI3B3", 100, ExecInstFlags::NONE);
    apply_fill(
        &mut reg,
        k3,
        "I3B3",
        "VI3B3",
        "E3B3-PRE",
        nz_qty(10, 0),
        px(10_000, 2),
        Some(qty(10, 0)),
        20,
    );
    replace_with_baseline_reset(&mut reg, k3, "I3B3-R", "VI3B3", 100, 21, 22);
    apply_fill(
        &mut reg,
        k3,
        "I3B3-R",
        "VI3B3",
        "E3B3-POST",
        nz_qty(5, 0),
        px(10_100, 2),
        Some(qty(5, 0)),
        23,
    );
    let corr3 = reg
        .apply(
            ClientInput::OnTradeCorrect {
                target: OrderRef::Key(k3),
                cl_ord_id: Some(cid("I3B3-R")),
                venue_order_id: Some(vid("VI3B3")),
                obs_boundary: None,
                exec_id: eid("E3B3-CORR"),
                exec_ref_id: eid("E3B3-PRE"),
                rev_num: None,
                new_qty: nz_qty(4, 0),
                new_px: px(10_000, 2),
                reported_cum: None,
                reported_leaves: None,
                reported_status: None,
                freshness_proven: false,
                predecessor_proven: false,
                ts: Timestamp(24),
            },
            &mut out,
        )
        .expect("correct k3");
    assert_eq!(corr3.outcome, Outcome::Applied);
    let mut snap3 = reg.export_order(k3).expect("export k3");
    snap3.closure = ClosureState::Canceled;
    snap3.cum_qty = qty(5, 0);
    snap3.leaves_qty = Some(qty(0, 0));
    let r3 = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(k3),
                cl_ord_id: Some(cid("I3B3-R")),
                venue_order_id: Some(vid("VI3B3")),
                snapshot: snap3,
                authoritative: false,
                cutover_proven: false,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(25),
            },
            &mut out,
        )
        .expect("snap k3");
    let emitted3: Vec<ClientOutput> = out[..r3.outputs_written]
        .iter()
        .flatten()
        .copied()
        .collect();
    assert!(
        !emitted3
            .iter()
            .any(|o| matches!(o, ClientOutput::Gap { .. })),
        "unexpected Gap after pre-reset correct: {emitted3:?}"
    );
    let v3 = reg.get_order(k3).expect("v3");
    assert_eq!(v3.cum_accounted, qty(9, 0));
    assert_eq!(v3.cum_reported, qty(9, 0));

    reg.check_invariants().expect("invariants");
}

#[test]
fn issue_139_item3_baseline_uses_cum_accounted_when_pre_reset_fills_omit_reported_cum() {
    let cfg = RegistryConfig::for_orders(4, [144; 16]);
    let mut reg = ClientRegistry::try_new(cfg).expect("reg");
    let mut out = [None; MAX_OUTPUTS_PER_CALL];

    let key = submit_and_ack(&mut reg, "I3C", "VI3C", 100, ExecInstFlags::NONE);
    // Pre-reset fill with reported_cum: None (cum_accounted = 10, cum_reported = 0).
    apply_fill(
        &mut reg,
        key,
        "I3C",
        "VI3C",
        "E3C-PRE",
        nz_qty(10, 0),
        px(10_000, 2),
        None,
        3,
    );
    replace_with_baseline_reset(&mut reg, key, "I3C-R", "VI3C", 100, 4, 5);
    // Post-reset fill of 5 (reported_cum: None -> cum_accounted = 15).
    apply_fill(
        &mut reg,
        key,
        "I3C-R",
        "VI3C",
        "E3C-POST",
        nz_qty(5, 0),
        px(10_100, 2),
        None,
        6,
    );

    // Venue cumulative of 12 since replace -> true total 22, missing = 7 -> Gap(7).
    let mut snap12 = reg.export_order(key).expect("export");
    snap12.cum_qty = qty(12, 0);
    snap12.leaves_qty = None;
    let r12 = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("I3C-R")),
                venue_order_id: Some(vid("VI3C")),
                snapshot: snap12,
                authoritative: false,
                cutover_proven: false,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(7),
            },
            &mut out,
        )
        .expect("snap 12");
    let e12: Vec<ClientOutput> = out[..r12.outputs_written]
        .iter()
        .flatten()
        .copied()
        .collect();
    assert!(
        e12.iter().any(|o| matches!(
            o,
            ClientOutput::Gap { missing_qty, .. } if *missing_qty == qty(7, 0)
        )),
        "expected Gap(7), got {e12:?}"
    );

    // Venue cumulative of 20 since replace -> true total 30, missing = 15 -> Gap(15).
    let mut snap20 = reg.export_order(key).expect("export");
    snap20.cum_qty = qty(20, 0);
    snap20.leaves_qty = None;
    let r20 = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("I3C-R")),
                venue_order_id: Some(vid("VI3C")),
                snapshot: snap20,
                authoritative: false,
                cutover_proven: false,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(8),
            },
            &mut out,
        )
        .expect("snap 20");
    let e20: Vec<ClientOutput> = out[..r20.outputs_written]
        .iter()
        .flatten()
        .copied()
        .collect();
    assert!(
        e20.iter().any(|o| matches!(
            o,
            ClientOutput::Gap { missing_qty, .. } if *missing_qty == qty(15, 0)
        )),
        "expected Gap(15), got {e20:?}"
    );

    reg.check_invariants().expect("invariants");
}

// ============================================================================
// Item 4: AllOrNonePartialClosure on late fill; Gap on bust / correct
// ============================================================================

#[test]
fn issue_139_item4_aon_partial_closure_on_late_fill_and_gap_on_bust_and_correct() {
    let cfg = RegistryConfig::for_orders(8, [145; 16]);
    let mut reg = ClientRegistry::try_new(cfg).expect("reg");
    let mut out = [None; MAX_OUTPUTS_PER_CALL];

    // 4a. AON order closed by snapshot at cum 0; late fill of 10 arrives ->
    // emits ExecutionApplied, LateFillAfterClose, AND AllOrNonePartialClosure(10/100).
    let k_aon = submit_and_ack(
        &mut reg,
        "I4-AON",
        "VI4-AON",
        100,
        ExecInstFlags::from_bits(ExecInstFlags::ALL_OR_NONE),
    );
    let mut close_snap = reg.export_order(k_aon).expect("export aon");
    close_snap.closure = ClosureState::Canceled;
    close_snap.cum_qty = qty(0, 0);
    close_snap.leaves_qty = Some(qty(0, 0));
    let r_close = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(k_aon),
                cl_ord_id: Some(cid("I4-AON")),
                venue_order_id: Some(vid("VI4-AON")),
                snapshot: close_snap,
                authoritative: false,
                cutover_proven: false,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(3),
            },
            &mut out,
        )
        .expect("close aon at 0");
    assert_eq!(r_close.outcome, Outcome::Applied);

    let late_outputs = apply_fill(
        &mut reg,
        k_aon,
        "I4-AON",
        "VI4-AON",
        "E4-LATE",
        nz_qty(10, 0),
        px(10_000, 2),
        Some(qty(10, 0)),
        4,
    );
    assert!(
        late_outputs
            .iter()
            .any(|o| matches!(o, ClientOutput::LateFillAfterClose { .. })),
        "expected LateFillAfterClose, got {late_outputs:?}"
    );
    assert!(
        late_outputs.iter().any(|o| matches!(
            o,
            ClientOutput::AllOrNonePartialClosure {
                cum_qty,
                order_qty,
                ..
            } if *cum_qty == qty(10, 0) && *order_qty == qty(100, 0)
        )),
        "expected AllOrNonePartialClosure(10/100) on late fill, got {late_outputs:?}"
    );

    // 4b. Fills of 10 and 30 (reported_cum = 40), then bust of 30 that still reports 40 -> Gap(30).
    let k_bust = submit_and_ack(&mut reg, "I4-BUST", "VI4-BUST", 100, ExecInstFlags::NONE);
    apply_fill(
        &mut reg,
        k_bust,
        "I4-BUST",
        "VI4-BUST",
        "E4B-1",
        nz_qty(10, 0),
        px(10_000, 2),
        Some(qty(10, 0)),
        5,
    );
    apply_fill(
        &mut reg,
        k_bust,
        "I4-BUST",
        "VI4-BUST",
        "E4B-2",
        nz_qty(30, 0),
        px(10_000, 2),
        Some(qty(40, 0)),
        6,
    );
    let r_bust = reg
        .apply(
            ClientInput::OnTradeCancel {
                target: OrderRef::Key(k_bust),
                cl_ord_id: Some(cid("I4-BUST")),
                venue_order_id: Some(vid("VI4-BUST")),
                obs_boundary: None,
                exec_id: eid("E4B-CXL"),
                exec_ref_id: eid("E4B-2"),
                rev_num: None,
                reported_cum: Some(qty(40, 0)),
                reported_leaves: None,
                reported_status: None,
                freshness_proven: false,
                predecessor_proven: false,
                ts: Timestamp(7),
            },
            &mut out,
        )
        .expect("bust with stale reported_cum 40");
    assert_eq!(r_bust.outcome, Outcome::Applied);
    let bust_out: Vec<ClientOutput> = out[..r_bust.outputs_written]
        .iter()
        .flatten()
        .copied()
        .collect();
    assert!(
        bust_out.iter().any(|o| matches!(
            o,
            ClientOutput::Gap { missing_qty, .. } if *missing_qty == qty(30, 0)
        )),
        "expected Gap(30) on bust, got {bust_out:?}"
    );

    // 4c. Fill of 10 (reported_cum = 10), then correction from 10 to 4 that still reports 10 -> Gap(6).
    let k_corr = submit_and_ack(&mut reg, "I4-CORR", "VI4-CORR", 100, ExecInstFlags::NONE);
    apply_fill(
        &mut reg,
        k_corr,
        "I4-CORR",
        "VI4-CORR",
        "E4C-1",
        nz_qty(10, 0),
        px(10_000, 2),
        Some(qty(10, 0)),
        8,
    );
    let r_corr = reg
        .apply(
            ClientInput::OnTradeCorrect {
                target: OrderRef::Key(k_corr),
                cl_ord_id: Some(cid("I4-CORR")),
                venue_order_id: Some(vid("VI4-CORR")),
                obs_boundary: None,
                exec_id: eid("E4C-MOD"),
                exec_ref_id: eid("E4C-1"),
                rev_num: None,
                new_qty: nz_qty(4, 0),
                new_px: px(10_000, 2),
                reported_cum: Some(qty(10, 0)),
                reported_leaves: None,
                reported_status: None,
                freshness_proven: false,
                predecessor_proven: false,
                ts: Timestamp(9),
            },
            &mut out,
        )
        .expect("correct with stale reported_cum 10");
    assert_eq!(r_corr.outcome, Outcome::Applied);
    let corr_out: Vec<ClientOutput> = out[..r_corr.outputs_written]
        .iter()
        .flatten()
        .copied()
        .collect();
    assert!(
        corr_out.iter().any(|o| matches!(
            o,
            ClientOutput::Gap { missing_qty, .. } if *missing_qty == qty(6, 0)
        )),
        "expected Gap(6) on correct, got {corr_out:?}"
    );

    reg.check_invariants().expect("invariants");
}
