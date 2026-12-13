#![allow(missing_docs)]

use ordstate_core::client::inputs::{ClientInput, OrderSnapshot};
use ordstate_core::client::outputs::ClientOutput;
use ordstate_core::client::registry::ClientRegistry;
use ordstate_core::error::{OrdstateError, StorageError, TransitionError};
use ordstate_core::types::config::RegistryConfig;
use ordstate_core::types::enums::{
    AckState, ClosureState, OrdStatus, OrdType, ReconcileReason, Side, TimeInForce,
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
    Qty::try_new(m, s).expect("qty")
}

fn nz_qty(m: i64, s: u8) -> NonZeroQty {
    NonZeroQty::try_new(m, s).expect("nz_qty")
}

fn px(m: i64, s: u8) -> Price {
    Price::try_new(m, s).expect("px")
}

fn new_reg() -> ClientRegistry {
    ClientRegistry::try_new(RegistryConfig::for_orders(64, [153u8; 16])).expect("reg")
}

fn submit_and_ack(
    reg: &mut ClientRegistry,
    cl_id: &str,
    venue_id: &str,
    order_qty: NonZeroQty,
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
                last_px: px(10_000, 2),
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
        .expect("fill");
    assert_eq!(r.outcome, Outcome::Applied);
    out[..r.outputs_written].iter().filter_map(|o| *o).collect()
}

fn base_snapshot(
    order_qty: NonZeroQty,
    cum_qty: Qty,
    leaves_qty: Option<Qty>,
    closure: ClosureState,
    exec_inst: ExecInstFlags,
) -> OrderSnapshot {
    OrderSnapshot {
        side: Side::Buy,
        ord_type: OrdType::Limit,
        tif: TimeInForce::Gtc,
        is_triggered: false,
        exec_inst,
        ack: AckState::Acknowledged,
        closure,
        reported_status: None,
        order_qty,
        limit_px: Some(px(10_000, 2)),
        stop_px: None,
        display_qty: None,
        min_qty: None,
        price_spec: PriceSpec::None,
        expire_at: None,
        cum_qty,
        leaves_qty,
        avg_px: None,
        obs_boundary: None,
    }
}

// ============================================================================
// Issue #153: Conflicting correction with reported_leaves == 0 must NOT make
// an open client order Filled / purgeable.
// ============================================================================

#[test]
fn issue_153_trade_correct_conflicting_zero_leaves_blocks_purge_until_terminal() {
    let mut reg = new_reg();
    let mut out = [None; MAX_OUTPUTS_PER_CALL];
    let key = submit_and_ack(
        &mut reg,
        "C153-TC",
        "V153-TC",
        nz_qty(100, 0),
        ExecInstFlags::NONE,
    );

    apply_fill(
        &mut reg,
        key,
        "C153-TC",
        "V153-TC",
        "E1",
        nz_qty(40, 0),
        Some(qty(40, 0)),
        3,
    );

    // TradeCorrect lowers fill 40 -> 30, omits reported_status, and reports leaves = 0.
    let res = reg
        .apply(
            ClientInput::OnTradeCorrect {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C153-TC")),
                venue_order_id: Some(vid("V153-TC")),
                obs_boundary: None,
                exec_id: eid("E1-CORR"),
                exec_ref_id: eid("E1"),
                rev_num: Some(1),
                new_qty: nz_qty(30, 0),
                new_px: px(10_000, 2),
                reported_cum: Some(qty(30, 0)),
                reported_leaves: Some(qty(0, 0)),
                reported_status: None,
                predecessor_proven: false,
                freshness_proven: false,
                ts: Timestamp(4),
            },
            &mut out,
        )
        .expect("trade correct");
    assert_eq!(res.outcome, Outcome::Applied);
    let outs: Vec<_> = out[..res.outputs_written]
        .iter()
        .filter_map(|o| *o)
        .collect();
    assert!(outs.iter().any(|o| matches!(
        o,
        ClientOutput::ReconciliationRequired {
            reason: ReconcileReason::ConflictingCorrection,
            ..
        }
    )));

    let view = reg.get_order(key).expect("view");
    assert!(view.needs_reconciliation);
    assert_eq!(view.cum_accounted, qty(30, 0));
    assert_eq!(view.ord_status, OrdStatus::PartiallyFilled);
    assert_eq!(view.leaves_qty, qty(70, 0));

    // ClientPurge MUST be rejected while open.
    let purge_err = reg
        .apply(
            ClientInput::ClientPurge {
                key,
                confirm_discard_history: true,
                ts: Timestamp(5),
            },
            &mut out,
        )
        .expect_err("open order must not be purgeable");
    assert_eq!(
        purge_err,
        OrdstateError::Transition(TransitionError::OrderNotTerminal)
    );

    // Aliases and order history remain intact.
    assert_eq!(reg.resolve_cl_ord_id(&cid("C153-TC")), Some(key));
    assert_eq!(reg.resolve_venue_order_id(&vid("V153-TC")), Some(key));

    // A later authoritative terminal fact allows ordinary ClientPurge.
    let cancel_res = reg
        .apply(
            ClientInput::OnCanceled {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C153-TC")),
                venue_order_id: Some(vid("V153-TC")),
                obs_boundary: None,
                reported_cum: Some(qty(30, 0)),
                reported_leaves: Some(qty(0, 0)),
                reported_avg_px: None,
                ts: Timestamp(6),
            },
            &mut out,
        )
        .expect("on canceled");
    assert_eq!(cancel_res.outcome, Outcome::Applied);

    let purge_ok = reg
        .apply(
            ClientInput::ClientPurge {
                key,
                confirm_discard_history: true,
                ts: Timestamp(7),
            },
            &mut out,
        )
        .expect("purge after terminal fact");
    assert_eq!(purge_ok.outcome, Outcome::Applied);
    reg.check_invariants().expect("invariants");
}

