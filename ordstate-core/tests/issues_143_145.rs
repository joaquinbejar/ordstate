#![allow(missing_docs)]

use ordstate_core::client::inputs::ClientInput;
use ordstate_core::client::outputs::ClientOutput;
use ordstate_core::client::registry::ClientRegistry;
use ordstate_core::types::config::RegistryConfig;
use ordstate_core::types::enums::{
    AckState, ClosureState, OrdStatus, OrdType, ReconcileReason, Side, TimeInForce,
};
use ordstate_core::types::fixed::{NonZeroQty, Price, Qty};
use ordstate_core::types::ids::{
    ClOrdId, ExecId, InstrumentId, ObsBoundary, OrderKey, OrderRef, SeqNum, UserData, VenueOrderId,
};
use ordstate_core::types::modifiers::{ExecInstFlags, FieldUpdate, PriceSpec};
use ordstate_core::types::outcomes::{IgnoreReason, Outcome};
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

fn ob(epoch: u64, seq: u64) -> ObsBoundary {
    ObsBoundary::new(epoch, SeqNum::try_new(seq).expect("seq"))
}

fn new_reg() -> ClientRegistry {
    ClientRegistry::try_new(RegistryConfig::for_orders(64, [7u8; 16])).expect("reg")
}

const AON: ExecInstFlags = ExecInstFlags::from_bits(ExecInstFlags::ALL_OR_NONE);

fn submit_and_ack_day(
    reg: &mut ClientRegistry,
    cl_id: &str,
    venue_id: &str,
    order_qty: i64,
    exec_inst: ExecInstFlags,
    ack_boundary: Option<ObsBoundary>,
) -> OrderKey {
    let mut out = [None; MAX_OUTPUTS_PER_CALL];
    let r = reg
        .apply(
            ClientInput::SendNew {
                cl_ord_id: cid(cl_id),
                instrument_id: inst(),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Day,
                qty: nz_qty(order_qty, 0),
                limit_px: Some(px(10_000, 2)),
                stop_px: None,
                expire_at: Some(Timestamp(1_000_000)),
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
                obs_boundary: ack_boundary,
                ts: Timestamp(2),
            },
            &mut out,
        )
        .expect("ack");
    assert_eq!(ack.outcome, Outcome::Applied);
    key
}

// ============================================================================
// Issue #143: Preserve eligible fractional broker totals & use minimal_scale
// ============================================================================

#[test]
fn issue_143_execution_preserves_fractional_reported_cum_and_leaves_and_emits_gap() {
    let mut reg = new_reg();
    let key = submit_and_ack_day(&mut reg, "c143-1", "v143-1", 100, ExecInstFlags::NONE, None);
    let mut out = [None; MAX_OUTPUTS_PER_CALL];

    // LastQty=1.0 (fits scale 0), CumQty=1.5, LeavesQty=98.5.
    let res = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(key),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: Some(ob(1, 1)),
                exec_id: eid("e1"),
                last_qty: nz_qty(10, 1),
                last_px: px(10_000, 2),
                reported_cum: Some(qty(15, 1)),
                reported_leaves: Some(qty(985, 1)),
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: true,
                ts: Timestamp(3),
            },
            &mut out,
        )
        .expect("exec");
    assert_eq!(res.outcome, Outcome::Applied);
    let emitted: Vec<_> = out[..res.outputs_written]
        .iter()
        .flatten()
        .copied()
        .collect();
    assert!(
        emitted
            .iter()
            .any(|o| matches!(o, ClientOutput::ExecutionApplied { .. })),
        "expected ExecutionApplied, got {emitted:?}"
    );
    assert!(
        emitted.iter().any(|o| matches!(
            o,
            ClientOutput::Gap { missing_qty, .. } if *missing_qty == qty(5, 1)
        )),
        "expected Gap(0.5), got {emitted:?}"
    );

    let view = reg.get_order(key).expect("view");
    assert_eq!(view.acct_qty_scale, 1);
    assert_eq!(view.cum_accounted, qty(10, 1));
    assert_eq!(view.cum_reported, qty(15, 1));
    assert_eq!(view.leaves_qty, qty(985, 1));
}

