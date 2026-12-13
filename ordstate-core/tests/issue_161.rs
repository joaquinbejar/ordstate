#![allow(missing_docs)]

//! Regression tests for Issue #161 (`ordstate-core`).
//!
//! 1. Contradictory zero leaves with `reported_status` `Filled` (`'2'`) or unknown (`'Z'`)
//!    below `order_qty` must emit `ReconciliationRequired(ConflictingCorrection)` and remain
//!    non-purgeable.
//! 2. `AllOrNonePartialClosure` on an authoritative snapshot must be evaluated after
//!    `history_incomplete` is latched so it sees the snapshot's effective `cum_qty`.
//! 3. `AllOrNonePartialClosure` must not repeat on a late fill that leaves effective `cum_qty`
//!    unchanged.
//! 4. `OrderView.leaves_qty` must keep one consistent decimal scale (`max(acct, accepted)`)
//!    across calls regardless of whether `reported_leaves` is present or the order is closed.
//! 5. Without observation boundaries, a fill without `reported_cum` arriving after
//!    `OnReplaced { resets_cum_baseline: true }` must not be charged to the pre-reset baseline,
//!    erring conservatively towards reporting the full `Gap`.

use ordstate_core::client::inputs::{ClientInput, OrderSnapshot};
use ordstate_core::client::outputs::ClientOutput;
use ordstate_core::client::registry::ClientRegistry;
use ordstate_core::error::{OrdstateError, TransitionError};
use ordstate_core::types::config::RegistryConfig;
use ordstate_core::types::enums::{
    AckState, ClosureState, ExecRestatementReason, OrdStatus, OrdType, ReconcileReason,
    ReportedStatus, Side, TimeInForce,
};
use ordstate_core::types::fixed::{NonZeroQty, Price, Qty};
use ordstate_core::types::ids::{
    ClOrdId, ExecId, InstrumentId, ObsBoundary, OrderKey, OrderRef, SeqNum, UserData, VenueOrderId,
};
use ordstate_core::types::modifiers::{ExecInstFlags, FieldUpdate, PriceSpec};
use ordstate_core::types::outcomes::Outcome;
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
    Qty::try_new(m, s).expect("valid qty")
}

fn nz_qty(m: i64, s: u8) -> NonZeroQty {
    NonZeroQty::try_new(m, s).expect("valid nz_qty")
}

fn px(m: i64, s: u8) -> Price {
    Price::try_new(m, s).expect("valid px")
}

fn ob(epoch: u64, seq: u64) -> ObsBoundary {
    ObsBoundary::new(epoch, SeqNum::try_new(seq).expect("seq"))
}

fn new_reg() -> ClientRegistry {
    ClientRegistry::try_new(RegistryConfig::for_orders(64, [23u8; 16])).expect("reg")
}

fn submit_and_ack(
    reg: &mut ClientRegistry,
    cl_ord_id: &str,
    venue_order_id: &str,
    order_qty: NonZeroQty,
    exec_inst: ExecInstFlags,
) -> OrderKey {
    let mut out = [None; MAX_OUTPUTS_PER_CALL];
    let sub = reg
        .apply(
            ClientInput::SendNew {
                cl_ord_id: cid(cl_ord_id),
                instrument_id: inst(),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                qty: order_qty,
                limit_px: Some(px(10_000, 2)),
                stop_px: None,
                expire_at: None,
                exec_inst,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                term_price_scale: 2,
                term_qty_scale: order_qty.scale(),
                user_data: UserData::default(),
                ts: Timestamp(1),
            },
            &mut out,
        )
        .expect("send new");
    assert_eq!(sub.outcome, Outcome::Applied);
    let key = sub.key.expect("key");

    let ack = reg
        .apply(
            ClientInput::OnAckNew {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid(cl_ord_id)),
                venue_order_id: Some(vid(venue_order_id)),
                obs_boundary: None,
                ts: Timestamp(2),
            },
            &mut out,
        )
        .expect("ack");
    assert_eq!(ack.outcome, Outcome::Applied);
    key
}

fn collect_outputs(out: &[Option<ClientOutput>], n: usize) -> Vec<ClientOutput> {
    out[..n].iter().filter_map(|o| *o).collect()
}

// ============================================================================
// Item 1: Zero leaves with status `Filled` ('2') or unknown ('Z') below order_qty
// ============================================================================