#[test]
fn issue_153_trade_cancel_conflicting_zero_leaves_blocks_purge_until_terminal() {
    let mut reg = new_reg();
    let mut out = [None; MAX_OUTPUTS_PER_CALL];
    let key = submit_and_ack(
        &mut reg,
        "C153-BX",
        "V153-BX",
        nz_qty(100, 0),
        ExecInstFlags::NONE,
    );

    apply_fill(
        &mut reg,
        key,
        "C153-BX",
        "V153-BX",
        "E1",
        nz_qty(40, 0),
        Some(qty(40, 0)),
        3,
    );
    apply_fill(
        &mut reg,
        key,
        "C153-BX",
        "V153-BX",
        "E2",
        nz_qty(20, 0),
        Some(qty(60, 0)),
        4,
    );

    // TradeCancel busts E2 (cum 60 -> 40), omits reported_status, and reports leaves = 0.
    let res = reg
        .apply(
            ClientInput::OnTradeCancel {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C153-BX")),
                venue_order_id: Some(vid("V153-BX")),
                obs_boundary: None,
                exec_id: eid("E2-BUST"),
                exec_ref_id: eid("E2"),
                rev_num: Some(1),
                reported_cum: Some(qty(40, 0)),
                reported_leaves: Some(qty(0, 0)),
                reported_status: None,
                predecessor_proven: false,
                freshness_proven: false,
                ts: Timestamp(5),
            },
            &mut out,
        )
        .expect("trade cancel");
    assert_eq!(res.outcome, Outcome::Applied);
    let outs: Vec<_> = out[..res.outputs_written]
        .iter()
        .filter_map(|o| *o)
        .collect();
    assert!(outs.iter().any(|o| matches!(
        o,
        ClientOutput::ReconciliationRequired {
            reason: ReconcileReason::ConflictingCorrection,
            ..
        }
    )));

    let view = reg.get_order(key).expect("view");
    assert!(view.needs_reconciliation);
    assert_eq!(view.cum_accounted, qty(40, 0));
    assert_eq!(view.ord_status, OrdStatus::PartiallyFilled);
    assert_eq!(view.leaves_qty, qty(60, 0));

    // ClientPurge MUST be rejected while open.
    let purge_err = reg
        .apply(
            ClientInput::ClientPurge {
                key,
                confirm_discard_history: true,
                ts: Timestamp(6),
            },
            &mut out,
        )
        .expect_err("open order must not be purgeable");
    assert_eq!(
        purge_err,
        OrdstateError::Transition(TransitionError::OrderNotTerminal)
    );

    // Aliases remain intact.
    assert_eq!(reg.resolve_cl_ord_id(&cid("C153-BX")), Some(key));
    assert_eq!(reg.resolve_venue_order_id(&vid("V153-BX")), Some(key));

    // Authoritative terminal snapshot allows ordinary ClientPurge.
    let snap = base_snapshot(
        nz_qty(100, 0),
        qty(40, 0),
        Some(qty(0, 0)),
        ClosureState::Canceled,
        ExecInstFlags::NONE,
    );
    let snap_res = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C153-BX")),
                venue_order_id: Some(vid("V153-BX")),
                snapshot: snap,
                authoritative: true,
                cutover_proven: true,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(7),
            },
            &mut out,
        )
        .expect("authoritative snapshot");
    assert_eq!(snap_res.outcome, Outcome::Applied);

    let purge_ok = reg
        .apply(
            ClientInput::ClientPurge {
                key,
                confirm_discard_history: true,
                ts: Timestamp(8),
            },
            &mut out,
        )
        .expect("purge after authoritative terminal snapshot");
    assert_eq!(purge_ok.outcome, Outcome::Applied);
    reg.check_invariants().expect("invariants");
}