#[test]
fn issue_143_no_unnecessary_widening_when_all_eligible_quantities_fit_or_ineligible() {
    let mut reg = new_reg();
    let key = submit_and_ack_day(
        &mut reg,
        "c143-fit",
        "v143-fit",
        100,
        ExecInstFlags::NONE,
        Some(ob(1, 10)),
    );
    let mut out = [None; MAX_OUTPUTS_PER_CALL];

    // All values have trailing zeros only (1.00, 1.00, 99.00) -> stay at scale 0.
    let res = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(key),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: Some(ob(1, 11)),
                exec_id: eid("e-fit-1"),
                last_qty: nz_qty(100, 2),
                last_px: px(10_000, 2),
                reported_cum: Some(qty(100, 2)),
                reported_leaves: Some(qty(9_900, 2)),
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: true,
                ts: Timestamp(3),
            },
            &mut out,
        )
        .expect("exec 1");
    assert_eq!(res.outcome, Outcome::Applied);
    assert_eq!(reg.get_order(key).expect("view").acct_qty_scale, 0);

    // Stale lifecycle watermark (1, 5) < (1, 11): fractional reported_cum=2.5 is ineligible -> no widening!
    let res2 = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(key),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: Some(ob(1, 5)),
                exec_id: eid("e-fit-2"),
                last_qty: nz_qty(1, 0),
                last_px: px(10_000, 2),
                reported_cum: Some(qty(25, 1)),
                reported_leaves: Some(qty(975, 1)),
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: true,
                ts: Timestamp(4),
            },
            &mut out,
        )
        .expect("exec 2");
    assert_eq!(res2.outcome, Outcome::Applied);
    assert_eq!(reg.get_order(key).expect("view2").acct_qty_scale, 0);

    // ForwardOnly (boundaryless) with reported_cum=0.5 <= cum_reported (1): ineligible -> no widening!
    let res3 = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(key),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                exec_id: eid("e-fit-3"),
                last_qty: nz_qty(1, 0),
                last_px: px(10_000, 2),
                reported_cum: Some(qty(5, 1)),
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: true,
                ts: Timestamp(5),
            },
            &mut out,
        )
        .expect("exec 3");
    assert_eq!(res3.outcome, Outcome::Applied);
    assert_eq!(reg.get_order(key).expect("view3").acct_qty_scale, 0);
}

#[test]
fn issue_143_unrepresentable_reported_total_emits_numeric_overflow_and_reconciliation() {
    let mut reg = new_reg();
    // Order qty i64::MAX / 2 at scale 0 cannot widen to scale 1.
    let huge = i64::MAX / 2;
    let key = submit_and_ack_day(
        &mut reg,
        "c143-ovf",
        "v143-ovf",
        huge,
        ExecInstFlags::NONE,
        None,
    );
    let mut out = [None; MAX_OUTPUTS_PER_CALL];

    // OnExecution with last_qty=1 (fits scale 0) but eligible reported_cum=1.5 (requires scale 1 -> overflow).
    let res = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(key),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: Some(ob(1, 1)),
                exec_id: eid("e-ovf"),
                last_qty: nz_qty(1, 0),
                last_px: px(100, 2),
                reported_cum: Some(qty(15, 1)),
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: true,
                ts: Timestamp(3),
            },
            &mut out,
        )
        .expect("exec ovf");
    assert_eq!(res.outcome, Outcome::Applied);
    let emitted: Vec<_> = out[..res.outputs_written]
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
    assert!(
        emitted.iter().any(|o| matches!(
            o,
            ClientOutput::ReconciliationRequired {
                reason: ReconcileReason::NumericOverflow,
                ..
            }
        )),
        "expected ReconciliationRequired(NumericOverflow), got {emitted:?}"
    );
    let view = reg.get_order(key).expect("view");
    assert!(view.needs_reconciliation);
    assert_eq!(view.cum_accounted, qty(0, 0));
    assert_eq!(view.cum_reported, qty(0, 0));

    // Also verify OnCanceled with fractional reported_cum preserves gap on normal order.
    let k2 = submit_and_ack_day(
        &mut reg,
        "c143-cxl",
        "v143-cxl",
        100,
        ExecInstFlags::NONE,
        None,
    );
    let cxl = reg
        .apply(
            ClientInput::OnCanceled {
                target: OrderRef::Key(k2),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: Some(ob(1, 2)),
                reported_cum: Some(qty(15, 1)),
                reported_leaves: Some(qty(0, 1)),
                reported_avg_px: None,
                ts: Timestamp(4),
            },
            &mut out,
        )
        .expect("cxl");
    assert_eq!(cxl.outcome, Outcome::Applied);
    let cxl_out: Vec<_> = out[..cxl.outputs_written]
        .iter()
        .flatten()
        .copied()
        .collect();
    assert!(
        cxl_out.iter().any(|o| matches!(
            o,
            ClientOutput::Gap { missing_qty, .. } if *missing_qty == qty(15, 1)
        )),
        "expected Gap(1.5) on OnCanceled, got {cxl_out:?}"
    );
    assert_eq!(reg.get_order(k2).expect("v2").cum_reported, qty(15, 1));
}