#[test]
fn issue_161_1_bust_zero_leaves_with_filled_or_unknown_status_blocks_purge() {
    for (label, status_byte, expect_unsupported) in
        [("filled", b'2', false), ("unknown", b'Z', true)]
    {
        let mut reg = new_reg();
        let mut out = [None; MAX_OUTPUTS_PER_CALL];
        let cl = format!("C161-1-{label}");
        let vn = format!("V161-1-{label}");
        let key = submit_and_ack(&mut reg, &cl, &vn, nz_qty(100, 0), ExecInstFlags::NONE);

        // Fill E1 = 40 (reported_cum = 40), Fill E2 = 20 (reported_cum = 60).
        for (exec, q, rc, ts) in [("E1", 40, 40, 3), ("E2", 20, 60, 4)] {
            let res = reg
                .apply(
                    ClientInput::OnExecution {
                        target: OrderRef::Key(key),
                        cl_ord_id: Some(cid(&cl)),
                        venue_order_id: Some(vid(&vn)),
                        obs_boundary: None,
                        exec_id: eid(exec),
                        last_qty: nz_qty(q, 0),
                        last_px: px(10_000, 2),
                        reported_cum: Some(qty(rc, 0)),
                        reported_leaves: None,
                        reported_avg_px: None,
                        reported_status: None,
                        alias_segment: None,
                        freshness_proven: false,
                        ts: Timestamp(ts),
                    },
                    &mut out,
                )
                .expect("fill");
            assert_eq!(res.outcome, Outcome::Applied);
        }

        // OnTradeCancel of E2 with reported_cum = 40, reported_leaves = 0, reported_status = '2' / 'Z'.
        let bust = reg
            .apply(
                ClientInput::OnTradeCancel {
                    target: OrderRef::Key(key),
                    cl_ord_id: Some(cid(&cl)),
                    venue_order_id: Some(vid(&vn)),
                    obs_boundary: None,
                    exec_id: eid("E2-BUST"),
                    exec_ref_id: eid("E2"),
                    rev_num: Some(1),
                    reported_cum: Some(qty(40, 0)),
                    reported_leaves: Some(qty(0, 0)),
                    reported_status: Some(ReportedStatus::new(status_byte)),
                    predecessor_proven: false,
                    freshness_proven: false,
                    ts: Timestamp(5),
                },
                &mut out,
            )
            .expect("bust");
        assert_eq!(bust.outcome, Outcome::Applied);
        let outs = collect_outputs(&out, bust.outputs_written);

        assert!(
            outs.iter().any(|o| matches!(
                o,
                ClientOutput::ReconciliationRequired {
                    reason: ReconcileReason::ConflictingCorrection,
                    ..
                }
            )),
            "{label}: expected ReconciliationRequired(ConflictingCorrection) in {outs:?}"
        );
        if expect_unsupported {
            assert!(
                outs.iter().any(|o| matches!(
                    o,
                    ClientOutput::UnsupportedStatus { fix_byte, .. } if *fix_byte == status_byte
                )),
                "{label}: expected UnsupportedStatus in {outs:?}"
            );
        }

        let view = reg.get_order(key).expect("view");
        assert_eq!(view.ord_status, OrdStatus::PartiallyFilled, "{label}");
        assert_eq!(view.closure, ClosureState::Open, "{label}");
        assert_eq!(view.leaves_qty, qty(60, 0), "{label}");
        assert!(view.needs_reconciliation, "{label}");

        let purge = reg.apply(
            ClientInput::ClientPurge {
                key,
                confirm_discard_history: true,
                ts: Timestamp(6),
            },
            &mut out,
        );
        assert_eq!(
            purge,
            Err(OrdstateError::Transition(TransitionError::OrderNotTerminal)),
            "{label}: open order must not be purgeable"
        );
        reg.check_invariants().expect("invariants");
    }
}

// ============================================================================
// Item 2: Authoritative snapshot AON partial closure evaluated post-snapshot
// ============================================================================