// ============================================================================
// Issue #155.1: AllOrNonePartialClosure on AdoptOrder and when AON is learned
// later via authoritative snapshot.
// ============================================================================

#[test]
fn issue_155_1_aon_partial_closure_on_adopt_and_when_learned_later() {
    let mut reg = new_reg();
    let mut out = [None; MAX_OUTPUTS_PER_CALL];

    // Part A: AdoptOrder on an already-closed partial AON order emits AllOrNonePartialClosure once.
    let closed_partial_aon = base_snapshot(
        nz_qty(100, 0),
        qty(40, 0),
        Some(qty(0, 0)),
        ClosureState::Canceled,
        ExecInstFlags::from_bits(ExecInstFlags::ALL_OR_NONE),
    );

    // First verify atomic BufferTooSmall when buffer can only fit 1 output (needs 2).
    let mut tiny_buf = [None; 1];
    let buf_err = reg
        .apply(
            ClientInput::AdoptOrder {
                cl_ord_id: Some(cid("ADOPT-AON-1")),
                venue_order_id: Some(vid("VADOPT-AON-1")),
                instrument_id: inst(),
                snapshot: closed_partial_aon,
                user_data: UserData::default(),
                ts: Timestamp(1),
            },
            &mut tiny_buf,
        )
        .expect_err("tiny buffer must fail atomically");
    assert_eq!(
        buf_err,
        OrdstateError::Storage(StorageError::BufferTooSmall {
            outputs_required: 2,
            arena_required: 0,
        })
    );
    assert_eq!(reg.resolve_cl_ord_id(&cid("ADOPT-AON-1")), None);

    // Retry with full buffer succeeds and emits OrderAdopted + AllOrNonePartialClosure.
    let r = reg
        .apply(
            ClientInput::AdoptOrder {
                cl_ord_id: Some(cid("ADOPT-AON-1")),
                venue_order_id: Some(vid("VADOPT-AON-1")),
                instrument_id: inst(),
                snapshot: closed_partial_aon,
                user_data: UserData::default(),
                ts: Timestamp(2),
            },
            &mut out,
        )
        .expect("adopt closed partial AON");
    assert_eq!(r.outcome, Outcome::Applied);
    let key1 = r.key.expect("key1");
    let outs: Vec<_> = out[..r.outputs_written].iter().filter_map(|o| *o).collect();
    assert_eq!(
        outs.iter()
            .filter(|o| matches!(o, ClientOutput::AllOrNonePartialClosure { .. }))
            .count(),
        1
    );
    assert!(outs.contains(&ClientOutput::AllOrNonePartialClosure {
        order_key: key1,
        cum_qty: qty(40, 0),
        order_qty: qty(100, 0),
    }));

    // Part B: Adopted closed partial WITHOUT ALL_OR_NONE, then authoritative snapshot learns AON.
    let closed_partial_no_aon = base_snapshot(
        nz_qty(100, 0),
        qty(40, 0),
        Some(qty(0, 0)),
        ClosureState::Canceled,
        ExecInstFlags::NONE,
    );
    let r2 = reg
        .apply(
            ClientInput::AdoptOrder {
                cl_ord_id: Some(cid("ADOPT-AON-2")),
                venue_order_id: Some(vid("VADOPT-AON-2")),
                instrument_id: inst(),
                snapshot: closed_partial_no_aon,
                user_data: UserData::default(),
                ts: Timestamp(3),
            },
            &mut out,
        )
        .expect("adopt without AON");
    let key2 = r2.key.expect("key2");
    assert_eq!(
        out[..r2.outputs_written]
            .iter()
            .filter(|o| matches!(o, Some(ClientOutput::AllOrNonePartialClosure { .. })))
            .count(),
        0
    );

    // First authoritative snapshot carrying ALL_OR_NONE emits AllOrNonePartialClosure once.
    let snap_with_aon = base_snapshot(
        nz_qty(100, 0),
        qty(40, 0),
        Some(qty(0, 0)),
        ClosureState::Canceled,
        ExecInstFlags::from_bits(ExecInstFlags::ALL_OR_NONE),
    );
    let s1 = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(key2),
                cl_ord_id: Some(cid("ADOPT-AON-2")),
                venue_order_id: Some(vid("VADOPT-AON-2")),
                snapshot: snap_with_aon,
                authoritative: true,
                cutover_proven: true,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(4),
            },
            &mut out,
        )
        .expect("first authoritative snapshot learning AON");
    assert_eq!(s1.outcome, Outcome::Applied);
    assert!(s1.outputs_written <= MAX_OUTPUTS_PER_CALL);
    assert_eq!(
        out[..s1.outputs_written]
            .iter()
            .filter(|o| matches!(o, Some(ClientOutput::AllOrNonePartialClosure { .. })))
            .count(),
        1
    );

    // Second identical authoritative snapshot must NOT repeat AllOrNonePartialClosure.
    let s2 = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(key2),
                cl_ord_id: Some(cid("ADOPT-AON-2")),
                venue_order_id: Some(vid("VADOPT-AON-2")),
                snapshot: snap_with_aon,
                authoritative: true,
                cutover_proven: true,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(5),
            },
            &mut out,
        )
        .expect("second identical authoritative snapshot");
    assert_eq!(s2.outcome, Outcome::Applied);
    assert_eq!(
        out[..s2.outputs_written]
            .iter()
            .filter(|o| matches!(o, Some(ClientOutput::AllOrNonePartialClosure { .. })))
            .count(),
        0
    );

    reg.check_invariants().expect("invariants");
}

