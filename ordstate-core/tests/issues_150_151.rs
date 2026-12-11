#![allow(missing_docs)]

use ordstate_core::client::inputs::ClientInput;
use ordstate_core::client::outputs::ClientOutput;
use ordstate_core::client::registry::ClientRegistry;
use ordstate_core::types::config::RegistryConfig;
use ordstate_core::types::enums::{
    ClosureSource, ClosureState, OrdType, QueryReason, ReconcileReason, Side, TimeInForce,
};
use ordstate_core::types::fixed::{NonZeroQty, Price, Qty};
use ordstate_core::types::ids::{
    ClOrdId, ExecId, InstrumentId, OrderKey, OrderRef, UserData, VenueOrderId,
};
use ordstate_core::types::modifiers::{ExecInstFlags, PriceSpec};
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
    ClientRegistry::try_new(RegistryConfig::for_orders(64, [15u8; 16])).expect("reg")
}

fn submit_and_ack(
    reg: &mut ClientRegistry,
    cl_id: &str,
    venue_id: &str,
    order_qty: NonZeroQty,
    expire_at: Option<Timestamp>,
) -> OrderKey {
    let mut out = [None; MAX_OUTPUTS_PER_CALL];
    let r = reg
        .apply(
            ClientInput::SendNew {
                cl_ord_id: cid(cl_id),
                instrument_id: inst(),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: if expire_at.is_some() {
                    TimeInForce::Day
                } else {
                    TimeInForce::Gtc
                },
                qty: order_qty,
                limit_px: Some(px(10_000, 2)),
                stop_px: None,
                expire_at,
                exec_inst: ExecInstFlags::NONE,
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
        .expect("ack new");
    assert_eq!(ack.outcome, Outcome::Applied);
    key
}

/// Issue #150: `OnCanceled` must commit the valid broker closure, emit `CancelTimer` and
/// `OrderClosed`, and retire pending requests even when optional `reported_cum`/`reported_leaves`
/// cannot be rescaled without overflowing `order_qty`.
#[test]
fn issue_150_on_canceled_commits_closure_when_optional_reported_qty_overflows() {
    let mut reg = new_reg();
    let key = submit_and_ack(
        &mut reg,
        "C150-CXL",
        "V150-CXL",
        nz_qty(i64::MAX / 2, 0),
        Some(Timestamp(10_000)),
    );

    // Stage a pending cancel to confirm it is retired on closure.
    let mut out = [None; MAX_OUTPUTS_PER_CALL];
    let cxl_req = reg
        .apply(
            ClientInput::SendCancel {
                target: OrderRef::Key(key),
                req_cl_ord_id: cid("C150-CXL-REQ"),
                ts: Timestamp(3),
            },
            &mut out,
        )
        .expect("send cancel");
    assert_eq!(cxl_req.outcome, Outcome::Applied);
    assert!(reg.get_order(key).expect("view").has_pending_cancel);

    let res = reg
        .apply(
            ClientInput::OnCanceled {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C150-CXL")),
                venue_order_id: Some(vid("V150-CXL")),
                obs_boundary: None,
                reported_cum: Some(qty(15, 1)),
                reported_leaves: Some(Qty::ZERO),
                reported_avg_px: None,
                ts: Timestamp(4),
            },
            &mut out,
        )
        .expect("on canceled");
    assert_eq!(res.outcome, Outcome::Applied);

    let view = reg.get_order(key).expect("view after cancel");
    assert_eq!(view.closure, ClosureState::Canceled);
    assert_eq!(view.closure_source, Some(ClosureSource::VenueFact));
    assert!(view.needs_reconciliation);
    assert!(!view.has_pending_cancel);

    let emitted = &out[..res.outputs_written];
    assert!(
        emitted.iter().any(
            |o| matches!(o, Some(ClientOutput::CancelTimer { order_key, .. }) if *order_key == key)
        ),
        "expected CancelTimer in {emitted:?}"
    );
    assert!(
        emitted.iter().any(|o| matches!(
            o,
            Some(ClientOutput::OrderClosed {
                order_key,
                closure: ClosureState::Canceled,
                closure_source: ClosureSource::VenueFact,
            }) if *order_key == key
        )),
        "expected OrderClosed(Canceled, VenueFact) in {emitted:?}"
    );
    assert!(
        emitted.iter().any(
            |o| matches!(o, Some(ClientOutput::NumericOverflow { order_key }) if *order_key == key)
        ),
        "expected NumericOverflow in {emitted:?}"
    );
    assert!(
        emitted.iter().any(|o| matches!(
            o,
            Some(ClientOutput::ReconciliationRequired {
                order_key,
                reason: ReconcileReason::NumericOverflow,
            }) if *order_key == key
        )),
        "expected ReconciliationRequired(NumericOverflow) in {emitted:?}"
    );
    assert!(
        emitted.iter().any(|o| matches!(
            o,
            Some(ClientOutput::QueryOrder {
                order_key,
                reason: QueryReason::ReconciliationRequired,
            }) if *order_key == key
        )),
        "expected QueryOrder(ReconciliationRequired) in {emitted:?}"
    );
}

/// Issue #150: `OnExpired` must commit the valid broker closure, emit `CancelTimer` and
/// `OrderClosed`, and retire pending requests even when optional `reported_cum` overflows.
#[test]
fn issue_150_on_expired_commits_closure_when_optional_reported_qty_overflows() {
    let mut reg = new_reg();
    let key = submit_and_ack(
        &mut reg,
        "C150-EXP",
        "V150-EXP",
        nz_qty(i64::MAX / 2, 0),
        Some(Timestamp(10_000)),
    );

    let mut out = [None; MAX_OUTPUTS_PER_CALL];
    let cxl_req = reg
        .apply(
            ClientInput::SendCancel {
                target: OrderRef::Key(key),
                req_cl_ord_id: cid("C150-EXP-REQ"),
                ts: Timestamp(3),
            },
            &mut out,
        )
        .expect("send cancel");
    assert_eq!(cxl_req.outcome, Outcome::Applied);

    let res = reg
        .apply(
            ClientInput::OnExpired {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C150-EXP")),
                venue_order_id: Some(vid("V150-EXP")),
                obs_boundary: None,
                reported_cum: Some(qty(15, 1)),
                ts: Timestamp(4),
            },
            &mut out,
        )
        .expect("on expired");
    assert_eq!(res.outcome, Outcome::Applied);

    let view = reg.get_order(key).expect("view after expire");
    assert_eq!(view.closure, ClosureState::Expired);
    assert_eq!(view.closure_source, Some(ClosureSource::VenueFact));
    assert!(view.needs_reconciliation);
    assert!(!view.has_pending_cancel);

    let emitted = &out[..res.outputs_written];
    assert!(
        emitted.iter().any(
            |o| matches!(o, Some(ClientOutput::CancelTimer { order_key, .. }) if *order_key == key)
        ),
        "expected CancelTimer in {emitted:?}"
    );
    assert!(
        emitted.iter().any(|o| matches!(
            o,
            Some(ClientOutput::OrderClosed {
                order_key,
                closure: ClosureState::Expired,
                closure_source: ClosureSource::VenueFact,
            }) if *order_key == key
        )),
        "expected OrderClosed(Expired, VenueFact) in {emitted:?}"
    );
    assert!(
        emitted.iter().any(
            |o| matches!(o, Some(ClientOutput::NumericOverflow { order_key }) if *order_key == key)
        ),
        "expected NumericOverflow in {emitted:?}"
    );
    assert!(
        emitted.iter().any(|o| matches!(
            o,
            Some(ClientOutput::ReconciliationRequired {
                order_key,
                reason: ReconcileReason::NumericOverflow,
            }) if *order_key == key
        )),
        "expected ReconciliationRequired(NumericOverflow) in {emitted:?}"
    );
    assert!(
        emitted.iter().any(|o| matches!(
            o,
            Some(ClientOutput::QueryOrder {
                order_key,
                reason: QueryReason::ReconciliationRequired,
            }) if *order_key == key
        )),
        "expected QueryOrder(ReconciliationRequired) in {emitted:?}"
    );
}

/// Issue #150 control: representable fractional `reported_cum` on `OnCanceled` still widens
/// cleanly, records `cum_reported = 1.5`, emits `Gap`, and does not trigger overflow.
#[test]
fn issue_150_representable_fractional_reported_cum_still_applies() {
    let mut reg = new_reg();
    let key = submit_and_ack(
        &mut reg,
        "C150-OK",
        "V150-OK",
        nz_qty(100, 0),
        Some(Timestamp(10_000)),
    );

    let mut out = [None; MAX_OUTPUTS_PER_CALL];
    let res = reg
        .apply(
            ClientInput::OnCanceled {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C150-OK")),
                venue_order_id: Some(vid("V150-OK")),
                obs_boundary: None,
                reported_cum: Some(qty(15, 1)),
                reported_leaves: Some(Qty::ZERO),
                reported_avg_px: None,
                ts: Timestamp(3),
            },
            &mut out,
        )
        .expect("on canceled");
    assert_eq!(res.outcome, Outcome::Applied);

    let view = reg.get_order(key).expect("view");
    assert_eq!(view.closure, ClosureState::Canceled);
    assert!(!view.needs_reconciliation);
    assert_eq!(view.cum_reported, qty(15, 1));

    let emitted = &out[..res.outputs_written];
    assert!(
        !emitted
            .iter()
            .any(|o| matches!(o, Some(ClientOutput::NumericOverflow { .. }))),
        "unexpected NumericOverflow in {emitted:?}"
    );
    assert!(
        emitted.iter().any(|o| matches!(
            o,
            Some(ClientOutput::Gap {
                order_key,
                missing_qty,
            }) if *order_key == key && *missing_qty == qty(15, 1)
        )),
        "expected Gap(1.5) in {emitted:?}"
    );
}

/// Issue #151: upward `OnTradeCorrect` that increases `cum_accounted` past `order_qty` must emit
/// `ClientOutput::Overfill` in addition to `ExecutionCorrected`.
#[test]
fn issue_151_on_trade_correct_emits_overfill_when_exceeding_order_qty() {
    let mut reg = new_reg();
    let key = submit_and_ack(&mut reg, "C151-1", "V151-1", nz_qty(100, 0), None);

    let mut out = [None; MAX_OUTPUTS_PER_CALL];
    let fill = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C151-1")),
                venue_order_id: Some(vid("V151-1")),
                exec_id: eid("E151-1"),
                last_qty: nz_qty(99, 0),
                last_px: px(10_000, 2),
                reported_cum: Some(qty(99, 0)),
                reported_leaves: Some(qty(1, 0)),
                reported_avg_px: None,
                reported_status: None,
                obs_boundary: None,
                alias_segment: None,
                freshness_proven: true,
                ts: Timestamp(3),
            },
            &mut out,
        )
        .expect("fill 99");
    assert_eq!(fill.outcome, Outcome::Applied);

    let corr = reg
        .apply(
            ClientInput::OnTradeCorrect {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C151-1")),
                venue_order_id: Some(vid("V151-1")),
                exec_id: eid("E151-1-CORR"),
                exec_ref_id: eid("E151-1"),
                new_qty: nz_qty(101, 0),
                new_px: px(10_000, 2),
                reported_cum: Some(qty(101, 0)),
                reported_leaves: Some(Qty::ZERO),
                reported_status: None,
                rev_num: Some(1),
                freshness_proven: true,
                predecessor_proven: true,
                obs_boundary: None,
                ts: Timestamp(4),
            },
            &mut out,
        )
        .expect("correct 99 -> 101");
    assert_eq!(corr.outcome, Outcome::Applied);

    let emitted = &out[..corr.outputs_written];
    assert!(
        emitted
            .iter()
            .any(|o| matches!(o, Some(ClientOutput::ExecutionCorrected { order_key, .. }) if *order_key == key)),
        "expected ExecutionCorrected in {emitted:?}"
    );
    assert!(
        emitted.iter().any(|o| matches!(
            o,
            Some(ClientOutput::Overfill {
                order_key,
                cum_qty,
                order_qty,
            }) if *order_key == key && *cum_qty == qty(101, 0) && *order_qty == qty(100, 0)
        )),
        "expected Overfill(101, 100) in {emitted:?}"
    );
}