#[test]
fn issue_161_2_authoritative_snapshot_aon_uses_post_snapshot_cum() {
    let cases = [
        // (initial_fill, snap_closure, snap_cum, expected_aon_cum)
        (60, ClosureState::Canceled, 40, Some(40)),
        (100, ClosureState::Canceled, 40, Some(40)),
        (40, ClosureState::Expired, 0, None),
    ];

    for (idx, (init_fill, snap_closure, snap_cum, expected_aon)) in cases.into_iter().enumerate() {
        let mut reg = new_reg();
        let mut out = [None; MAX_OUTPUTS_PER_CALL];
        let cl = format!("C161-2-{idx}");
        let vn = format!("V161-2-{idx}");
        let key = submit_and_ack(
            &mut reg,
            &cl,
            &vn,
            nz_qty(100, 0),
            ExecInstFlags::from_bits(ExecInstFlags::ALL_OR_NONE),
        );

        let f = reg
            .apply(
                ClientInput::OnExecution {
                    target: OrderRef::Key(key),
                    cl_ord_id: Some(cid(&cl)),
                    venue_order_id: Some(vid(&vn)),
                    obs_boundary: None,
                    exec_id: eid("E1"),
                    last_qty: nz_qty(init_fill, 0),
                    last_px: px(10_000, 2),
                    reported_cum: Some(qty(init_fill, 0)),
                    reported_leaves: None,
                    reported_avg_px: None,
                    reported_status: None,
                    alias_segment: None,
                    freshness_proven: false,
                    ts: Timestamp(3),
                },
                &mut out,
            )
            .expect("fill");
        assert_eq!(f.outcome, Outcome::Applied);

        let snap = reg
            .apply(
                ClientInput::OnOrderSnapshot {
                    target: OrderRef::Key(key),
                    cl_ord_id: Some(cid(&cl)),
                    venue_order_id: Some(vid(&vn)),
                    snapshot: OrderSnapshot {
                        side: Side::Buy,
                        ord_type: OrdType::Limit,
                        tif: TimeInForce::Gtc,
                        is_triggered: false,
                        exec_inst: ExecInstFlags::from_bits(ExecInstFlags::ALL_OR_NONE),
                        ack: AckState::Acknowledged,
                        closure: snap_closure,
                        reported_status: None,
                        order_qty: nz_qty(100, 0),
                        limit_px: Some(px(10_000, 2)),
                        stop_px: None,
                        display_qty: None,
                        min_qty: None,
                        price_spec: PriceSpec::None,
                        expire_at: None,
                        cum_qty: qty(snap_cum, 0),
                        leaves_qty: Some(qty(0, 0)),
                        avg_px: Some(px(10_000, 2)),
                        obs_boundary: Some(ob(1, 10)),
                    },
                    authoritative: true,
                    cutover_proven: true,
                    resolved_cancel_req_id: None,
                    resolved_replace_req_id: None,
                    ts: Timestamp(4),
                },
                &mut out,
            )
            .expect("auth snapshot");
        assert_eq!(snap.outcome, Outcome::Applied);
        let outs = collect_outputs(&out, snap.outputs_written);

        let aons: Vec<Qty> = outs
            .iter()
            .filter_map(|o| match o {
                ClientOutput::AllOrNonePartialClosure { cum_qty, .. } => Some(*cum_qty),
                _ => None,
            })
            .collect();

        match expected_aon {
            Some(exp) => assert_eq!(
                aons,
                vec![qty(exp, 0)],
                "case {idx}: expected AON({exp}), got {outs:?}"
            ),
            None => assert!(aons.is_empty(), "case {idx}: expected no AON, got {outs:?}"),
        }

        let view = reg.get_order(key).expect("view");
        assert_eq!(view.cum_accounted, qty(snap_cum, 0), "case {idx}");
        reg.check_invariants().expect("invariants");
    }
}

// ============================================================================
// Item 3: Late fill that leaves effective partial unchanged does not repeat AON
// ============================================================================

#[test]
fn issue_161_3_late_fill_unchanged_effective_cum_does_not_repeat_aon() {
    let mut reg = new_reg();
    let mut out = [None; MAX_OUTPUTS_PER_CALL];
    let key = submit_and_ack(
        &mut reg,
        "C161-3",
        "V161-3",
        nz_qty(100, 0),
        ExecInstFlags::from_bits(ExecInstFlags::ALL_OR_NONE),
    );

    // Fill 30 with reported_cum = 30.
    let f1 = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C161-3")),
                venue_order_id: Some(vid("V161-3")),
                obs_boundary: None,
                exec_id: eid("E1"),
                last_qty: nz_qty(30, 0),
                last_px: px(10_000, 2),
                reported_cum: Some(qty(30, 0)),
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(3),
            },
            &mut out,
        )
        .expect("fill 30");
    assert_eq!(f1.outcome, Outcome::Applied);

    // OnCanceled with reported_cum = 40 -> Gap(10) and AON(40).
    let cxl = reg
        .apply(
            ClientInput::OnCanceled {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C161-3")),
                venue_order_id: Some(vid("V161-3")),
                reported_cum: Some(qty(40, 0)),
                reported_leaves: Some(qty(0, 0)),
                reported_avg_px: None,
                obs_boundary: None,
                ts: Timestamp(4),
            },
            &mut out,
        )
        .expect("canceled");
    assert_eq!(cxl.outcome, Outcome::Applied);
    let cxl_outs = collect_outputs(&out, cxl.outputs_written);
    assert!(cxl_outs.iter().any(|o| matches!(
        o,
        ClientOutput::AllOrNonePartialClosure { cum_qty, .. } if *cum_qty == qty(40, 0)
    )));

    // Late fill of 5 without reported_cum -> effective cum stays 40, no repeat AON.
    let late1 = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C161-3")),
                venue_order_id: Some(vid("V161-3")),
                obs_boundary: None,
                exec_id: eid("E2-LATE"),
                last_qty: nz_qty(5, 0),
                last_px: px(10_000, 2),
                reported_cum: None,
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(5),
            },
            &mut out,
        )
        .expect("late fill 5");
    assert_eq!(late1.outcome, Outcome::Applied);
    let late1_outs = collect_outputs(&out, late1.outputs_written);
    assert!(
        late1_outs
            .iter()
            .any(|o| matches!(o, ClientOutput::LateFillAfterClose { .. }))
    );
    assert!(
        !late1_outs
            .iter()
            .any(|o| matches!(o, ClientOutput::AllOrNonePartialClosure { .. })),
        "AON must not repeat when effective cum stays 40: {late1_outs:?}"
    );

    // Late fill of 5 with reported_cum = 40 -> effective cum still 40, no repeat AON.
    let late2 = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C161-3")),
                venue_order_id: Some(vid("V161-3")),
                obs_boundary: None,
                exec_id: eid("E3-LATE"),
                last_qty: nz_qty(5, 0),
                last_px: px(10_000, 2),
                reported_cum: Some(qty(40, 0)),
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(6),
            },
            &mut out,
        )
        .expect("late fill 5 with rc=40");
    assert_eq!(late2.outcome, Outcome::Applied);
    let late2_outs = collect_outputs(&out, late2.outputs_written);
    assert!(
        late2_outs
            .iter()
            .any(|o| matches!(o, ClientOutput::LateFillAfterClose { .. }))
    );
    assert!(
        !late2_outs
            .iter()
            .any(|o| matches!(o, ClientOutput::AllOrNonePartialClosure { .. })),
        "AON must not repeat when effective cum stays 40: {late2_outs:?}"
    );

    // Late fill of 10 pushing effective cum 40 -> 50 MUST emit AON(50).
    let late3 = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C161-3")),
                venue_order_id: Some(vid("V161-3")),
                obs_boundary: None,
                exec_id: eid("E4-LATE"),
                last_qty: nz_qty(10, 0),
                last_px: px(10_000, 2),
                reported_cum: Some(qty(50, 0)),
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(7),
            },
            &mut out,
        )
        .expect("late fill 10");
    assert_eq!(late3.outcome, Outcome::Applied);
    let late3_outs = collect_outputs(&out, late3.outputs_written);
    assert!(late3_outs.iter().any(|o| matches!(
        o,
        ClientOutput::AllOrNonePartialClosure { cum_qty, .. } if *cum_qty == qty(50, 0)
    )));

    reg.check_invariants().expect("invariants");
}