#[test]
fn issue_143_comment_minimal_scale_avoids_spurious_overflow_on_wire_trailing_zeros() {
    let mut reg = new_reg();
    let mut out = [None; MAX_OUTPUTS_PER_CALL];

    // Case 1: qty 10_000_000 (scale 0), fill of 7, then fill of 0.5 written as Qty(500_000_000_000, 12).
    let k1 = submit_and_ack_day(
        &mut reg,
        "c143-m1",
        "v143-m1",
        10_000_000,
        ExecInstFlags::NONE,
        None,
    );
    let _ = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(k1),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                exec_id: eid("m1-e1"),
                last_qty: nz_qty(7, 0),
                last_px: px(10_000, 2),
                reported_cum: Some(qty(7, 0)),
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: true,
                ts: Timestamp(3),
            },
            &mut out,
        )
        .expect("fill 7");
    let r1 = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(k1),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                exec_id: eid("m1-e2"),
                last_qty: nz_qty(500_000_000_000, 12),
                last_px: px(10_000, 2),
                reported_cum: Some(qty(7_500_000_000_000, 12)),
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: true,
                ts: Timestamp(4),
            },
            &mut out,
        )
        .expect("fill 0.5 at scale 12");
    assert_eq!(r1.outcome, Outcome::Applied);
    let v1 = reg.get_order(k1).expect("v1");
    assert_eq!(v1.acct_qty_scale, 1);
    assert_eq!(v1.cum_accounted, qty(75, 1));
    assert_eq!(v1.leaves_qty, qty(99_999_925, 1));
    assert!(!v1.needs_reconciliation);

    // Case 2: qty 10_000_000_000 (scale 0), first fill of 1.5 written as Qty(1_500_000_000, 9).
    let k2 = submit_and_ack_day(
        &mut reg,
        "c143-m2",
        "v143-m2",
        10_000_000_000,
        ExecInstFlags::NONE,
        None,
    );
    let r2 = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(k2),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                exec_id: eid("m2-e1"),
                last_qty: nz_qty(1_500_000_000, 9),
                last_px: px(10_000, 2),
                reported_cum: Some(qty(1_500_000_000, 9)),
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: true,
                ts: Timestamp(5),
            },
            &mut out,
        )
        .expect("fill 1.5 at scale 9");
    assert_eq!(r2.outcome, Outcome::Applied);
    let v2 = reg.get_order(k2).expect("v2");
    assert_eq!(v2.acct_qty_scale, 1);
    assert_eq!(v2.cum_accounted, qty(15, 1));
    assert_eq!(v2.ord_status, OrdStatus::PartiallyFilled);

    // Cases 3 & 4: qty 10_000_000, fill 7, then non-auth and auth snapshots with cum_qty=7.5 at scale 12.
    let k3 = submit_and_ack_day(
        &mut reg,
        "c143-m3",
        "v143-m3",
        10_000_000,
        ExecInstFlags::NONE,
        None,
    );
    let _ = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(k3),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                exec_id: eid("m3-e1"),
                last_qty: nz_qty(7, 0),
                last_px: px(10_000, 2),
                reported_cum: Some(qty(7, 0)),
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: true,
                ts: Timestamp(6),
            },
            &mut out,
        )
        .expect("fill 7");
    let mut snap = reg.export_order(k3).expect("export");
    snap.cum_qty = qty(7_500_000_000_000, 12);
    snap.leaves_qty = None;
    snap.obs_boundary = None;

    // Non-authoritative snapshot emits Gap(0.5) once, then quiet on repeat.
    let ns1 = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(k3),
                cl_ord_id: None,
                venue_order_id: None,
                snapshot: snap,
                authoritative: false,
                cutover_proven: false,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(7),
            },
            &mut out,
        )
        .expect("non-auth 1");
    assert_eq!(ns1.outcome, Outcome::Applied);
    assert!(
        out[..ns1.outputs_written]
            .iter()
            .flatten()
            .any(|o| matches!(
                o,
                ClientOutput::Gap { missing_qty, .. } if *missing_qty == qty(5, 1)
            )),
        "expected Gap(0.5)"
    );
    let ns2 = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(k3),
                cl_ord_id: None,
                venue_order_id: None,
                snapshot: snap,
                authoritative: false,
                cutover_proven: false,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(8),
            },
            &mut out,
        )
        .expect("non-auth 2");
    assert_eq!(ns2.outcome, Outcome::Applied);
    assert_eq!(ns2.outputs_written, 0);

    // Authoritative snapshot with cutover_proven emits LevelAdjusted(+0.5).
    let as1 = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(k3),
                cl_ord_id: None,
                venue_order_id: None,
                snapshot: snap,
                authoritative: true,
                cutover_proven: true,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(9),
            },
            &mut out,
        )
        .expect("auth 1");
    assert_eq!(as1.outcome, Outcome::Applied);
    assert!(
        out[..as1.outputs_written]
            .iter()
            .flatten()
            .any(|o| matches!(
                o,
                ClientOutput::LevelAdjusted {
                    delta_qty: 5,
                    qty_scale: 1,
                    ..
                }
            )),
        "expected LevelAdjusted(+0.5)"
    );
}