// ============================================================================
// Issue #155.3: AdoptOrder minimal scale and leaves_qty scale inclusion.
// ============================================================================

#[test]
fn issue_155_3_adopt_order_minimal_scale_and_leaves_precision() {
    let mut reg = new_reg();
    let mut out = [None; MAX_OUTPUTS_PER_CALL];

    // Case 1: Large order_qty = 10_000_000 (scale 0) with cum_qty = 0.5 encoded at scale 12.
    let snap1 = base_snapshot(
        nz_qty(10_000_000, 0),
        qty(500_000_000_000, 12),
        None,
        ClosureState::Open,
        ExecInstFlags::NONE,
    );
    let r1 = reg
        .apply(
            ClientInput::AdoptOrder {
                cl_ord_id: Some(cid("ADOPT-MIN-1")),
                venue_order_id: Some(vid("VADOPT-MIN-1")),
                instrument_id: inst(),
                snapshot: snap1,
                user_data: UserData::default(),
                ts: Timestamp(1),
            },
            &mut out,
        )
        .expect("must adopt cleanly at scale 1 without widen_qty overflow");
    assert_eq!(r1.outcome, Outcome::Applied);
    let v1 = reg.get_order(r1.key.expect("k1")).expect("v1");
    assert_eq!(v1.acct_qty_scale, 1);
    assert_eq!(v1.order_qty, qty(100_000_000, 1));
    assert_eq!(v1.cum_accounted, qty(5, 1));
    assert_eq!(v1.leaves_qty, qty(99_999_995, 1));

    // Case 2: order_qty = 100 (scale 0), cum_qty = 1 (scale 0), leaves_qty = 98.5 (scale 1).
    let snap2 = base_snapshot(
        nz_qty(100, 0),
        qty(1, 0),
        Some(qty(985, 1)),
        ClosureState::Open,
        ExecInstFlags::NONE,
    );
    let r2 = reg
        .apply(
            ClientInput::AdoptOrder {
                cl_ord_id: Some(cid("ADOPT-LEAVES-2")),
                venue_order_id: Some(vid("VADOPT-LEAVES-2")),
                instrument_id: inst(),
                snapshot: snap2,
                user_data: UserData::default(),
                ts: Timestamp(2),
            },
            &mut out,
        )
        .expect("adopt with fractional leaves_qty");
    assert_eq!(r2.outcome, Outcome::Applied);
    let k2 = r2.key.expect("k2");
    let v2 = reg.get_order(k2).expect("v2");
    assert_eq!(v2.acct_qty_scale, 1);
    assert_eq!(v2.leaves_qty, qty(985, 1));
    assert_eq!(
        reg.export_order(k2).expect("export").leaves_qty,
        Some(qty(985, 1))
    );

    reg.check_invariants().expect("invariants");
}

// ============================================================================
// Issue #155.4: Deduplicate AllOrNonePartialClosure across OnCanceled,
// OnExpired, and non-authoritative snapshots when effective partial cum is
// unchanged.
// ============================================================================