// ============================================================================
// Item 4: OrderView.leaves_qty keeps a single scale per order
// ============================================================================

#[test]
fn issue_161_4_leaves_qty_keeps_single_scale_across_reported_leaves_and_close() {
    let mut reg = new_reg();
    let mut out = [None; MAX_OUTPUTS_PER_CALL];
    let key = submit_and_ack(
        &mut reg,
        "C161-4",
        "V161-4",
        nz_qty(10, 0),
        ExecInstFlags::NONE,
    );
    assert_eq!(reg.get_order(key).expect("v").leaves_qty, qty(10, 0));

    // Replace to 10.0 (scale 1) -> leaves_qty adopts scale 1 (100@1).
    let rep = reg
        .apply(
            ClientInput::OnReplaced {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C161-4-R")),
                req_cl_ord_id: None,
                unsolicited: true,
                venue_order_id: Some(vid("V161-4")),
                new_venue_order_id: None,
                new_qty: nz_qty(100, 1),
                new_limit_px: FieldUpdate::Keep,
                new_stop_px: FieldUpdate::Keep,
                new_display_qty: FieldUpdate::Keep,
                new_min_qty: FieldUpdate::Keep,
                new_price_spec: FieldUpdate::Keep,
                new_expire_at: FieldUpdate::Keep,
                resets_cum_baseline: false,
                obs_boundary: None,
                ts: Timestamp(3),
            },
            &mut out,
        )
        .expect("replace");
    assert_eq!(rep.outcome, Outcome::Applied);
    assert_eq!(reg.get_order(key).expect("v").leaves_qty, qty(100, 1));

    // Fill 2 (no reported_leaves) -> 80@1.
    let _ = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C161-4-R")),
                venue_order_id: Some(vid("V161-4")),
                obs_boundary: None,
                exec_id: eid("E1"),
                last_qty: nz_qty(2, 0),
                last_px: px(10_000, 2),
                reported_cum: None,
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(4),
            },
            &mut out,
        )
        .expect("fill 2");
    assert_eq!(reg.get_order(key).expect("v").leaves_qty, qty(80, 1));

    // Fill 1 with reported_leaves = 7@0 -> must stay at scale 1 (70@1), not flip to 7@0!
    let _ = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C161-4-R")),
                venue_order_id: Some(vid("V161-4")),
                obs_boundary: None,
                exec_id: eid("E2"),
                last_qty: nz_qty(1, 0),
                last_px: px(10_000, 2),
                reported_cum: None,
                reported_leaves: Some(qty(7, 0)),
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(5),
            },
            &mut out,
        )
        .expect("fill 1 with rl=7");
    assert_eq!(reg.get_order(key).expect("v").leaves_qty, qty(70, 1));

    // Fill 1 with no totals -> stays at scale 1 (60@1).
    let _ = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C161-4-R")),
                venue_order_id: Some(vid("V161-4")),
                obs_boundary: None,
                exec_id: eid("E3"),
                last_qty: nz_qty(1, 0),
                last_px: px(10_000, 2),
                reported_cum: None,
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(6),
            },
            &mut out,
        )
        .expect("fill 1 no totals");
    assert_eq!(reg.get_order(key).expect("v").leaves_qty, qty(60, 1));

    // Cancel -> closed leaves stays at scale 1 (0@1).
    let _ = reg
        .apply(
            ClientInput::OnCanceled {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C161-4-R")),
                venue_order_id: Some(vid("V161-4")),
                reported_cum: None,
                reported_leaves: None,
                reported_avg_px: None,
                obs_boundary: None,
                ts: Timestamp(7),
            },
            &mut out,
        )
        .expect("cancel");
    assert_eq!(reg.get_order(key).expect("v").leaves_qty, qty(0, 1));

    reg.check_invariants().expect("invariants");
}