// ============================================================================
// Issue #144: Cross-scale Overfill and AllOrNonePartialClosure detection
// ============================================================================

#[test]
fn issue_144_aon_partial_closure_and_overfill_when_accepted_finer_than_acct() {
    let mut reg = new_reg();
    let mut out = [None; MAX_OUTPUTS_PER_CALL];

    // 1. AON DAY limit order -> unsolicited OnReplaced to 1.5 (scale 1) -> fill 1 (scale 0) -> OnCanceled.
    let k1 = submit_and_ack_day(
        &mut reg,
        "c144-aon-cxl",
        "v144-aon-cxl",
        10,
        AON,
        Some(ob(1, 1)),
    );
    let _ = reg
        .apply(
            ClientInput::OnReplaced {
                target: OrderRef::Key(k1),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: Some(ob(1, 2)),
                req_cl_ord_id: None,
                unsolicited: true,
                new_venue_order_id: None,
                new_qty: nz_qty(15, 1),
                new_limit_px: FieldUpdate::Keep,
                new_stop_px: FieldUpdate::Keep,
                new_expire_at: FieldUpdate::Keep,
                new_display_qty: FieldUpdate::Keep,
                new_min_qty: FieldUpdate::Keep,
                new_price_spec: FieldUpdate::Keep,
                resets_cum_baseline: false,
                ts: Timestamp(3),
            },
            &mut out,
        )
        .expect("replace 1.5");
    let _ = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(k1),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: Some(ob(1, 3)),
                exec_id: eid("e144-1"),
                last_qty: nz_qty(1, 0),
                last_px: px(10_000, 2),
                reported_cum: Some(qty(1, 0)),
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: true,
                ts: Timestamp(4),
            },
            &mut out,
        )
        .expect("fill 1");
    let cxl = reg
        .apply(
            ClientInput::OnCanceled {
                target: OrderRef::Key(k1),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: Some(ob(1, 4)),
                reported_cum: Some(qty(1, 0)),
                reported_leaves: Some(qty(0, 0)),
                reported_avg_px: None,
                ts: Timestamp(5),
            },
            &mut out,
        )
        .expect("cancel");
    let cxl_out: Vec<_> = out[..cxl.outputs_written]
        .iter()
        .flatten()
        .copied()
        .collect();
    assert!(
        cxl_out.iter().any(|o| matches!(
            o,
            ClientOutput::AllOrNonePartialClosure {
                cum_qty,
                order_qty,
                ..
            } if *cum_qty == qty(1, 0) && cum_qty.scale() == 0
                && *order_qty == qty(15, 1) && order_qty.scale() == 1
        )),
        "expected AllOrNonePartialClosure(1 / 1.5) with native scales, got {cxl_out:?}"
    );

    // 2. Same sequence closed via OnExpired.
    let k2 = submit_and_ack_day(
        &mut reg,
        "c144-aon-exp",
        "v144-aon-exp",
        10,
        AON,
        Some(ob(1, 1)),
    );
    let _ = reg
        .apply(
            ClientInput::OnReplaced {
                target: OrderRef::Key(k2),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: Some(ob(1, 2)),
                req_cl_ord_id: None,
                unsolicited: true,
                new_venue_order_id: None,
                new_qty: nz_qty(15, 1),
                new_limit_px: FieldUpdate::Keep,
                new_stop_px: FieldUpdate::Keep,
                new_expire_at: FieldUpdate::Keep,
                new_display_qty: FieldUpdate::Keep,
                new_min_qty: FieldUpdate::Keep,
                new_price_spec: FieldUpdate::Keep,
                resets_cum_baseline: false,
                ts: Timestamp(3),
            },
            &mut out,
        )
        .expect("replace 1.5");
    let _ = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(k2),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: Some(ob(1, 3)),
                exec_id: eid("e144-2"),
                last_qty: nz_qty(1, 0),
                last_px: px(10_000, 2),
                reported_cum: Some(qty(1, 0)),
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: true,
                ts: Timestamp(4),
            },
            &mut out,
        )
        .expect("fill 1");
    let exp = reg
        .apply(
            ClientInput::OnExpired {
                target: OrderRef::Key(k2),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: Some(ob(1, 4)),
                reported_cum: Some(qty(1, 0)),
                ts: Timestamp(5),
            },
            &mut out,
        )
        .expect("expire");
    assert!(
        out[..exp.outputs_written]
            .iter()
            .flatten()
            .any(|o| matches!(
                o,
                ClientOutput::AllOrNonePartialClosure {
                    cum_qty,
                    order_qty,
                    ..
                } if *cum_qty == qty(1, 0) && *order_qty == qty(15, 1)
            )),
        "expected AllOrNonePartialClosure on OnExpired"
    );

    // 3. Overfill: OnReplaced to 0.5 (scale 1), then execution of 1 (scale 0).
    let k3 = submit_and_ack_day(
        &mut reg,
        "c144-ovf",
        "v144-ovf",
        10,
        ExecInstFlags::NONE,
        Some(ob(1, 1)),
    );
    let _ = reg
        .apply(
            ClientInput::OnReplaced {
                target: OrderRef::Key(k3),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: Some(ob(1, 2)),
                req_cl_ord_id: None,
                unsolicited: true,
                new_venue_order_id: None,
                new_qty: nz_qty(5, 1),
                new_limit_px: FieldUpdate::Keep,
                new_stop_px: FieldUpdate::Keep,
                new_expire_at: FieldUpdate::Keep,
                new_display_qty: FieldUpdate::Keep,
                new_min_qty: FieldUpdate::Keep,
                new_price_spec: FieldUpdate::Keep,
                resets_cum_baseline: false,
                ts: Timestamp(3),
            },
            &mut out,
        )
        .expect("replace 0.5");
    let fill = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(k3),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: Some(ob(1, 3)),
                exec_id: eid("e144-3"),
                last_qty: nz_qty(1, 0),
                last_px: px(10_000, 2),
                reported_cum: Some(qty(1, 0)),
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: true,
                ts: Timestamp(4),
            },
            &mut out,
        )
        .expect("fill 1");
    let fill_out: Vec<_> = out[..fill.outputs_written]
        .iter()
        .flatten()
        .copied()
        .collect();
    assert!(
        fill_out.iter().any(|o| matches!(
            o,
            ClientOutput::Overfill {
                cum_qty,
                order_qty,
                ..
            } if *cum_qty == qty(1, 0) && cum_qty.scale() == 0
                && *order_qty == qty(5, 1) && order_qty.scale() == 1
        )),
        "expected Overfill(1 / 0.5) with native scales, got {fill_out:?}"
    );
}

