#![allow(missing_docs)]

use ordstate_core::client::inputs::ClientInput;
use ordstate_core::client::outputs::ClientOutput;
use ordstate_core::client::registry::ClientRegistry;
use ordstate_core::error::{OrdstateError, TransitionError};
use ordstate_core::types::config::RegistryConfig;
use ordstate_core::types::enums::{
    ClosureState, OrdStatus, OrdType, QueryReason, ReconcileReason, ReportedStatus, Side,
    TimeInForce,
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

fn ob(epoch: u64, seq: u64) -> ObsBoundary {
    ObsBoundary::new(epoch, SeqNum::try_new(seq).expect("seq"))
}

fn new_reg() -> ClientRegistry {
    ClientRegistry::try_new(RegistryConfig::for_orders(64, [17u8; 16])).expect("reg")
}

fn submit_and_ack_day(
    reg: &mut ClientRegistry,
    cl_id: &str,
    venue_id: &str,
    order_qty: i64,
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
                exec_inst: ExecInstFlags::NONE,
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
        .expect("ack new");
    assert_eq!(ack.outcome, Outcome::Applied);
    key
}

/// Issue #157: an ordinary `OnExecution` with `LastQty = 50`, `CumQty = 50`, `LeavesQty = 0`,
/// and FIX `OrdStatus = '1'` (`PartiallyFilled`) on a 100-unit order must apply the 50-unit fill,
/// flag reconciliation, NOT project `OrdStatus::Filled`, and NOT become purgeable until a later
/// confirmed terminal fact.
#[test]
fn issue_157_on_execution_partially_filled_with_zero_leaves_not_purgeable() {
    let mut reg = new_reg();
    let key = submit_and_ack_day(&mut reg, "C157-1", "V157-1", 100, Some(ob(1, 2)));

    let mut out = [None; MAX_OUTPUTS_PER_CALL];
    let fill = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C157-1")),
                venue_order_id: Some(vid("V157-1")),
                obs_boundary: Some(ob(1, 3)),
                exec_id: eid("E157-1"),
                last_qty: nz_qty(50, 0),
                last_px: px(10_000, 2),
                reported_cum: Some(qty(50, 0)),
                reported_leaves: Some(Qty::ZERO),
                reported_avg_px: None,
                reported_status: Some(ReportedStatus::new(b'1')),
                alias_segment: None,
                freshness_proven: true,
                ts: Timestamp(3),
            },
            &mut out,
        )
        .expect("on execution");
    assert_eq!(fill.outcome, Outcome::Applied);

    let emitted = &out[..fill.outputs_written];
    assert!(
        emitted
            .iter()
            .any(|o| matches!(o, Some(ClientOutput::ExecutionApplied { order_key, .. }) if *order_key == key)),
        "expected ExecutionApplied in {emitted:?}"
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

    let view = reg.get_order(key).expect("view after contradictory exec");
    assert_eq!(view.closure, ClosureState::Open);
    assert_eq!(view.ord_status, OrdStatus::PartiallyFilled);
    assert_eq!(view.cum_accounted, qty(50, 0));
    assert_eq!(view.leaves_qty, qty(50, 0));
    assert!(view.needs_reconciliation);

    // ClientPurge must be refused while the lifecycle conflict is unresolved.
    let purge_err = reg
        .apply(
            ClientInput::ClientPurge {
                key,
                confirm_discard_history: true,
                ts: Timestamp(4),
            },
            &mut out,
        )
        .expect_err("open order must not be purgeable");
    assert_eq!(
        purge_err,
        OrdstateError::Transition(TransitionError::OrderNotTerminal)
    );

    // Order, aliases, and ledger history remain intact.
    assert_eq!(reg.resolve_cl_ord_id(&cid("C157-1")), Some(key));
    assert_eq!(reg.resolve_venue_order_id(&vid("V157-1")), Some(key));
    assert_eq!(
        reg.get_order(key).expect("still live").cum_accounted,
        qty(50, 0)
    );

    // A later confirmed terminal fact allows ordinary ClientPurge.
    let cxl = reg
        .apply(
            ClientInput::OnCanceled {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C157-1")),
                venue_order_id: Some(vid("V157-1")),
                obs_boundary: Some(ob(1, 4)),
                reported_cum: Some(qty(50, 0)),
                reported_leaves: Some(Qty::ZERO),
                reported_avg_px: None,
                ts: Timestamp(5),
            },
            &mut out,
        )
        .expect("on canceled");
    assert_eq!(cxl.outcome, Outcome::Applied);

    let purge_ok = reg
        .apply(
            ClientInput::ClientPurge {
                key,
                confirm_discard_history: true,
                ts: Timestamp(6),
            },
            &mut out,
        )
        .expect("purge after cancel");
    assert_eq!(purge_ok.outcome, Outcome::Applied);
    assert_eq!(reg.resolve_cl_ord_id(&cid("C157-1")), None);
}