// ============================================================================
// Item 3b: Late fill causing ledger eviction latches history_incomplete before AON check
// ============================================================================

#[test]
fn issue_161_3_late_fill_ledger_eviction_updates_effective_cum_and_emits_aon() {
    let mut cfg = RegistryConfig::for_orders(16, [24u8; 16]);
    cfg.max_execs_per_order = 1;
    let mut reg = ClientRegistry::try_new(cfg).expect("reg");
    let mut out = [None; MAX_OUTPUTS_PER_CALL];
    let key = submit_and_ack(
        &mut reg,
        "C161-3B",
        "V161-3B",
        nz_qty(100, 0),
        ExecInstFlags::from_bits(ExecInstFlags::ALL_OR_NONE),
    );

    // Fill 30 (fills the 1 per-order exec slot).
    let f1 = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C161-3B")),
                venue_order_id: Some(vid("V161-3B")),
                obs_boundary: None,
                exec_id: eid("E1"),
                last_qty: nz_qty(30, 0),
                last_px: px(10_000, 2),
                reported_cum: Some(qty(30, 0)),
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(3),
            },
            &mut out,
        )
        .expect("fill 30");
    assert_eq!(f1.outcome, Outcome::Applied);

    // Cancel with reported_cum = 40 -> Gap(10) and AON(40).
    let cxl = reg
        .apply(
            ClientInput::OnCanceled {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C161-3B")),
                venue_order_id: Some(vid("V161-3B")),
                reported_cum: Some(qty(40, 0)),
                reported_leaves: Some(qty(0, 0)),
                reported_avg_px: None,
                obs_boundary: None,
                ts: Timestamp(4),
            },
            &mut out,
        )
        .expect("canceled");
    assert_eq!(cxl.outcome, Outcome::Applied);
    assert!(
        collect_outputs(&out, cxl.outputs_written)
            .iter()
            .any(|o| matches!(
                o,
                ClientOutput::AllOrNonePartialClosure { cum_qty, .. } if *cum_qty == qty(40, 0)
            ))
    );

    // Late fill of 5 without totals triggers per-order eviction -> history_incomplete = true,
    // so committed effective cum changes from 40 to 35 and AON(35) MUST be emitted.
    let late = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C161-3B")),
                venue_order_id: Some(vid("V161-3B")),
                obs_boundary: None,
                exec_id: eid("E2-LATE"),
                last_qty: nz_qty(5, 0),
                last_px: px(10_000, 2),
                reported_cum: None,
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(5),
            },
            &mut out,
        )
        .expect("late fill 5");
    assert_eq!(late.outcome, Outcome::Applied);
    let late_outs = collect_outputs(&out, late.outputs_written);
    assert!(
        late_outs.iter().any(|o| matches!(
            o,
            ClientOutput::AllOrNonePartialClosure { cum_qty, .. } if *cum_qty == qty(35, 0)
        )),
        "expected AON(35) after eviction-induced history_incomplete: {late_outs:?}"
    );
    let view = reg.get_order(key).expect("view");
    assert!(view.history_incomplete);
    assert_eq!(view.cum_accounted, qty(35, 0));
    reg.check_invariants().expect("invariants");
}

// ============================================================================
// Item 5: Dedicated cum_baseline_reset_boundary survives later restatements /
//         non-reset replaces, and bounded pre-reset fills still clear cleanly.
// ============================================================================