#[test]
fn issue_155_4_dedup_aon_partial_closure_across_cancel_expire_and_non_auth_snapshot() {
    let mut reg = new_reg();
    let mut out = [None; MAX_OUTPUTS_PER_CALL];

    // Order 1: AON 100, fill 40 (no reported_cum), OnCanceled (no reported_cum) -> emits once.
    let k1 = submit_and_ack(
        &mut reg,
        "AON-DEDUP-1",
        "VAON-DEDUP-1",
        nz_qty(100, 0),
        ExecInstFlags::from_bits(ExecInstFlags::ALL_OR_NONE),
    );
    apply_fill(
        &mut reg,
        k1,
        "AON-DEDUP-1",
        "VAON-DEDUP-1",
        "E1",
        nz_qty(40, 0),
        None,
        3,
    );

    let c1 = reg
        .apply(
            ClientInput::OnCanceled {
                target: OrderRef::Key(k1),
                cl_ord_id: Some(cid("AON-DEDUP-1")),
                venue_order_id: Some(vid("VAON-DEDUP-1")),
                obs_boundary: None,
                reported_cum: None,
                reported_leaves: None,
                reported_avg_px: None,
                ts: Timestamp(4),
            },
            &mut out,
        )
        .expect("first cancel");
    assert_eq!(
        out[..c1.outputs_written]
            .iter()
            .filter(|o| matches!(o, Some(ClientOutput::AllOrNonePartialClosure { .. })))
            .count(),
        1
    );

    // Non-authoritative snapshot with cum = 40 -> eff_cum unchanged -> NO repeat.
    let non_auth_snap = base_snapshot(
        nz_qty(100, 0),
        qty(40, 0),
        Some(qty(0, 0)),
        ClosureState::Canceled,
        ExecInstFlags::from_bits(ExecInstFlags::ALL_OR_NONE),
    );
    let sn = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(k1),
                cl_ord_id: Some(cid("AON-DEDUP-1")),
                venue_order_id: Some(vid("VAON-DEDUP-1")),
                snapshot: non_auth_snap,
                authoritative: false,
                cutover_proven: false,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(5),
            },
            &mut out,
        )
        .expect("non-auth snapshot");
    assert_eq!(
        out[..sn.outputs_written]
            .iter()
            .filter(|o| matches!(o, Some(ClientOutput::AllOrNonePartialClosure { .. })))
            .count(),
        0
    );

    // OnExpired after cancel -> eff_cum unchanged -> NO repeat.
    let ex_after_c = reg
        .apply(
            ClientInput::OnExpired {
                target: OrderRef::Key(k1),
                cl_ord_id: Some(cid("AON-DEDUP-1")),
                venue_order_id: Some(vid("VAON-DEDUP-1")),
                obs_boundary: None,
                reported_cum: Some(qty(40, 0)),
                ts: Timestamp(6),
            },
            &mut out,
        )
        .expect("expired after cancel");
    assert_eq!(
        out[..ex_after_c.outputs_written]
            .iter()
            .filter(|o| matches!(o, Some(ClientOutput::AllOrNonePartialClosure { .. })))
            .count(),
        0
    );

    // Order 2: AON 100, fill 40 (no reported_cum), OnCanceled (no reported_cum),
    // then second OnCanceled with reported_cum = 40 -> NO repeat.
    let k2 = submit_and_ack(
        &mut reg,
        "AON-DEDUP-2",
        "VAON-DEDUP-2",
        nz_qty(100, 0),
        ExecInstFlags::from_bits(ExecInstFlags::ALL_OR_NONE),
    );
    apply_fill(
        &mut reg,
        k2,
        "AON-DEDUP-2",
        "VAON-DEDUP-2",
        "E2",
        nz_qty(40, 0),
        None,
        7,
    );
    let c2a = reg
        .apply(
            ClientInput::OnCanceled {
                target: OrderRef::Key(k2),
                cl_ord_id: Some(cid("AON-DEDUP-2")),
                venue_order_id: Some(vid("VAON-DEDUP-2")),
                obs_boundary: None,
                reported_cum: None,
                reported_leaves: None,
                reported_avg_px: None,
                ts: Timestamp(8),
            },
            &mut out,
        )
        .expect("cancel 2a");
    assert_eq!(
        out[..c2a.outputs_written]
            .iter()
            .filter(|o| matches!(o, Some(ClientOutput::AllOrNonePartialClosure { .. })))
            .count(),
        1
    );
    let c2b = reg
        .apply(
            ClientInput::OnCanceled {
                target: OrderRef::Key(k2),
                cl_ord_id: Some(cid("AON-DEDUP-2")),
                venue_order_id: Some(vid("VAON-DEDUP-2")),
                obs_boundary: None,
                reported_cum: Some(qty(40, 0)),
                reported_leaves: None,
                reported_avg_px: None,
                ts: Timestamp(9),
            },
            &mut out,
        )
        .expect("cancel 2b");
    assert_eq!(
        out[..c2b.outputs_written]
            .iter()
            .filter(|o| matches!(o, Some(ClientOutput::AllOrNonePartialClosure { .. })))
            .count(),
        0
    );

    // Order 3: AON 100, fill 40 (no reported_cum), OnExpired -> emits once;
    // then OnCanceled after expiry -> NO repeat.
    let k3 = submit_and_ack(
        &mut reg,
        "AON-DEDUP-3",
        "VAON-DEDUP-3",
        nz_qty(100, 0),
        ExecInstFlags::from_bits(ExecInstFlags::ALL_OR_NONE),
    );
    apply_fill(
        &mut reg,
        k3,
        "AON-DEDUP-3",
        "VAON-DEDUP-3",
        "E3",
        nz_qty(40, 0),
        None,
        10,
    );
    let e3 = reg
        .apply(
            ClientInput::OnExpired {
                target: OrderRef::Key(k3),
                cl_ord_id: Some(cid("AON-DEDUP-3")),
                venue_order_id: Some(vid("VAON-DEDUP-3")),
                obs_boundary: None,
                reported_cum: None,
                ts: Timestamp(11),
            },
            &mut out,
        )
        .expect("expire 3");
    assert_eq!(
        out[..e3.outputs_written]
            .iter()
            .filter(|o| matches!(o, Some(ClientOutput::AllOrNonePartialClosure { .. })))
            .count(),
        1
    );
    let c_after_e = reg
        .apply(
            ClientInput::OnCanceled {
                target: OrderRef::Key(k3),
                cl_ord_id: Some(cid("AON-DEDUP-3")),
                venue_order_id: Some(vid("VAON-DEDUP-3")),
                obs_boundary: None,
                reported_cum: Some(qty(40, 0)),
                reported_leaves: None,
                reported_avg_px: None,
                ts: Timestamp(12),
            },
            &mut out,
        )
        .expect("cancel after expire");
    assert_eq!(
        out[..c_after_e.outputs_written]
            .iter()
            .filter(|o| matches!(o, Some(ClientOutput::AllOrNonePartialClosure { .. })))
            .count(),
        0
    );

    // If a subsequent report genuinely increases eff_cum (40 -> 60, still < 100), emit again.
    let c_higher = reg
        .apply(
            ClientInput::OnCanceled {
                target: OrderRef::Key(k2),
                cl_ord_id: Some(cid("AON-DEDUP-2")),
                venue_order_id: Some(vid("VAON-DEDUP-2")),
                obs_boundary: None,
                reported_cum: Some(qty(60, 0)),
                reported_leaves: None,
                reported_avg_px: None,
                ts: Timestamp(13),
            },
            &mut out,
        )
        .expect("cancel with higher cum");
    assert_eq!(
        out[..c_higher.outputs_written]
            .iter()
            .filter(|o| matches!(
                o,
                Some(ClientOutput::AllOrNonePartialClosure { cum_qty, .. })
                if *cum_qty == qty(60, 0)
            ))
            .count(),
        1
    );

    reg.check_invariants().expect("invariants");
}