/// Issue #157 parity: `OnTradeCorrect` with explicit `PartiallyFilled` and `reported_leaves = 0`
/// below `order_qty` also flags `ConflictingCorrection` and prevents premature `ClientPurge`.
#[test]
fn issue_157_on_trade_correct_partially_filled_with_zero_leaves_not_purgeable() {
    let mut reg = new_reg();
    let key = submit_and_ack_day(&mut reg, "C157-2", "V157-2", 100, Some(ob(1, 2)));

    let mut out = [None; MAX_OUTPUTS_PER_CALL];
    let fill = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C157-2")),
                venue_order_id: Some(vid("V157-2")),
                obs_boundary: Some(ob(1, 3)),
                exec_id: eid("E157-2"),
                last_qty: nz_qty(90, 0),
                last_px: px(10_000, 2),
                reported_cum: Some(qty(90, 0)),
                reported_leaves: Some(qty(10, 0)),
                reported_avg_px: None,
                reported_status: Some(ReportedStatus::new(b'1')),
                alias_segment: None,
                freshness_proven: true,
                ts: Timestamp(3),
            },
            &mut out,
        )
        .expect("fill 90");
    assert_eq!(fill.outcome, Outcome::Applied);

    let corr = reg
        .apply(
            ClientInput::OnTradeCorrect {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C157-2")),
                venue_order_id: Some(vid("V157-2")),
                obs_boundary: Some(ob(1, 4)),
                exec_id: eid("E157-2-CORR"),
                exec_ref_id: eid("E157-2"),
                rev_num: Some(1),
                new_qty: nz_qty(50, 0),
                new_px: px(10_000, 2),
                reported_cum: Some(qty(50, 0)),
                reported_leaves: Some(Qty::ZERO),
                reported_status: Some(ReportedStatus::new(b'1')),
                predecessor_proven: true,
                freshness_proven: true,
                ts: Timestamp(4),
            },
            &mut out,
        )
        .expect("correct 90 -> 50");
    assert_eq!(corr.outcome, Outcome::Applied);

    let emitted = &out[..corr.outputs_written];
    assert!(
        emitted.iter().any(|o| matches!(
            o,
            Some(ClientOutput::ReconciliationRequired {
                order_key,
                reason: ReconcileReason::ConflictingCorrection,
            }) if *order_key == key
        )),
        "expected ReconciliationRequired(ConflictingCorrection) in {emitted:?}"
    );

    let view = reg.get_order(key).expect("view after correction");
    assert_eq!(view.closure, ClosureState::Open);
    assert_eq!(view.ord_status, OrdStatus::PartiallyFilled);
    assert_eq!(view.cum_accounted, qty(50, 0));
    assert!(view.needs_reconciliation);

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
}