#[test]
fn issue_144_comment_trailing_zeros_restatement_still_emits_aon_and_overfill() {
    let mut reg = new_reg();
    let mut out = [None; MAX_OUTPUTS_PER_CALL];

    // 1. AON 100 (scale 0) -> OnReplaced 100.00 (scale 2) -> fill 30.00 -> OnCanceled 30.00 -> AON anomaly.
    let k1 = submit_and_ack_day(&mut reg, "c144-c1", "v144-c1", 100, AON, None);
    let _ = reg
        .apply(
            ClientInput::OnReplaced {
                target: OrderRef::Key(k1),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                req_cl_ord_id: None,
                unsolicited: true,
                new_venue_order_id: None,
                new_qty: nz_qty(10_000, 2),
                new_limit_px: FieldUpdate::Keep,
                new_stop_px: FieldUpdate::Keep,
                new_expire_at: FieldUpdate::Keep,
                new_display_qty: FieldUpdate::Keep,
                new_min_qty: FieldUpdate::Keep,
                new_price_spec: FieldUpdate::Keep,
                resets_cum_baseline: false,
                ts: Timestamp(3),
            },
            &mut out,
        )
        .expect("replace 100.00");
    let _ = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(k1),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                exec_id: eid("e144-c1"),
                last_qty: nz_qty(3_000, 2),
                last_px: px(10_000, 2),
                reported_cum: Some(qty(3_000, 2)),
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: true,
                ts: Timestamp(4),
            },
            &mut out,
        )
        .expect("fill 30.00");
    let cxl = reg
        .apply(
            ClientInput::OnCanceled {
                target: OrderRef::Key(k1),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                reported_cum: Some(qty(3_000, 2)),
                reported_leaves: None,
                reported_avg_px: None,
                ts: Timestamp(5),
            },
            &mut out,
        )
        .expect("cxl");
    assert!(
        out[..cxl.outputs_written]
            .iter()
            .flatten()
            .any(|o| matches!(o, ClientOutput::AllOrNonePartialClosure { .. })),
        "expected AllOrNonePartialClosure"
    );

    // 2. Order 100 (scale 0) -> OnReplaced 100.00 -> fill 150.00 -> Overfill.
    let k2 = submit_and_ack_day(
        &mut reg,
        "c144-c2",
        "v144-c2",
        100,
        ExecInstFlags::NONE,
        None,
    );
    let _ = reg
        .apply(
            ClientInput::OnReplaced {
                target: OrderRef::Key(k2),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                req_cl_ord_id: None,
                unsolicited: true,
                new_venue_order_id: None,
                new_qty: nz_qty(10_000, 2),
                new_limit_px: FieldUpdate::Keep,
                new_stop_px: FieldUpdate::Keep,
                new_expire_at: FieldUpdate::Keep,
                new_display_qty: FieldUpdate::Keep,
                new_min_qty: FieldUpdate::Keep,
                new_price_spec: FieldUpdate::Keep,
                resets_cum_baseline: false,
                ts: Timestamp(3),
            },
            &mut out,
        )
        .expect("replace 100.00");
    let f2 = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(k2),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                exec_id: eid("e144-c2"),
                last_qty: nz_qty(15_000, 2),
                last_px: px(10_000, 2),
                reported_cum: Some(qty(15_000, 2)),
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: true,
                ts: Timestamp(4),
            },
            &mut out,
        )
        .expect("fill 150.00");
    assert!(
        out[..f2.outputs_written]
            .iter()
            .flatten()
            .any(|o| matches!(o, ClientOutput::Overfill { .. })),
        "expected Overfill after OnReplaced 100.00"
    );

    // 3. Order 100 (scale 0) -> authoritative snapshot with order_qty: 100.00, cum_qty: 0 -> fill 150.00 -> Overfill.
    let k3 = submit_and_ack_day(
        &mut reg,
        "c144-c3",
        "v144-c3",
        100,
        ExecInstFlags::NONE,
        None,
    );
    let mut snap = reg.export_order(k3).expect("export");
    snap.order_qty = nz_qty(10_000, 2);
    snap.cum_qty = qty(0, 0);
    snap.leaves_qty = None;
    let _ = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(k3),
                cl_ord_id: None,
                venue_order_id: None,
                snapshot: snap,
                authoritative: true,
                cutover_proven: true,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(3),
            },
            &mut out,
        )
        .expect("auth snap");
    let f3 = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(k3),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                exec_id: eid("e144-c3"),
                last_qty: nz_qty(15_000, 2),
                last_px: px(10_000, 2),
                reported_cum: Some(qty(15_000, 2)),
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: true,
                ts: Timestamp(4),
            },
            &mut out,
        )
        .expect("fill 150.00");
    assert!(
        out[..f3.outputs_written]
            .iter()
            .flatten()
            .any(|o| matches!(o, ClientOutput::Overfill { .. })),
        "expected Overfill after authoritative snapshot order_qty 100.00"
    );
}