// ============================================================================
// Issue #155.5: Late pre-reset fill busted after a baseline reset must lower
// cum_baseline cleanly instead of causing a permanent Gap.
// ============================================================================

#[test]
fn issue_155_5_late_pre_reset_fill_busted_after_baseline_reset_no_permanent_gap() {
    let mut reg = new_reg();
    let mut out = [None; MAX_OUTPUTS_PER_CALL];
    let key = submit_and_ack(
        &mut reg,
        "BASE-155",
        "VBASE-155",
        nz_qty(100, 0),
        ExecInstFlags::NONE,
    );

    // Fill 30 with reported_cum = 50 -> Gap(20).
    let outs1 = apply_fill(
        &mut reg,
        key,
        "BASE-155",
        "VBASE-155",
        "E-PRE-1",
        nz_qty(30, 0),
        Some(qty(50, 0)),
        3,
    );
    assert!(outs1.iter().any(|o| matches!(
        o,
        ClientOutput::Gap { missing_qty, .. } if *missing_qty == qty(20, 0)
    )));

    // Replace with resets_cum_baseline: true at boundary (1, 4) -> cum_baseline = 50.
    let rep = reg
        .apply(
            ClientInput::OnReplaced {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("BASE-155-R")),
                req_cl_ord_id: None,
                unsolicited: true,
                venue_order_id: Some(vid("VBASE-155")),
                new_venue_order_id: None,
                new_qty: nz_qty(100, 0),
                new_limit_px: FieldUpdate::Keep,
                new_stop_px: FieldUpdate::Keep,
                new_display_qty: FieldUpdate::Keep,
                new_min_qty: FieldUpdate::Keep,
                new_price_spec: FieldUpdate::Keep,
                new_expire_at: FieldUpdate::Keep,
                resets_cum_baseline: true,
                obs_boundary: Some(ObsBoundary::new(1, SeqNum::try_new(4).expect("seq"))),
                ts: Timestamp(4),
            },
            &mut out,
        )
        .expect("on replaced");
    assert_eq!(rep.outcome, Outcome::Applied);

    // Late pre-reset fill of 20 arrives with boundary (1, 3) < (1, 4), proving it is pre-reset
    // (fills into the baseline deficit: 30 -> 50).
    let late = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("BASE-155-R")),
                venue_order_id: Some(vid("VBASE-155")),
                obs_boundary: Some(ObsBoundary::new(1, SeqNum::try_new(3).expect("seq"))),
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
    assert_eq!(late.outcome, Outcome::Applied);
    assert!(
        !out[..late.outputs_written]
            .iter()
            .flatten()
            .any(|o| matches!(o, ClientOutput::Gap { .. }))
    );
    assert_eq!(reg.get_order(key).expect("v").cum_accounted, qty(50, 0));

    // Bust that late pre-reset fill -> cum_accounted drops 50 -> 30 AND cum_baseline drops 50 -> 30.
    let bust = reg
        .apply(
            ClientInput::OnTradeCancel {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("BASE-155-R")),
                venue_order_id: Some(vid("VBASE-155")),
                obs_boundary: None,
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
    assert_eq!(bust.outcome, Outcome::Applied);

    // Post-reset fill of 5 with venue-relative reported_cum = 5 -> total 35 == accounted 35, NO Gap!
    let outs3 = apply_fill(
        &mut reg,
        key,
        "BASE-155-R",
        "VBASE-155",
        "E-POST-1",
        nz_qty(5, 0),
        Some(qty(5, 0)),
        7,
    );
    assert!(
        !outs3.iter().any(|o| matches!(o, ClientOutput::Gap { .. })),
        "unexpected Gap after busting late pre-reset fill: {outs3:?}"
    );
    let view = reg.get_order(key).expect("view");
    assert_eq!(view.cum_accounted, qty(35, 0));
    assert_eq!(view.cum_reported, qty(35, 0));

    reg.check_invariants().expect("invariants");
}