/// Issue #158: a causally post-reset fill (boundary `(1, 5) > (1, 4)`) that omits `CumQty`
/// must NOT be attributed to the pre-reset cumulative baseline; busting it at `(1, 6)` must
/// preserve the pre-reset baseline (50) and the original 20-unit `Gap`.
#[test]
fn issue_158_provably_post_reset_fill_without_cum_qty_not_charged_to_baseline() {
    let mut reg = new_reg();
    let key = submit_and_ack_day(&mut reg, "C158-1", "V158-1", 100, Some(ob(1, 2)));
    let mut out = [None; MAX_OUTPUTS_PER_CALL];

    // 1. Fill 30 with reported CumQty 50 -> Gap(20).
    let f1 = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C158-1")),
                venue_order_id: Some(vid("V158-1")),
                obs_boundary: Some(ob(1, 3)),
                exec_id: eid("E158-1"),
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
    assert!(out[..f1.outputs_written].iter().any(|o| matches!(
        o,
        Some(ClientOutput::Gap { missing_qty, .. }) if *missing_qty == qty(20, 0)
    )));

    // 2. OnReplaced with resets_cum_baseline=true at boundary (1, 4) -> baseline = 50.
    let rep = reg
        .apply(
            ClientInput::OnReplaced {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C158-1-R")),
                req_cl_ord_id: None,
                unsolicited: true,
                venue_order_id: Some(vid("V158-1")),
                new_venue_order_id: None,
                new_qty: nz_qty(100, 0),
                new_limit_px: FieldUpdate::Keep,
                new_stop_px: FieldUpdate::Keep,
                new_display_qty: FieldUpdate::Keep,
                new_min_qty: FieldUpdate::Keep,
                new_price_spec: FieldUpdate::Keep,
                new_expire_at: FieldUpdate::Keep,
                resets_cum_baseline: true,
                obs_boundary: Some(ob(1, 4)),
                ts: Timestamp(4),
            },
            &mut out,
        )
        .expect("on replaced");
    assert_eq!(rep.outcome, Outcome::Applied);

    // 3. Post-reset fill of 20 at (1, 5) with NO reported CumQty.
    let f2 = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C158-1-R")),
                venue_order_id: Some(vid("V158-1")),
                obs_boundary: Some(ob(1, 5)),
                exec_id: eid("E158-2"),
                last_qty: nz_qty(20, 0),
                last_px: px(10_000, 2),
                reported_cum: None,
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: true,
                ts: Timestamp(5),
            },
            &mut out,
        )
        .expect("post-reset fill 20");
    assert_eq!(f2.outcome, Outcome::Applied);

    // 4. Bust that post-reset fill at (1, 6).
    let bust = reg
        .apply(
            ClientInput::OnTradeCancel {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C158-1-R")),
                venue_order_id: Some(vid("V158-1")),
                obs_boundary: Some(ob(1, 6)),
                exec_id: eid("E158-2-BUST"),
                exec_ref_id: eid("E158-2"),
                rev_num: Some(1),
                reported_cum: None,
                reported_leaves: None,
                reported_status: None,
                predecessor_proven: true,
                freshness_proven: true,
                ts: Timestamp(6),
            },
            &mut out,
        )
        .expect("bust post-reset fill");
    assert_eq!(bust.outcome, Outcome::Applied);

    // 5. Post-reset fill of 5 at (1, 7) with segment-relative reported CumQty 5.
    // Expected: lifetime reported = 50 + 5 = 55, accounted = 30 + 5 = 35, Gap(20).
    let f3 = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C158-1-R")),
                venue_order_id: Some(vid("V158-1")),
                obs_boundary: Some(ob(1, 7)),
                exec_id: eid("E158-3"),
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
        .expect("post-reset fill 5");
    assert_eq!(f3.outcome, Outcome::Applied);

    let view = reg.get_order(key).expect("view after post-reset fill 5");
    assert_eq!(view.cum_reported, qty(55, 0));
    assert_eq!(view.cum_accounted, qty(35, 0));
    assert!(
        out[..f3.outputs_written].iter().any(|o| matches!(
            o,
            Some(ClientOutput::Gap { missing_qty, .. }) if *missing_qty == qty(20, 0)
        )),
        "expected Gap(20) in {:?}",
        &out[..f3.outputs_written]
    );
}