#[test]
fn issue_161_5_delayed_post_reset_fill_after_restatement_preserves_baseline_and_gap() {
    for (label, use_restatement) in [("restatement", true), ("non_reset_replace", false)] {
        let mut reg = new_reg();
        let mut out = [None; MAX_OUTPUTS_PER_CALL];
        let cl = format!("C161-5-{label}");
        let vn = format!("V161-5-{label}");
        let key = submit_and_ack(&mut reg, &cl, &vn, nz_qty(100, 0), ExecInstFlags::NONE);

        // Fill 30 with reported_cum 50 at seq 5 -> Gap(20).
        let f1 = reg
            .apply(
                ClientInput::OnExecution {
                    target: OrderRef::Key(key),
                    cl_ord_id: Some(cid(&cl)),
                    venue_order_id: Some(vid(&vn)),
                    obs_boundary: Some(ob(1, 5)),
                    exec_id: eid("E1"),
                    last_qty: nz_qty(30, 0),
                    last_px: px(10_000, 2),
                    reported_cum: Some(qty(50, 0)),
                    reported_leaves: None,
                    reported_avg_px: None,
                    reported_status: None,
                    alias_segment: None,
                    freshness_proven: true,
                    ts: Timestamp(3),
                },
                &mut out,
            )
            .expect("fill 30");
        assert_eq!(f1.outcome, Outcome::Applied);
        assert!(
            collect_outputs(&out, f1.outputs_written)
                .iter()
                .any(|o| matches!(
                    o,
                    ClientOutput::Gap { missing_qty, .. } if *missing_qty == qty(20, 0)
                ))
        );

        // OnReplaced { resets_cum_baseline: true } at seq 10 -> baseline = 50, reset boundary = 10.
        let rep = reg
            .apply(
                ClientInput::OnReplaced {
                    target: OrderRef::Key(key),
                    cl_ord_id: Some(cid(&format!("{cl}-R1"))),
                    req_cl_ord_id: None,
                    unsolicited: true,
                    venue_order_id: Some(vid(&vn)),
                    new_venue_order_id: None,
                    new_qty: nz_qty(100, 0),
                    new_limit_px: FieldUpdate::Keep,
                    new_stop_px: FieldUpdate::Keep,
                    new_display_qty: FieldUpdate::Keep,
                    new_min_qty: FieldUpdate::Keep,
                    new_price_spec: FieldUpdate::Keep,
                    new_expire_at: FieldUpdate::Keep,
                    resets_cum_baseline: true,
                    obs_boundary: Some(ob(1, 10)),
                    ts: Timestamp(4),
                },
                &mut out,
            )
            .expect("reset replace");
        assert_eq!(rep.outcome, Outcome::Applied);

        // Ordinary restatement or non-reset replace at seq 30 advances last_terms_boundary to 30,
        // but must NOT advance cum_baseline_reset_boundary past 10.
        if use_restatement {
            let rst = reg
                .apply(
                    ClientInput::OnRestated {
                        target: OrderRef::Key(key),
                        cl_ord_id: Some(cid(&format!("{cl}-R1"))),
                        venue_order_id: Some(vid(&vn)),
                        obs_boundary: Some(ob(1, 30)),
                        restatement_reason: ExecRestatementReason::BrokerOption,
                        triggered: false,
                        new_qty: None,
                        new_limit_px: None,
                        new_stop_px: None,
                        new_display_qty: FieldUpdate::Keep,
                        new_min_qty: FieldUpdate::Keep,
                        new_price_spec: FieldUpdate::Keep,
                        reported_status: None,
                        ts: Timestamp(5),
                    },
                    &mut out,
                )
                .expect("restatement");
            assert_eq!(rst.outcome, Outcome::Applied);
        } else {
            let rep2 = reg
                .apply(
                    ClientInput::OnReplaced {
                        target: OrderRef::Key(key),
                        cl_ord_id: Some(cid(&format!("{cl}-R2"))),
                        req_cl_ord_id: None,
                        unsolicited: true,
                        venue_order_id: Some(vid(&vn)),
                        new_venue_order_id: None,
                        new_qty: nz_qty(100, 0),
                        new_limit_px: FieldUpdate::Keep,
                        new_stop_px: FieldUpdate::Keep,
                        new_display_qty: FieldUpdate::Keep,
                        new_min_qty: FieldUpdate::Keep,
                        new_price_spec: FieldUpdate::Keep,
                        new_expire_at: FieldUpdate::Keep,
                        resets_cum_baseline: false,
                        obs_boundary: Some(ob(1, 30)),
                        ts: Timestamp(5),
                    },
                    &mut out,
                )
                .expect("non-reset replace");
            assert_eq!(rep2.outcome, Outcome::Applied);
        }

        // Delayed post-reset fill of 5 at seq 20 (20 > reset seq 10, though 20 < terms seq 30).
        let f2 = reg
            .apply(
                ClientInput::OnExecution {
                    target: OrderRef::Key(key),
                    cl_ord_id: None,
                    venue_order_id: Some(vid(&vn)),
                    obs_boundary: Some(ob(1, 20)),
                    exec_id: eid("E2"),
                    last_qty: nz_qty(5, 0),
                    last_px: px(10_000, 2),
                    reported_cum: None,
                    reported_leaves: None,
                    reported_avg_px: None,
                    reported_status: None,
                    alias_segment: None,
                    freshness_proven: false,
                    ts: Timestamp(6),
                },
                &mut out,
            )
            .expect("delayed fill 5 at seq 20");
        assert_eq!(f2.outcome, Outcome::Applied);

        // Bust of E2 at seq 40 -> must NOT lower cum_baseline from 50 to 45.
        let bust = reg
            .apply(
                ClientInput::OnTradeCancel {
                    target: OrderRef::Key(key),
                    cl_ord_id: None,
                    venue_order_id: Some(vid(&vn)),
                    obs_boundary: Some(ob(1, 40)),
                    exec_id: eid("E2-BUST"),
                    exec_ref_id: eid("E2"),
                    rev_num: Some(1),
                    reported_cum: None,
                    reported_leaves: None,
                    reported_status: None,
                    predecessor_proven: false,
                    freshness_proven: false,
                    ts: Timestamp(7),
                },
                &mut out,
            )
            .expect("bust E2");
        assert_eq!(bust.outcome, Outcome::Applied);

        // Fill of 10 with segment-relative reported_cum = 10 at seq 50 -> reported 60 vs accounted 40, Gap(20).
        let f3 = reg
            .apply(
                ClientInput::OnExecution {
                    target: OrderRef::Key(key),
                    cl_ord_id: None,
                    venue_order_id: Some(vid(&vn)),
                    obs_boundary: Some(ob(1, 50)),
                    exec_id: eid("E3"),
                    last_qty: nz_qty(10, 0),
                    last_px: px(10_000, 2),
                    reported_cum: Some(qty(10, 0)),
                    reported_leaves: None,
                    reported_avg_px: None,
                    reported_status: None,
                    alias_segment: None,
                    freshness_proven: true,
                    ts: Timestamp(8),
                },
                &mut out,
            )
            .expect("fill 10");
        assert_eq!(f3.outcome, Outcome::Applied);
        let outs = collect_outputs(&out, f3.outputs_written);

        assert!(
            outs.iter().any(|o| matches!(
                o,
                ClientOutput::Gap { missing_qty, .. } if *missing_qty == qty(20, 0)
            )),
            "{label}: expected Gap(20), got {outs:?}"
        );
        let view = reg.get_order(key).expect("view");
        assert_eq!(view.cum_reported, qty(60, 0), "{label}");
        assert_eq!(view.cum_accounted, qty(40, 0), "{label}");
        reg.check_invariants().expect("invariants");
    }
}