// ============================================================================
// Issue #145: export_order without cutover & AON bust/correct/auth-snapshot
// ============================================================================

#[test]
fn issue_145_item2_export_order_without_cutover_emits_none_obs_boundary() {
    let mut src = new_reg();
    let mut dst = new_reg();
    let mut out = [None; MAX_OUTPUTS_PER_CALL];

    // Order acknowledged with lifecycle obs_boundary (1, 5), no cutover.
    let k_src = submit_and_ack_day(
        &mut src,
        "c145-2",
        "v145-2",
        100,
        ExecInstFlags::NONE,
        Some(ob(1, 5)),
    );
    let exported = src.export_order(k_src).expect("export");
    assert_eq!(
        exported.obs_boundary, None,
        "export_order with no cutover must emit obs_boundary: None (not last_lifecycle_boundary)"
    );

    let adopt = dst
        .apply(
            ClientInput::AdoptOrder {
                cl_ord_id: Some(cid("c145-2")),
                venue_order_id: Some(vid("v145-2")),
                instrument_id: inst(),
                snapshot: exported,
                user_data: UserData::default(),
                ts: Timestamp(3),
            },
            &mut out,
        )
        .expect("adopt");
    assert_eq!(adopt.outcome, Outcome::Applied);
    let k_dst = adopt.key.expect("k_dst");

    // A fill observed at (1, 4) (earlier than the ack's lifecycle boundary (1, 5)) must NOT be
    // rejected as PreCutoverBackfill!
    let r_unproven = dst
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(k_dst),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: Some(ob(1, 4)),
                exec_id: eid("e145-2-u"),
                last_qty: nz_qty(7, 0),
                last_px: px(10_000, 2),
                reported_cum: Some(qty(7, 0)),
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(4),
            },
            &mut out,
        )
        .expect("exec unproven");
    assert_ne!(
        r_unproven.outcome,
        Outcome::Ignored(IgnoreReason::PreCutoverBackfill)
    );

    let r_proven = dst
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(k_dst),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: Some(ob(1, 4)),
                exec_id: eid("e145-2-p"),
                last_qty: nz_qty(7, 0),
                last_px: px(10_000, 2),
                reported_cum: Some(qty(7, 0)),
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: true,
                ts: Timestamp(5),
            },
            &mut out,
        )
        .expect("exec proven");
    assert_eq!(r_proven.outcome, Outcome::Applied);
    assert_eq!(dst.get_order(k_dst).expect("view").cum_accounted, qty(7, 0));
}