/// Issue #151 cross-scale: `OnTradeCorrect` compares `cum_accounted` against `order_qty` across
/// differing scales using exact `scaled_cmp_i64`.
#[test]
fn issue_151_on_trade_correct_emits_overfill_across_scales() {
    let mut reg = new_reg();
    // Order qty = 0.5 (scale 1), initial fill = 0.25 (scale 2), corrected to 0.75 (scale 2).
    let key = submit_and_ack(&mut reg, "C151-XS", "V151-XS", nz_qty(5, 1), None);

    let mut out = [None; MAX_OUTPUTS_PER_CALL];
    let fill = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C151-XS")),
                venue_order_id: Some(vid("V151-XS")),
                exec_id: eid("E151-XS-1"),
                last_qty: nz_qty(25, 2),
                last_px: px(10_000, 2),
                reported_cum: Some(qty(25, 2)),
                reported_leaves: Some(qty(25, 2)),
                reported_avg_px: None,
                reported_status: None,
                obs_boundary: None,
                alias_segment: None,
                freshness_proven: true,
                ts: Timestamp(3),
            },
            &mut out,
        )
        .expect("fill 0.25");
    assert_eq!(fill.outcome, Outcome::Applied);

    let corr = reg
        .apply(
            ClientInput::OnTradeCorrect {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C151-XS")),
                venue_order_id: Some(vid("V151-XS")),
                exec_id: eid("E151-XS-CORR"),
                exec_ref_id: eid("E151-XS-1"),
                new_qty: nz_qty(75, 2),
                new_px: px(10_000, 2),
                reported_cum: Some(qty(75, 2)),
                reported_leaves: Some(Qty::ZERO),
                reported_status: None,
                rev_num: Some(1),
                freshness_proven: true,
                predecessor_proven: true,
                obs_boundary: None,
                ts: Timestamp(4),
            },
            &mut out,
        )
        .expect("correct 0.25 -> 0.75");
    assert_eq!(corr.outcome, Outcome::Applied);

    let emitted = &out[..corr.outputs_written];
    assert!(
        emitted.iter().any(|o| matches!(
            o,
            Some(ClientOutput::Overfill {
                order_key,
                cum_qty,
                order_qty,
            }) if *order_key == key && *cum_qty == qty(75, 2) && *order_qty == qty(5, 1)
        )),
        "expected cross-scale Overfill(0.75, 0.5) in {emitted:?}"
    );
}