#[test]
fn issue_161_5_bounded_late_pre_reset_fill_still_lowers_baseline_without_gap() {
    let mut reg = new_reg();
    let mut out = [None; MAX_OUTPUTS_PER_CALL];
    let key = submit_and_ack(
        &mut reg,
        "C161-5-PRE",
        "V161-5-PRE",
        nz_qty(100, 0),
        ExecInstFlags::NONE,
    );

    // Fill 30 with reported_cum 50 at seq 5 -> Gap(20).
    let _ = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C161-5-PRE")),
                venue_order_id: Some(vid("V161-5-PRE")),
                obs_boundary: Some(ob(1, 5)),
                exec_id: eid("E1"),
                last_qty: nz_qty(30, 0),
                last_px: px(10_000, 2),
                reported_cum: Some(qty(50, 0)),
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: true,
                ts: Timestamp(3),
            },
            &mut out,
        )
        .expect("fill 30");

    // Reset baseline at seq 10 -> baseline = 50.
    let _ = reg
        .apply(
            ClientInput::OnReplaced {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C161-5-PRE-R")),
                req_cl_ord_id: None,
                unsolicited: true,
                venue_order_id: Some(vid("V161-5-PRE")),
                new_venue_order_id: None,
                new_qty: nz_qty(100, 0),
                new_limit_px: FieldUpdate::Keep,
                new_stop_px: FieldUpdate::Keep,
                new_display_qty: FieldUpdate::Keep,
                new_min_qty: FieldUpdate::Keep,
                new_price_spec: FieldUpdate::Keep,
                new_expire_at: FieldUpdate::Keep,
                resets_cum_baseline: true,
                obs_boundary: Some(ob(1, 10)),
                ts: Timestamp(4),
            },
            &mut out,
        )
        .expect("reset replace");

    // Genuine late pre-reset fill of 20 at seq 8 (< 10) -> attributed to baseline.
    let _ = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C161-5-PRE")),
                venue_order_id: Some(vid("V161-5-PRE")),
                obs_boundary: Some(ob(1, 8)),
                exec_id: eid("E-PRE-LATE"),
                last_qty: nz_qty(20, 0),
                last_px: px(10_000, 2),
                reported_cum: None,
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(5),
            },
            &mut out,
        )
        .expect("late pre-reset fill");

    // Bust at seq 15 -> lowers baseline 50 -> 30.
    let _ = reg
        .apply(
            ClientInput::OnTradeCancel {
                target: OrderRef::Key(key),
                cl_ord_id: None,
                venue_order_id: Some(vid("V161-5-PRE")),
                obs_boundary: Some(ob(1, 15)),
                exec_id: eid("E-PRE-LATE-BUST"),
                exec_ref_id: eid("E-PRE-LATE"),
                rev_num: Some(1),
                reported_cum: None,
                reported_leaves: None,
                reported_status: None,
                predecessor_proven: false,
                freshness_proven: false,
                ts: Timestamp(6),
            },
            &mut out,
        )
        .expect("bust late pre-reset fill");

    // Post-reset fill of 5 with reported_cum 5 at seq 20 -> total 35 == accounted 35, no Gap.
    let f3 = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C161-5-PRE-R")),
                venue_order_id: Some(vid("V161-5-PRE")),
                obs_boundary: Some(ob(1, 20)),
                exec_id: eid("E-POST"),
                last_qty: nz_qty(5, 0),
                last_px: px(10_000, 2),
                reported_cum: Some(qty(5, 0)),
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: true,
                ts: Timestamp(7),
            },
            &mut out,
        )
        .expect("post-reset fill");
    let outs = collect_outputs(&out, f3.outputs_written);
    assert!(
        !outs.iter().any(|o| matches!(o, ClientOutput::Gap { .. })),
        "unexpected Gap after busting bounded late pre-reset fill: {outs:?}"
    );
    let view = reg.get_order(key).expect("view");
    assert_eq!(view.cum_accounted, qty(35, 0));
    assert_eq!(view.cum_reported, qty(35, 0));
    assert!(!view.needs_reconciliation);
    reg.check_invariants().expect("invariants");
}