/// Issue #158 control: an ordered late pre-reset backfill (boundary `(1, 3) < (1, 4)`) IS still
/// attributed to the pre-reset baseline, so busting it lowers the baseline cleanly with no Gap.
#[test]
fn issue_158_ordered_late_pre_reset_backfill_busted_lowers_baseline() {
    let mut reg = new_reg();
    let key = submit_and_ack_day(&mut reg, "C158-2", "V158-2", 100, Some(ob(1, 1)));
    let mut out = [None; MAX_OUTPUTS_PER_CALL];

    // 1. Fill 30 at (1, 2) with reported CumQty 50 -> Gap(20).
    let f1 = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C158-2")),
                venue_order_id: Some(vid("V158-2")),
                obs_boundary: Some(ob(1, 2)),
                exec_id: eid("E158-PRE-1"),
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

    // 2. Replace with resets_cum_baseline=true at (1, 4) -> baseline = 50.
    let rep = reg
        .apply(
            ClientInput::OnReplaced {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C158-2-R")),
                req_cl_ord_id: None,
                unsolicited: true,
                venue_order_id: Some(vid("V158-2")),
                new_venue_order_id: None,
                new_qty: nz_qty(100, 0),
                new_limit_px: FieldUpdate::Keep,
                new_stop_px: FieldUpdate::Keep,
                new_display_qty: FieldUpdate::Keep,
                new_min_qty: FieldUpdate::Keep,
                new_price_spec: FieldUpdate::Keep,
                new_expire_at: FieldUpdate::Keep,
                resets_cum_baseline: true,
                obs_boundary: Some(ob(1, 4)),
                ts: Timestamp(4),
            },
            &mut out,
        )
        .expect("on replaced");
    assert_eq!(rep.outcome, Outcome::Applied);

    // 3. Late pre-reset backfill of 20 at (1, 3) < (1, 4) with no CumQty -> in baseline!
    let f_late = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C158-2")),
                venue_order_id: Some(vid("V158-2")),
                obs_boundary: Some(ob(1, 3)),
                exec_id: eid("E158-PRE-LATE"),
                last_qty: nz_qty(20, 0),
                last_px: px(10_000, 2),
                reported_cum: None,
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: true,
                ts: Timestamp(5),
            },
            &mut out,
        )
        .expect("late pre-reset fill 20");
    assert_eq!(f_late.outcome, Outcome::Applied);

    // 4. Bust the late pre-reset fill at (1, 5) -> lowers baseline 50 -> 30.
    let bust = reg
        .apply(
            ClientInput::OnTradeCancel {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C158-2-R")),
                venue_order_id: Some(vid("V158-2")),
                obs_boundary: Some(ob(1, 5)),
                exec_id: eid("E158-PRE-LATE-BUST"),
                exec_ref_id: eid("E158-PRE-LATE"),
                rev_num: Some(1),
                reported_cum: None,
                reported_leaves: None,
                reported_status: None,
                predecessor_proven: true,
                freshness_proven: true,
                ts: Timestamp(6),
            },
            &mut out,
        )
        .expect("bust late pre-reset fill");
    assert_eq!(bust.outcome, Outcome::Applied);

    // 5. Post-reset fill of 5 at (1, 6) with segment-relative CumQty 5 -> 35 == 35, no Gap.
    let f_post = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C158-2-R")),
                venue_order_id: Some(vid("V158-2")),
                obs_boundary: Some(ob(1, 6)),
                exec_id: eid("E158-POST-1"),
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
        .expect("post-reset fill 5");
    assert_eq!(f_post.outcome, Outcome::Applied);

    let view = reg.get_order(key).expect("view");
    assert_eq!(view.cum_reported, qty(35, 0));
    assert_eq!(view.cum_accounted, qty(35, 0));
    assert!(
        !out[..f_post.outputs_written]
            .iter()
            .any(|o| matches!(o, Some(ClientOutput::Gap { .. }))),
        "unexpected Gap in {:?}",
        &out[..f_post.outputs_written]
    );
}