/// Issue #151 control: upward `OnTradeCorrect` ending exactly at `order_qty` must NOT emit
/// `Overfill`.
#[test]
fn issue_151_on_trade_correct_at_exact_order_qty_does_not_emit_overfill() {
    let mut reg = new_reg();
    let key = submit_and_ack(&mut reg, "C151-EQ", "V151-EQ", nz_qty(100, 0), None);

    let mut out = [None; MAX_OUTPUTS_PER_CALL];
    let fill = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C151-EQ")),
                venue_order_id: Some(vid("V151-EQ")),
                exec_id: eid("E151-EQ-1"),
                last_qty: nz_qty(99, 0),
                last_px: px(10_000, 2),
                reported_cum: Some(qty(99, 0)),
                reported_leaves: Some(qty(1, 0)),
                reported_avg_px: None,
                reported_status: None,
                obs_boundary: None,
                alias_segment: None,
                freshness_proven: true,
                ts: Timestamp(3),
            },
            &mut out,
        )
        .expect("fill 99");
    assert_eq!(fill.outcome, Outcome::Applied);

    let corr = reg
        .apply(
            ClientInput::OnTradeCorrect {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C151-EQ")),
                venue_order_id: Some(vid("V151-EQ")),
                exec_id: eid("E151-EQ-CORR"),
                exec_ref_id: eid("E151-EQ-1"),
                new_qty: nz_qty(100, 0),
                new_px: px(10_000, 2),
                reported_cum: Some(qty(100, 0)),
                reported_leaves: Some(Qty::ZERO),
                reported_status: None,
                rev_num: Some(1),
                freshness_proven: true,
                predecessor_proven: true,
                obs_boundary: None,
                ts: Timestamp(4),
            },
            &mut out,
        )
        .expect("correct 99 -> 100");
    assert_eq!(corr.outcome, Outcome::Applied);

    let emitted = &out[..corr.outputs_written];
    assert!(
        emitted
            .iter()
            .any(|o| matches!(o, Some(ClientOutput::ExecutionCorrected { order_key, .. }) if *order_key == key)),
        "expected ExecutionCorrected in {emitted:?}"
    );
    assert!(
        !emitted
            .iter()
            .any(|o| matches!(o, Some(ClientOutput::Overfill { .. }))),
        "unexpected Overfill in {emitted:?}"
    );
}