#[test]
fn issue_145_item3_aon_partial_closure_on_bust_correct_and_dedup_on_auth_snapshots() {
    let mut reg = new_reg();
    let mut out = [None; MAX_OUTPUTS_PER_CALL];

    // 1. AON order of 10, canceled at 0, late fill of 10, then OnTradeCorrect to 7 -> AllOrNonePartialClosure.
    let k1 = submit_and_ack_day(&mut reg, "c145-3a", "v145-3a", 10, AON, None);
    let _ = reg
        .apply(
            ClientInput::OnCanceled {
                target: OrderRef::Key(k1),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                reported_cum: Some(qty(0, 0)),
                reported_leaves: Some(qty(0, 0)),
                reported_avg_px: None,
                ts: Timestamp(3),
            },
            &mut out,
        )
        .expect("cxl");
    let _ = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(k1),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                exec_id: eid("e145-3a-1"),
                last_qty: nz_qty(10, 0),
                last_px: px(10_000, 2),
                reported_cum: Some(qty(10, 0)),
                reported_leaves: Some(qty(0, 0)),
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: true,
                ts: Timestamp(4),
            },
            &mut out,
        )
        .expect("late fill 10");
    let corr = reg
        .apply(
            ClientInput::OnTradeCorrect {
                target: OrderRef::Key(k1),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                exec_id: eid("e145-3a-corr"),
                exec_ref_id: eid("e145-3a-1"),
                rev_num: Some(1),
                new_qty: nz_qty(7, 0),
                new_px: px(10_000, 2),
                reported_cum: Some(qty(7, 0)),
                reported_leaves: Some(qty(0, 0)),
                reported_status: None,
                freshness_proven: true,
                predecessor_proven: true,
                ts: Timestamp(5),
            },
            &mut out,
        )
        .expect("trade correct to 7");
    assert_eq!(corr.outcome, Outcome::Applied);
    assert!(
        out[..corr.outputs_written]
            .iter()
            .flatten()
            .any(|o| matches!(
                o,
                ClientOutput::AllOrNonePartialClosure {
                    cum_qty,
                    order_qty,
                    ..
                } if *cum_qty == qty(7, 0) && *order_qty == qty(10, 0)
            )),
        "expected AllOrNonePartialClosure(7/10) on OnTradeCorrect"
    );

    // 2. AON order of 10, canceled at 0, two late fills of 5 + 5, then OnTradeCancel of one 5 -> AllOrNonePartialClosure.
    let k2 = submit_and_ack_day(&mut reg, "c145-3b", "v145-3b", 10, AON, None);
    let _ = reg
        .apply(
            ClientInput::OnCanceled {
                target: OrderRef::Key(k2),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                reported_cum: Some(qty(0, 0)),
                reported_leaves: Some(qty(0, 0)),
                reported_avg_px: None,
                ts: Timestamp(3),
            },
            &mut out,
        )
        .expect("cxl");
    let _ = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(k2),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                exec_id: eid("e145-3b-1"),
                last_qty: nz_qty(5, 0),
                last_px: px(10_000, 2),
                reported_cum: Some(qty(5, 0)),
                reported_leaves: Some(qty(0, 0)),
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: true,
                ts: Timestamp(4),
            },
            &mut out,
        )
        .expect("late fill 5a");
    let _ = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(k2),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                exec_id: eid("e145-3b-2"),
                last_qty: nz_qty(5, 0),
                last_px: px(10_000, 2),
                reported_cum: Some(qty(10, 0)),
                reported_leaves: Some(qty(0, 0)),
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: true,
                ts: Timestamp(5),
            },
            &mut out,
        )
        .expect("late fill 5b");
    let bust = reg
        .apply(
            ClientInput::OnTradeCancel {
                target: OrderRef::Key(k2),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                exec_id: eid("e145-3b-bust"),
                exec_ref_id: eid("e145-3b-2"),
                rev_num: Some(1),
                reported_cum: Some(qty(5, 0)),
                reported_leaves: Some(qty(0, 0)),
                reported_status: None,
                freshness_proven: true,
                predecessor_proven: true,
                ts: Timestamp(6),
            },
            &mut out,
        )
        .expect("bust 5b");
    assert_eq!(bust.outcome, Outcome::Applied);
    assert!(
        out[..bust.outputs_written]
            .iter()
            .flatten()
            .any(|o| matches!(
                o,
                ClientOutput::AllOrNonePartialClosure {
                    cum_qty,
                    order_qty,
                    ..
                } if *cum_qty == qty(5, 0) && *order_qty == qty(10, 0)
            )),
        "expected AllOrNonePartialClosure(5/10) on OnTradeCancel"
    );

    // 3. AON order of 10, fill of 3, OnCanceled, then identical authoritative closed snapshot 3 times:
    //    no repeated AllOrNonePartialClosure!
    let k3 = submit_and_ack_day(&mut reg, "c145-3c", "v145-3c", 10, AON, None);
    let _ = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(k3),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                exec_id: eid("e145-3c-1"),
                last_qty: nz_qty(3, 0),
                last_px: px(10_000, 2),
                reported_cum: Some(qty(3, 0)),
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: true,
                ts: Timestamp(3),
            },
            &mut out,
        )
        .expect("fill 3");
    let cxl3 = reg
        .apply(
            ClientInput::OnCanceled {
                target: OrderRef::Key(k3),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                reported_cum: Some(qty(3, 0)),
                reported_leaves: Some(qty(0, 0)),
                reported_avg_px: None,
                ts: Timestamp(4),
            },
            &mut out,
        )
        .expect("cxl 3");
    assert!(
        out[..cxl3.outputs_written]
            .iter()
            .flatten()
            .any(|o| matches!(o, ClientOutput::AllOrNonePartialClosure { .. })),
        "OnCanceled emits AllOrNonePartialClosure once"
    );

    let mut auth_snap = reg.export_order(k3).expect("export");
    auth_snap.ack = AckState::Acknowledged;
    auth_snap.closure = ClosureState::Canceled;
    auth_snap.cum_qty = qty(3, 0);
    auth_snap.obs_boundary = None;
    for i in 0..3 {
        let r = reg
            .apply(
                ClientInput::OnOrderSnapshot {
                    target: OrderRef::Key(k3),
                    cl_ord_id: None,
                    venue_order_id: None,
                    snapshot: auth_snap,
                    authoritative: true,
                    cutover_proven: true,
                    resolved_cancel_req_id: None,
                    resolved_replace_req_id: None,
                    ts: Timestamp(10 + i),
                },
                &mut out,
            )
            .expect("auth snap repeat");
        assert_eq!(r.outcome, Outcome::Applied);
        assert!(
            !out[..r.outputs_written]
                .iter()
                .flatten()
                .any(|o| matches!(o, ClientOutput::AllOrNonePartialClosure { .. })),
            "repeated identical authoritative closed snapshot #{i} must not emit AllOrNonePartialClosure"
        );
    }

    // 4. Open AON order of 10 with fill 3, closed by authoritative snapshot 3 times -> emits ONCE on #1 only.
    let k4 = submit_and_ack_day(&mut reg, "c145-3d", "v145-3d", 10, AON, None);
    let _ = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(k4),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                exec_id: eid("e145-3d-1"),
                last_qty: nz_qty(3, 0),
                last_px: px(10_000, 2),
                reported_cum: Some(qty(3, 0)),
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: true,
                ts: Timestamp(3),
            },
            &mut out,
        )
        .expect("fill 3");
    let mut snap4 = reg.export_order(k4).expect("export");
    snap4.closure = ClosureState::Canceled;
    snap4.obs_boundary = None;
    let mut aon_count = 0usize;
    for i in 0..3 {
        let r = reg
            .apply(
                ClientInput::OnOrderSnapshot {
                    target: OrderRef::Key(k4),
                    cl_ord_id: None,
                    venue_order_id: None,
                    snapshot: snap4,
                    authoritative: true,
                    cutover_proven: true,
                    resolved_cancel_req_id: None,
                    resolved_replace_req_id: None,
                    ts: Timestamp(20 + i),
                },
                &mut out,
            )
            .expect("auth snap 4");
        assert_eq!(r.outcome, Outcome::Applied);
        if out[..r.outputs_written]
            .iter()
            .flatten()
            .any(|o| matches!(o, ClientOutput::AllOrNonePartialClosure { .. }))
        {
            aon_count += 1;
        }
    }
    assert_eq!(
        aon_count, 1,
        "closing authoritative snapshot must emit AllOrNonePartialClosure exactly once"
    );
}