#[test]
fn issue_155_5_post_reset_fill_during_baseline_deficit_not_marked_in_baseline() {
    let mut reg = new_reg();
    let mut out = [None; MAX_OUTPUTS_PER_CALL];
    let key = submit_and_ack(
        &mut reg,
        "BASE-155-POST",
        "VBASE-155-POST",
        nz_qty(100, 0),
        ExecInstFlags::NONE,
    );

    // Fill 30 with reported_cum = 50 -> Gap(20).
    apply_fill(
        &mut reg,
        key,
        "BASE-155-POST",
        "VBASE-155-POST",
        "EP1",
        nz_qty(30, 0),
        Some(qty(50, 0)),
        3,
    );

    // Baseline reset -> cum_baseline = 50, deficit = 20.
    let rep = reg
        .apply(
            ClientInput::OnReplaced {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("BASE-155-POST-R")),
                req_cl_ord_id: None,
                unsolicited: true,
                venue_order_id: Some(vid("VBASE-155-POST")),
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
        .expect("on replaced");
    assert_eq!(rep.outcome, Outcome::Applied);

    // Genuine post-reset fill of 5 arrives with venue-relative reported_cum = 5 (total 55 > baseline 50).
    apply_fill(
        &mut reg,
        key,
        "BASE-155-POST-R",
        "VBASE-155-POST",
        "EPOST1",
        nz_qty(5, 0),
        Some(qty(5, 0)),
        5,
    );

    // Busting this post-reset fill must NOT reduce cum_baseline below 50.
    let bust = reg
        .apply(
            ClientInput::OnTradeCancel {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("BASE-155-POST-R")),
                venue_order_id: Some(vid("VBASE-155-POST")),
                obs_boundary: None,
                exec_id: eid("EPOST1-BUST"),
                exec_ref_id: eid("EPOST1"),
                rev_num: Some(1),
                reported_cum: Some(qty(0, 0)),
                reported_leaves: None,
                reported_status: None,
                predecessor_proven: false,
                freshness_proven: false,
                ts: Timestamp(6),
            },
            &mut out,
        )
        .expect("bust post-reset fill");
    assert_eq!(bust.outcome, Outcome::Applied);

    // Next post-reset fill of 10 with venue-relative reported_cum = 10 -> total reported = 50 + 10 = 60.
    let outs = apply_fill(
        &mut reg,
        key,
        "BASE-155-POST-R",
        "VBASE-155-POST",
        "EPOST2",
        nz_qty(10, 0),
        Some(qty(10, 0)),
        7,
    );
    assert!(outs.iter().any(|o| matches!(
        o,
        ClientOutput::Gap { missing_qty, .. } if *missing_qty == qty(20, 0)
    )));
    let view = reg.get_order(key).expect("view");
    assert_eq!(view.cum_accounted, qty(40, 0));
    assert_eq!(view.cum_reported, qty(60, 0));

    reg.check_invariants().expect("invariants");
}