#[test]
fn issue_161_5_boundaryless_ambiguous_baseline_bust_emits_reconciliation_required() {
    let mut reg = new_reg();
    let mut out = [None; MAX_OUTPUTS_PER_CALL];
    let key = submit_and_ack(
        &mut reg,
        "C161-5-AMB",
        "V161-5-AMB",
        nz_qty(100, 0),
        ExecInstFlags::NONE,
    );

    // Fill 30 with reported_cum 50 -> Gap(20).
    let f1 = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C161-5-AMB")),
                venue_order_id: Some(vid("V161-5-AMB")),
                obs_boundary: None,
                exec_id: eid("E1"),
                last_qty: nz_qty(30, 0),
                last_px: px(10_000, 2),
                reported_cum: Some(qty(50, 0)),
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(3),
            },
            &mut out,
        )
        .expect("fill 30");
    assert_eq!(f1.outcome, Outcome::Applied);
    assert!(
        collect_outputs(&out, f1.outputs_written)
            .iter()
            .any(|o| matches!(
                o,
                ClientOutput::Gap { missing_qty, .. } if *missing_qty == qty(20, 0)
            ))
    );

    // Reset baseline without boundaries -> baseline = 50.
    let rep = reg
        .apply(
            ClientInput::OnReplaced {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C161-5-AMB-R")),
                req_cl_ord_id: None,
                unsolicited: true,
                venue_order_id: Some(vid("V161-5-AMB")),
                new_venue_order_id: None,
                new_qty: nz_qty(100, 0),
                new_limit_px: FieldUpdate::Keep,
                new_stop_px: FieldUpdate::Keep,
                new_display_qty: FieldUpdate::Keep,
                new_min_qty: FieldUpdate::Keep,
                new_price_spec: FieldUpdate::Keep,
                new_expire_at: FieldUpdate::Keep,
                resets_cum_baseline: true,
                obs_boundary: None,
                ts: Timestamp(4),
            },
            &mut out,
        )
        .expect("reset replace");
    assert_eq!(rep.outcome, Outcome::Applied);

    // Boundaryless fill of 5 without reported_cum -> ambiguously attributed to baseline.
    let f2 = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C161-5-AMB-R")),
                venue_order_id: Some(vid("V161-5-AMB")),
                obs_boundary: None,
                exec_id: eid("E2"),
                last_qty: nz_qty(5, 0),
                last_px: px(10_000, 2),
                reported_cum: None,
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(5),
            },
            &mut out,
        )
        .expect("fill 5");
    assert_eq!(f2.outcome, Outcome::Applied);

    // Bust of E2 shrinks cum_baseline from 50 to 45 -> must surface ReconciliationRequired!
    let bust = reg
        .apply(
            ClientInput::OnTradeCancel {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C161-5-AMB-R")),
                venue_order_id: Some(vid("V161-5-AMB")),
                obs_boundary: None,
                exec_id: eid("E2-BUST"),
                exec_ref_id: eid("E2"),
                rev_num: Some(1),
                reported_cum: None,
                reported_leaves: None,
                reported_status: None,
                predecessor_proven: false,
                freshness_proven: false,
                ts: Timestamp(6),
            },
            &mut out,
        )
        .expect("bust E2");
    assert_eq!(bust.outcome, Outcome::Applied);
    let bust_outs = collect_outputs(&out, bust.outputs_written);
    assert!(
        bust_outs.iter().any(|o| matches!(
            o,
            ClientOutput::ReconciliationRequired {
                reason: ReconcileReason::ConflictingCorrection,
                ..
            }
        )),
        "expected ReconciliationRequired when busting ambiguously attributed baseline fill: {bust_outs:?}"
    );
    assert!(reg.get_order(key).expect("view").needs_reconciliation);

    // Subsequent fill of 10 with segment-relative reported_cum = 10 -> Gap(15) while
    // needs_reconciliation remains latched true.
    let f3 = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C161-5-AMB-R")),
                venue_order_id: Some(vid("V161-5-AMB")),
                obs_boundary: None,
                exec_id: eid("E3"),
                last_qty: nz_qty(10, 0),
                last_px: px(10_000, 2),
                reported_cum: Some(qty(10, 0)),
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(7),
            },
            &mut out,
        )
        .expect("fill 10");
    assert_eq!(f3.outcome, Outcome::Applied);
    let f3_outs = collect_outputs(&out, f3.outputs_written);
    assert!(
        f3_outs.iter().any(|o| matches!(
            o,
            ClientOutput::Gap { missing_qty, .. } if *missing_qty == qty(15, 0)
        )),
        "expected Gap(15), got {f3_outs:?}"
    );
    let view = reg.get_order(key).expect("view");
    assert!(view.needs_reconciliation);
    assert_eq!(view.cum_reported, qty(55, 0));
    assert_eq!(view.cum_accounted, qty(40, 0));
    reg.check_invariants().expect("invariants");
}