// ============================================================================
// Issue #155.6: Exact leaves_qty when accepted_qty_scale > acct_qty_scale.
// ============================================================================

#[test]
fn issue_155_6_exact_leaves_when_accepted_scale_exceeds_acct_scale() {
    let mut reg = new_reg();
    let mut out = [None; MAX_OUTPUTS_PER_CALL];
    let key = submit_and_ack(
        &mut reg,
        "LEAVES-155",
        "VLEAVES-155",
        nz_qty(2, 0),
        ExecInstFlags::NONE,
    );

    // Replace order_qty to 1.5 (scale 1); acct_qty_scale remains 0.
    let rep = reg
        .apply(
            ClientInput::OnReplaced {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("LEAVES-155-R")),
                req_cl_ord_id: None,
                unsolicited: true,
                venue_order_id: Some(vid("VLEAVES-155")),
                new_venue_order_id: None,
                new_qty: nz_qty(15, 1),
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
        .expect("replace to 1.5");
    assert_eq!(rep.outcome, Outcome::Applied);

    // Fill 1 (scale 0) -> leaves must be exact 0.5 (scale 1), NOT rounded up to 1 (scale 0)!
    apply_fill(
        &mut reg,
        key,
        "LEAVES-155-R",
        "VLEAVES-155",
        "EL1",
        nz_qty(1, 0),
        Some(qty(1, 0)),
        4,
    );

    let view = reg.get_order(key).expect("view");
    assert_eq!(view.accepted_qty_scale, 1);
    assert_eq!(view.acct_qty_scale, 0);
    assert_eq!(view.ord_status, OrdStatus::PartiallyFilled);
    assert_eq!(view.leaves_qty, qty(5, 1));

    let exported = reg.export_order(key).expect("export");
    assert_eq!(exported.leaves_qty, Some(qty(5, 1)));

    // Open partial order must NOT be purgeable.
    let purge_err = reg
        .apply(
            ClientInput::ClientPurge {
                key,
                confirm_discard_history: true,
                ts: Timestamp(5),
            },
            &mut out,
        )
        .expect_err("partial order must not purge");
    assert_eq!(
        purge_err,
        OrdstateError::Transition(TransitionError::OrderNotTerminal)
    );

    // Fill remaining 0.5 -> leaves == 0, Filled, purgeable.
    apply_fill(
        &mut reg,
        key,
        "LEAVES-155-R",
        "VLEAVES-155",
        "EL2",
        nz_qty(5, 1),
        Some(qty(15, 1)),
        6,
    );
    let view_filled = reg.get_order(key).expect("view filled");
    assert_eq!(view_filled.ord_status, OrdStatus::Filled);
    assert_eq!(view_filled.leaves_qty, qty(0, 1));
    assert_eq!(
        reg.export_order(key).expect("export filled").leaves_qty,
        Some(qty(0, 1))
    );

    let purge_ok = reg
        .apply(
            ClientInput::ClientPurge {
                key,
                confirm_discard_history: true,
                ts: Timestamp(7),
            },
            &mut out,
        )
        .expect("filled order purges cleanly");
    assert_eq!(purge_ok.outcome, Outcome::Applied);

    reg.check_invariants().expect("invariants");
}
