#![allow(missing_docs)]

//! Regression tests for Issue #160 (`ordstate-contingent`).
//!
//! 1. Cancels sent with `DualFillAnomaly` keep full cancel-rejection follow-up (`CancelRejected`
//!    + retry up to `CancelFailed`), and subsequent fills on still-working legs are reported.
//! 2. Over-execution by an already-`Filled` exit after an entry bust to zero emits
//!    `UnprotectedPosition` even when the sibling cancel fails.
//! 3. Interim `UnprotectedPosition` stays suppressed for `Degraded` groups and for
//!    `CancelingSibling` groups where an `OnFirstFill` entry is still working.
//! 4. `DualFillAnomaly` re-emits `CancelOrder` for an open leg whose earlier cancel already
//!    reached `CancelFailed`.

use ordstate_contingent::{
    ChildOrderSpec, ContingentAction, ContingentError, ContingentEvent, ContingentOrchestrator,
    GroupStatus, LegRole, OcoCancelPolicy, OrchestratorConfig, StepOutput, TriggerPolicy,
};
use ordstate_core::client::inputs::ClientInput;
use ordstate_core::client::registry::ClientRegistry;
use ordstate_core::types::config::RegistryConfig;
use ordstate_core::types::enums::{CxlRejReason, CxlRejResponseTo, OrdType, Side, TimeInForce};
use ordstate_core::types::fixed::{NonZeroQty, Price, Qty};
use ordstate_core::types::ids::{
    ClOrdId, ExecId, InstrumentId, OrderKey, OrderRef, UserData, VenueOrderId,
};
use ordstate_core::types::modifiers::{ExecInstFlags, PriceSpec};
use ordstate_core::types::outcomes::Outcome;
use ordstate_core::types::output_buf::MAX_OUTPUTS_PER_CALL;
use ordstate_core::types::time::Timestamp;

fn cl(s: &str) -> ClOrdId {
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

fn nz_qty(m: i64) -> NonZeroQty {
    NonZeroQty::try_new(m, 0).expect("nz_qty")
}

fn px(m: i64) -> Price {
    Price::try_new(m, 2).expect("px")
}

fn limit_spec(cl_id: &str, side: Side, qty: i64, limit_px: i64) -> ChildOrderSpec {
    ChildOrderSpec {
        cl_ord_id: cl(cl_id),
        instrument_id: inst(),
        side,
        ord_type: OrdType::Limit,
        tif: TimeInForce::Gtc,
        qty: nz_qty(qty),
        limit_px: Some(px(limit_px)),
        stop_px: None,
        expire_at: None,
        exec_inst: ExecInstFlags::NONE,
        display_qty: None,
        min_qty: None,
        price_spec: PriceSpec::None,
        term_price_scale: 2,
        term_qty_scale: 0,
        user_data: UserData::default(),
    }
}

fn new_reg() -> ClientRegistry {
    ClientRegistry::try_new(RegistryConfig::for_orders(64, [0x60; 16])).expect("reg")
}

fn send_and_ack(
    reg: &mut ClientRegistry,
    spec: &ChildOrderSpec,
    venue_id: &str,
    ts_send: u64,
    ts_ack: u64,
) -> OrderKey {
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];
    let r = reg
        .apply(
            ClientInput::SendNew {
                cl_ord_id: spec.cl_ord_id,
                instrument_id: spec.instrument_id,
                side: spec.side,
                ord_type: spec.ord_type,
                tif: spec.tif,
                qty: spec.qty,
                limit_px: spec.limit_px,
                stop_px: spec.stop_px,
                expire_at: spec.expire_at,
                exec_inst: spec.exec_inst,
                display_qty: spec.display_qty,
                min_qty: spec.min_qty,
                price_spec: spec.price_spec,
                term_price_scale: spec.term_price_scale,
                term_qty_scale: spec.term_qty_scale,
                user_data: spec.user_data,
                ts: Timestamp(ts_send),
            },
            &mut buf,
        )
        .expect("send new");
    assert_eq!(r.outcome, Outcome::Applied);
    let key = r.key.expect("key");

    let ack = reg
        .apply(
            ClientInput::OnAckNew {
                target: OrderRef::Key(key),
                cl_ord_id: Some(spec.cl_ord_id),
                venue_order_id: Some(vid(venue_id)),
                obs_boundary: None,
                ts: Timestamp(ts_ack),
            },
            &mut buf,
        )
        .expect("ack");
    assert_eq!(ack.outcome, Outcome::Applied);
    key
}

fn fill(reg: &mut ClientRegistry, key: OrderKey, exec_id: &str, qty: i64, price: i64, ts: u64) {
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];
    let r = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(key),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                exec_id: eid(exec_id),
                last_qty: nz_qty(qty),
                last_px: px(price),
                reported_cum: None,
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(ts),
            },
            &mut buf,
        )
        .expect("fill");
    assert_eq!(r.outcome, Outcome::Applied);
}

fn bust(reg: &mut ClientRegistry, key: OrderKey, bust_id: &str, ref_id: &str, ts: u64) {
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];
    let r = reg
        .apply(
            ClientInput::OnTradeCancel {
                target: OrderRef::Key(key),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                exec_id: eid(bust_id),
                exec_ref_id: eid(ref_id),
                rev_num: Some(1),
                reported_cum: None,
                reported_leaves: None,
                reported_status: None,
                predecessor_proven: false,
                freshness_proven: false,
                ts: Timestamp(ts),
            },
            &mut buf,
        )
        .expect("bust");
    assert_eq!(r.outcome, Outcome::Applied);
}

fn cancel_ack(
    reg: &mut ClientRegistry,
    key: OrderKey,
    req_cl_ord_id: ClOrdId,
    ts_send: u64,
    ts_ack: u64,
) {
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];
    let _ = reg
        .apply(
            ClientInput::SendCancel {
                req_cl_ord_id,
                target: OrderRef::Key(key),
                ts: Timestamp(ts_send),
            },
            &mut buf,
        )
        .expect("send cancel");
    let _ = reg
        .apply(
            ClientInput::OnCanceled {
                target: OrderRef::Key(key),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                reported_cum: None,
                reported_leaves: None,
                reported_avg_px: None,
                ts: Timestamp(ts_ack),
            },
            &mut buf,
        )
        .expect("on canceled");
}

fn venue_cancel(reg: &mut ClientRegistry, key: OrderKey, ts: u64) {
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];
    let _ = reg
        .apply(
            ClientInput::OnCanceled {
                target: OrderRef::Key(key),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                reported_cum: None,
                reported_leaves: None,
                reported_avg_px: None,
                ts: Timestamp(ts),
            },
            &mut buf,
        )
        .expect("venue cancel");
}

fn step(
    orch: &mut ContingentOrchestrator,
    reg: &ClientRegistry,
    key: OrderKey,
    ts: u64,
) -> StepOutput {
    let view = reg.get_order(key).expect("view");
    orch.on_order_update(key, &view, Timestamp(ts))
        .expect("on_order_update")
}

fn find_cancel_id(actions: &[ContingentAction], role: LegRole) -> Option<ClOrdId> {
    actions.iter().find_map(|a| match a {
        ContingentAction::CancelOrder {
            role: r,
            req_cl_ord_id,
            ..
        } if *r == role => Some(*req_cl_ord_id),
        _ => None,
    })
}

// ============================================================================
// Item 1: DualFillAnomaly cancels keep follow-up & later fills are reported
// ============================================================================

#[test]
fn issue_160_1_dual_fill_cancels_follow_up_and_report_later_fills_bracket_exit() {
    let mut reg = new_reg();
    let mut orch = ContingentOrchestrator::with_config(OrchestratorConfig {
        id_prefix: String::from("c160-1a"),
        next_group_id: Some(1),
        next_cancel_seq: Some(1),
        max_cancel_retries: 1,
    })
    .expect("orch");

    let e = send_and_ack(
        &mut reg,
        &limit_spec("E1", Side::Buy, 30, 10_000),
        "VE1",
        1,
        2,
    );
    let g = orch
        .register_bracket(
            e,
            limit_spec("TP1", Side::Sell, 30, 10_500),
            limit_spec("SL1", Side::Sell, 27, 9_500),
            TriggerPolicy::OnFullFill,
            OcoCancelPolicy::OnFirstFill,
        )
        .expect("register");

    fill(&mut reg, e, "FE1", 30, 10_000, 3);
    let trig = step(&mut orch, &reg, e, 3);
    let tp_spec = match &trig.actions[0] {
        ContingentAction::SubmitOrder { spec, .. } => **spec,
        other => panic!("expected TP submit, got {other:?}"),
    };
    let sl_spec = match &trig.actions[1] {
        ContingentAction::SubmitOrder { spec, .. } => **spec,
        other => panic!("expected SL submit, got {other:?}"),
    };
    let tp = send_and_ack(&mut reg, &tp_spec, "VTP1", 4, 5);
    let sl = send_and_ack(&mut reg, &sl_spec, "VSL1", 6, 7);
    orch.bind_triggered_leg(g, LegRole::TakeProfit, tp)
        .expect("bind tp");
    orch.bind_triggered_leg(g, LegRole::StopLoss, sl)
        .expect("bind sl");

    // SL fills 2 -> CancelOrder(TP).
    fill(&mut reg, sl, "FSL1", 2, 9_500, 8);
    let _ = step(&mut orch, &reg, sl, 8);

    // TP fills 30 -> DualFillAnomaly + CancelOrder(SL).
    fill(&mut reg, tp, "FTP1", 30, 10_500, 9);
    let df = step(&mut orch, &reg, tp, 9);
    assert_eq!(
        orch.get_group(g).expect("g").status,
        GroupStatus::DualFillAnomaly
    );
    assert!(
        df.events
            .iter()
            .any(|ev| matches!(ev, ContingentEvent::DualFillAnomaly { .. }))
    );
    let sl_cxl_1 = find_cancel_id(&df.actions, LegRole::StopLoss).expect("SL cancel 1");

    // Purge must be rejected while SL is still working and requires cancel cleanup (#160).
    assert_eq!(
        orch.purge_terminal_group(g),
        Err(ContingentError::GroupNotTerminal(g))
    );

    // First SL cancel rejected via on_order_update (PendingCancel -> CancelReject) ->
    // CancelRejected + retry CancelOrder(SL).
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];
    let _ = reg
        .apply(
            ClientInput::SendCancel {
                req_cl_ord_id: sl_cxl_1,
                target: OrderRef::Key(sl),
                ts: Timestamp(10),
            },
            &mut buf,
        )
        .expect("send cancel");
    let _ = step(&mut orch, &reg, sl, 10);
    let _ = reg
        .apply(
            ClientInput::OnCancelReject {
                target: OrderRef::Key(sl),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                req_cl_ord_id: sl_cxl_1,
                response_to: CxlRejResponseTo::Cancel,
                reason: CxlRejReason::TooLateToCancel,
                venue_code: 0,
                reported_status: None,
                ts: Timestamp(11),
            },
            &mut buf,
        )
        .expect("cancel reject");
    let rej1 = step(&mut orch, &reg, sl, 11);
    assert!(
        rej1.events.iter().any(|ev| matches!(
            ev,
            ContingentEvent::CancelRejected {
                role: LegRole::StopLoss,
                ..
            }
        )),
        "expected CancelRejected on DualFillAnomaly cancel: {:?}",
        rej1.events
    );
    assert!(
        find_cancel_id(&rej1.actions, LegRole::StopLoss).is_some(),
        "expected retry CancelOrder(SL): {:?}",
        rej1.actions
    );

    // Second SL cancel rejected via explicit on_cancel_rejected -> CancelFailed(SL).
    let rej2 = orch
        .on_cancel_rejected(sl, Timestamp(12))
        .expect("on_cancel_rejected");
    assert!(
        rej2.events.iter().any(|ev| matches!(
            ev,
            ContingentEvent::CancelFailed {
                role: LegRole::StopLoss,
                attempts: 2,
                ..
            }
        )),
        "expected CancelFailed(SL): {:?}",
        rej2.events
    );

    // SL fills 25 more -> must be reported (not silently dropped)!
    fill(&mut reg, sl, "FSL2", 25, 9_500, 13);
    let late = step(&mut orch, &reg, sl, 13);
    assert!(
        late.events.iter().any(|ev| matches!(
            ev,
            ContingentEvent::DualFillAnomaly {
                group_id,
                leg_a,
                leg_b,
            } if *group_id == g && *leg_a == tp && *leg_b == sl
        )),
        "expected DualFillAnomaly on post-terminal SL fill: {:?}",
        late.events
    );

    // Once SL is terminal (Filled 27/27), all bound legs are closed and purge succeeds.
    assert_eq!(orch.purge_terminal_group(g), Ok(()));
    assert_eq!(orch.active_group_count(), 0);
}

#[test]
fn issue_160_1_dual_fill_entry_remainder_cancel_reject_and_later_fill_reported() {
    let mut reg = new_reg();
    let mut orch = ContingentOrchestrator::with_config(OrchestratorConfig {
        id_prefix: String::from("c160-1b"),
        next_group_id: Some(1),
        next_cancel_seq: Some(1),
        max_cancel_retries: 0,
    })
    .expect("orch");

    let e = send_and_ack(
        &mut reg,
        &limit_spec("E1B", Side::Buy, 30, 10_000),
        "VE1B",
        1,
        2,
    );
    let g = orch
        .register_bracket(
            e,
            limit_spec("TP1B", Side::Sell, 30, 10_500),
            limit_spec("SL1B", Side::Sell, 30, 9_500),
            TriggerPolicy::OnFirstFill,
            OcoCancelPolicy::OnFirstFill,
        )
        .expect("register");

    fill(&mut reg, e, "FE1B-1", 10, 10_000, 3);
    let trig = step(&mut orch, &reg, e, 3);
    let tp_spec = match &trig.actions[0] {
        ContingentAction::SubmitOrder { spec, .. } => **spec,
        other => panic!("expected TP submit, got {other:?}"),
    };
    let sl_spec = match &trig.actions[1] {
        ContingentAction::SubmitOrder { spec, .. } => **spec,
        other => panic!("expected SL submit, got {other:?}"),
    };
    let tp = send_and_ack(&mut reg, &tp_spec, "VTP1B", 4, 5);
    let sl = send_and_ack(&mut reg, &sl_spec, "VSL1B", 6, 7);
    orch.bind_triggered_leg(g, LegRole::TakeProfit, tp)
        .expect("bind tp");
    orch.bind_triggered_leg(g, LegRole::StopLoss, sl)
        .expect("bind sl");

    // SL fills 4, TP fills 3 -> DualFillAnomaly + CancelOrder(Entry) + CancelOrder(SL).
    fill(&mut reg, sl, "FSL1B", 4, 9_500, 8);
    let _ = step(&mut orch, &reg, sl, 8);
    fill(&mut reg, tp, "FTP1B", 3, 10_500, 9);
    let df = step(&mut orch, &reg, tp, 9);
    assert_eq!(
        orch.get_group(g).expect("g").status,
        GroupStatus::DualFillAnomaly
    );
    assert!(find_cancel_id(&df.actions, LegRole::Entry).is_some());
    assert!(find_cancel_id(&df.actions, LegRole::StopLoss).is_some());

    // Entry cancel rejected -> CancelFailed(Entry).
    let rej = orch
        .on_cancel_rejected(e, Timestamp(10))
        .expect("entry cancel reject");
    assert!(rej.events.iter().any(|ev| matches!(
        ev,
        ContingentEvent::CancelFailed {
            role: LegRole::Entry,
            ..
        }
    )));

    // Entry fills 20 more -> UnprotectedPosition(executed_qty = 30) reported!
    fill(&mut reg, e, "FE1B-2", 20, 10_000, 11);
    let late = step(&mut orch, &reg, e, 11);
    assert!(
        late.events.iter().any(|ev| matches!(
            ev,
            ContingentEvent::UnprotectedPosition {
                group_id,
                entry_key,
                executed_qty,
            } if *group_id == g && *entry_key == e && *executed_qty == Qty::try_new(30, 0).unwrap()
        )),
        "expected UnprotectedPosition(30) on post-DualFillAnomaly entry fill: {:?}",
        late.events
    );
}

// ============================================================================
// Item 2: Over-execution by a filled exit after entry bust to zero
// ============================================================================

#[test]
fn issue_160_2_filled_exit_over_execution_after_entry_bust_to_zero_reports_unprotected() {
    // 2a: Entry busted to zero first, then SL fills 10/10, then TP cancel fails.
    {
        let mut reg = new_reg();
        let mut orch = ContingentOrchestrator::with_config(OrchestratorConfig {
            id_prefix: String::from("c160-2a"),
            next_group_id: Some(1),
            next_cancel_seq: Some(1),
            max_cancel_retries: 0,
        })
        .expect("orch");

        let e = send_and_ack(
            &mut reg,
            &limit_spec("E2A", Side::Buy, 10, 10_000),
            "VE2A",
            1,
            2,
        );
        let g = orch
            .register_bracket(
                e,
                limit_spec("TP2A", Side::Sell, 10, 10_500),
                limit_spec("SL2A", Side::Sell, 10, 9_500),
                TriggerPolicy::OnFullFill,
                OcoCancelPolicy::OnFullFill,
            )
            .expect("register");

        fill(&mut reg, e, "FE2A", 10, 10_000, 3);
        let trig = step(&mut orch, &reg, e, 3);
        let tp_spec = match &trig.actions[0] {
            ContingentAction::SubmitOrder { spec, .. } => **spec,
            other => panic!("expected TP submit, got {other:?}"),
        };
        let sl_spec = match &trig.actions[1] {
            ContingentAction::SubmitOrder { spec, .. } => **spec,
            other => panic!("expected SL submit, got {other:?}"),
        };
        let tp = send_and_ack(&mut reg, &tp_spec, "VTP2A", 4, 5);
        let sl = send_and_ack(&mut reg, &sl_spec, "VSL2A", 6, 7);
        orch.bind_triggered_leg(g, LegRole::TakeProfit, tp)
            .expect("bind tp");
        orch.bind_triggered_leg(g, LegRole::StopLoss, sl)
            .expect("bind sl");

        // Entry busted to 0 -> CancelOrder(TP), CancelOrder(SL).
        bust(&mut reg, e, "FE2A-BUST", "FE2A", 8);
        let b = step(&mut orch, &reg, e, 8);
        assert!(find_cancel_id(&b.actions, LegRole::TakeProfit).is_some());
        assert!(find_cancel_id(&b.actions, LegRole::StopLoss).is_some());

        // SL fills 10/10 -> must emit UnprotectedPosition(0)!
        fill(&mut reg, sl, "FSL2A", 10, 9_500, 9);
        let sl_step = step(&mut orch, &reg, sl, 9);
        assert!(
            sl_step.events.iter().any(|ev| matches!(
                ev,
                ContingentEvent::UnprotectedPosition {
                    group_id,
                    entry_key,
                    executed_qty,
                } if *group_id == g && *entry_key == e && executed_qty.mantissa() == 0
            )),
            "2a: expected UnprotectedPosition(0) when SL fills 10/10 after entry bust: {:?}",
            sl_step.events
        );

        // TP cancel fails -> CancelFailed(TP).
        let rej = orch
            .on_cancel_rejected(tp, Timestamp(10))
            .expect("tp reject");
        assert!(rej.events.iter().any(|ev| matches!(
            ev,
            ContingentEvent::CancelFailed {
                role: LegRole::TakeProfit,
                ..
            }
        )));
    }

    // 2b: SL fills 10/10 first (CancelingSibling), then entry busted to zero, then TP cancel fails.
    {
        let mut reg = new_reg();
        let mut orch = ContingentOrchestrator::with_config(OrchestratorConfig {
            id_prefix: String::from("c160-2b"),
            next_group_id: Some(1),
            next_cancel_seq: Some(1),
            max_cancel_retries: 0,
        })
        .expect("orch");

        let e = send_and_ack(
            &mut reg,
            &limit_spec("E2B", Side::Buy, 10, 10_000),
            "VE2B",
            1,
            2,
        );
        let g = orch
            .register_bracket(
                e,
                limit_spec("TP2B", Side::Sell, 10, 10_500),
                limit_spec("SL2B", Side::Sell, 10, 9_500),
                TriggerPolicy::OnFullFill,
                OcoCancelPolicy::OnFullFill,
            )
            .expect("register");

        fill(&mut reg, e, "FE2B", 10, 10_000, 3);
        let trig = step(&mut orch, &reg, e, 3);
        let tp_spec = match &trig.actions[0] {
            ContingentAction::SubmitOrder { spec, .. } => **spec,
            other => panic!("expected TP submit, got {other:?}"),
        };
        let sl_spec = match &trig.actions[1] {
            ContingentAction::SubmitOrder { spec, .. } => **spec,
            other => panic!("expected SL submit, got {other:?}"),
        };
        let tp = send_and_ack(&mut reg, &tp_spec, "VTP2B", 4, 5);
        let sl = send_and_ack(&mut reg, &sl_spec, "VSL2B", 6, 7);
        orch.bind_triggered_leg(g, LegRole::TakeProfit, tp)
            .expect("bind tp");
        orch.bind_triggered_leg(g, LegRole::StopLoss, sl)
            .expect("bind sl");

        // SL fills 10/10 -> CancelOrder(TP), CancelingSibling.
        fill(&mut reg, sl, "FSL2B", 10, 9_500, 8);
        let sl_step = step(&mut orch, &reg, sl, 8);
        assert!(find_cancel_id(&sl_step.actions, LegRole::TakeProfit).is_some());

        // Entry busted to 0 -> must emit UnprotectedPosition(0)!
        bust(&mut reg, e, "FE2B-BUST", "FE2B", 9);
        let b = step(&mut orch, &reg, e, 9);
        assert!(
            b.events.iter().any(|ev| matches!(
                ev,
                ContingentEvent::UnprotectedPosition {
                    group_id,
                    entry_key,
                    executed_qty,
                } if *group_id == g && *entry_key == e && executed_qty.mantissa() == 0
            )),
            "2b: expected UnprotectedPosition(0) when entry busted after SL filled 10/10: {:?}",
            b.events
        );

        let rej = orch
            .on_cancel_rejected(tp, Timestamp(10))
            .expect("tp reject");
        assert!(rej.events.iter().any(|ev| matches!(
            ev,
            ContingentEvent::CancelFailed {
                role: LegRole::TakeProfit,
                ..
            }
        )));
    }
}

// ============================================================================
// Item 3: Suppress interim UnprotectedPosition for Degraded & non-terminal entry
// ============================================================================

#[test]
fn issue_160_3_suppresses_interim_unprotected_for_degraded_and_working_entry() {
    // 3a: Degraded group (venue cancels TP after partial fill 9, SL filled 2, entry 10).
    {
        let mut reg = new_reg();
        let mut orch = ContingentOrchestrator::new();
        let e = send_and_ack(
            &mut reg,
            &limit_spec("E3A", Side::Buy, 10, 10_000),
            "VE3A",
            1,
            2,
        );
        let g = orch
            .register_bracket(
                e,
                limit_spec("TP3A", Side::Sell, 10, 10_500),
                limit_spec("SL3A", Side::Sell, 10, 9_500),
                TriggerPolicy::OnFullFill,
                OcoCancelPolicy::OnFullFill,
            )
            .expect("register");

        fill(&mut reg, e, "FE3A", 10, 10_000, 3);
        let trig = step(&mut orch, &reg, e, 3);
        let tp_spec = match &trig.actions[0] {
            ContingentAction::SubmitOrder { spec, .. } => **spec,
            other => panic!("expected TP submit, got {other:?}"),
        };
        let sl_spec = match &trig.actions[1] {
            ContingentAction::SubmitOrder { spec, .. } => **spec,
            other => panic!("expected SL submit, got {other:?}"),
        };
        let tp = send_and_ack(&mut reg, &tp_spec, "VTP3A", 4, 5);
        let sl = send_and_ack(&mut reg, &sl_spec, "VSL3A", 6, 7);
        orch.bind_triggered_leg(g, LegRole::TakeProfit, tp)
            .expect("bind tp");
        orch.bind_triggered_leg(g, LegRole::StopLoss, sl)
            .expect("bind sl");

        fill(&mut reg, sl, "FSL3A", 2, 9_500, 8);
        let _ = step(&mut orch, &reg, sl, 8);
        fill(&mut reg, tp, "FTP3A", 9, 10_500, 9);
        venue_cancel(&mut reg, tp, 10);
        let deg = step(&mut orch, &reg, tp, 10);

        assert!(deg.events.iter().any(|ev| matches!(
            ev,
            ContingentEvent::ProtectiveLegClosed {
                role: LegRole::TakeProfit,
                ..
            }
        )));
        assert!(
            !deg.events
                .iter()
                .any(|ev| matches!(ev, ContingentEvent::UnprotectedPosition { .. })),
            "3a: must NOT emit interim UnprotectedPosition on Degraded pending dual fill: {:?}",
            deg.events
        );
        let sl_cxl = find_cancel_id(&deg.actions, LegRole::StopLoss).expect("CancelOrder(SL)");

        cancel_ack(&mut reg, sl, sl_cxl, 11, 12);
        let done = step(&mut orch, &reg, sl, 12);
        assert_eq!(
            orch.get_group(g).expect("g").status,
            GroupStatus::DualFillAnomaly
        );
        assert!(
            done.events
                .iter()
                .any(|ev| matches!(ev, ContingentEvent::DualFillAnomaly { .. }))
        );
    }

    // 3b: OnFirstFill entry still working (entry 10 with 3 filled, SL fills 1, TP fills 3/3).
    {
        let mut reg = new_reg();
        let mut orch = ContingentOrchestrator::new();
        let e = send_and_ack(
            &mut reg,
            &limit_spec("E3B", Side::Buy, 10, 10_000),
            "VE3B",
            1,
            2,
        );
        let g = orch
            .register_bracket(
                e,
                limit_spec("TP3B", Side::Sell, 10, 10_500),
                limit_spec("SL3B", Side::Sell, 10, 9_500),
                TriggerPolicy::OnFirstFill,
                OcoCancelPolicy::OnFullFill,
            )
            .expect("register");

        fill(&mut reg, e, "FE3B", 3, 10_000, 3);
        let trig = step(&mut orch, &reg, e, 3);
        let tp_spec = match &trig.actions[0] {
            ContingentAction::SubmitOrder { spec, .. } => **spec,
            other => panic!("expected TP submit, got {other:?}"),
        };
        let sl_spec = match &trig.actions[1] {
            ContingentAction::SubmitOrder { spec, .. } => **spec,
            other => panic!("expected SL submit, got {other:?}"),
        };
        let tp = send_and_ack(&mut reg, &tp_spec, "VTP3B", 4, 5);
        let sl = send_and_ack(&mut reg, &sl_spec, "VSL3B", 6, 7);
        orch.bind_triggered_leg(g, LegRole::TakeProfit, tp)
            .expect("bind tp");
        orch.bind_triggered_leg(g, LegRole::StopLoss, sl)
            .expect("bind sl");

        fill(&mut reg, sl, "FSL3B-1", 1, 9_500, 8);
        let _ = step(&mut orch, &reg, sl, 8);

        fill(&mut reg, tp, "FTP3B", 3, 10_500, 9);
        let tp_step = step(&mut orch, &reg, tp, 9);
        assert!(find_cancel_id(&tp_step.actions, LegRole::StopLoss).is_some());
        assert!(
            !tp_step
                .events
                .iter()
                .any(|ev| matches!(ev, ContingentEvent::UnprotectedPosition { .. })),
            "3b: must NOT emit interim UnprotectedPosition while entry still working: {:?}",
            tp_step.events
        );

        fill(&mut reg, sl, "FSL3B-2", 2, 9_500, 10);
        let sl_step = step(&mut orch, &reg, sl, 10);
        assert_eq!(
            orch.get_group(g).expect("g").status,
            GroupStatus::DualFillAnomaly
        );
        assert!(find_cancel_id(&sl_step.actions, LegRole::Entry).is_some());
        assert!(
            sl_step
                .events
                .iter()
                .any(|ev| matches!(ev, ContingentEvent::DualFillAnomaly { .. }))
        );
    }

    // 3c: Same configuration ending in GroupCompleted (entry 20, filled 15 -> 20, TP 5, SL 15).
    {
        let mut reg = new_reg();
        let mut orch = ContingentOrchestrator::new();
        let e = send_and_ack(
            &mut reg,
            &limit_spec("E3C", Side::Buy, 20, 10_000),
            "VE3C",
            1,
            2,
        );
        let g = orch
            .register_bracket(
                e,
                limit_spec("TP3C", Side::Sell, 20, 10_500),
                limit_spec("SL3C", Side::Sell, 20, 9_500),
                TriggerPolicy::OnFirstFill,
                OcoCancelPolicy::OnFullFill,
            )
            .expect("register");

        fill(&mut reg, e, "FE3C-1", 15, 10_000, 3);
        let trig = step(&mut orch, &reg, e, 3);
        let tp_spec = match &trig.actions[0] {
            ContingentAction::SubmitOrder { spec, .. } => **spec,
            other => panic!("expected TP submit, got {other:?}"),
        };
        let sl_spec = match &trig.actions[1] {
            ContingentAction::SubmitOrder { spec, .. } => **spec,
            other => panic!("expected SL submit, got {other:?}"),
        };
        let tp = send_and_ack(&mut reg, &tp_spec, "VTP3C", 4, 5);
        let sl = send_and_ack(&mut reg, &sl_spec, "VSL3C", 6, 7);
        orch.bind_triggered_leg(g, LegRole::TakeProfit, tp)
            .expect("bind tp");
        orch.bind_triggered_leg(g, LegRole::StopLoss, sl)
            .expect("bind sl");

        fill(&mut reg, tp, "FTP3C", 5, 10_500, 8);
        let _ = step(&mut orch, &reg, tp, 8);
        fill(&mut reg, sl, "FSL3C", 15, 9_500, 9);
        let sl_step = step(&mut orch, &reg, sl, 9);
        let tp_cxl =
            find_cancel_id(&sl_step.actions, LegRole::TakeProfit).expect("CancelOrder(TP)");
        assert!(
            !sl_step
                .events
                .iter()
                .any(|ev| matches!(ev, ContingentEvent::UnprotectedPosition { .. })),
            "3c: must NOT emit interim UnprotectedPosition before GroupCompleted: {:?}",
            sl_step.events
        );

        fill(&mut reg, e, "FE3C-2", 5, 10_000, 10);
        let _ = step(&mut orch, &reg, e, 10);
        cancel_ack(&mut reg, tp, tp_cxl, 11, 12);
        let done = step(&mut orch, &reg, tp, 12);
        assert_eq!(orch.get_group(g).expect("g").status, GroupStatus::Completed);
        assert!(
            done.events
                .iter()
                .any(|ev| matches!(ev, ContingentEvent::GroupCompleted { .. }))
        );
    }
}

// ============================================================================
// Item 4: Leg whose earlier cancel reached CancelFailed is canceled again on DualFillAnomaly
// ============================================================================

#[test]
fn issue_160_4_dual_fill_reemits_cancel_for_leg_after_prior_cancel_failed() {
    let mut reg = new_reg();
    let mut orch = ContingentOrchestrator::with_config(OrchestratorConfig {
        id_prefix: String::from("c160-4"),
        next_group_id: Some(1),
        next_cancel_seq: Some(1),
        max_cancel_retries: 0,
    })
    .expect("orch");

    let e = send_and_ack(
        &mut reg,
        &limit_spec("E4", Side::Buy, 30, 10_000),
        "VE4",
        1,
        2,
    );
    let g = orch
        .register_bracket(
            e,
            limit_spec("TP4", Side::Sell, 30, 10_500),
            limit_spec("SL4", Side::Sell, 30, 9_500),
            TriggerPolicy::OnFullFill,
            OcoCancelPolicy::OnFullFill,
        )
        .expect("register");

    fill(&mut reg, e, "FE4", 30, 10_000, 3);
    let trig = step(&mut orch, &reg, e, 3);
    let tp_spec = match &trig.actions[0] {
        ContingentAction::SubmitOrder { spec, .. } => **spec,
        other => panic!("expected TP submit, got {other:?}"),
    };
    let sl_spec = match &trig.actions[1] {
        ContingentAction::SubmitOrder { spec, .. } => **spec,
        other => panic!("expected SL submit, got {other:?}"),
    };
    let tp = send_and_ack(&mut reg, &tp_spec, "VTP4", 4, 5);
    let sl = send_and_ack(&mut reg, &sl_spec, "VSL4", 6, 7);
    orch.bind_triggered_leg(g, LegRole::TakeProfit, tp)
        .expect("bind tp");
    orch.bind_triggered_leg(g, LegRole::StopLoss, sl)
        .expect("bind sl");

    // TP fills 30 -> CancelOrder(SL).
    fill(&mut reg, tp, "FTP4", 30, 10_500, 8);
    let tp_step = step(&mut orch, &reg, tp, 8);
    assert!(find_cancel_id(&tp_step.actions, LegRole::StopLoss).is_some());

    // SL cancel rejected -> CancelFailed(SL).
    let rej = orch
        .on_cancel_rejected(sl, Timestamp(9))
        .expect("sl reject");
    assert!(rej.events.iter().any(|ev| matches!(
        ev,
        ContingentEvent::CancelFailed {
            role: LegRole::StopLoss,
            ..
        }
    )));

    // SL fills 5 -> DualFillAnomaly MUST ask again to cancel SL (25 still working)!
    fill(&mut reg, sl, "FSL4", 5, 9_500, 10);
    let df = step(&mut orch, &reg, sl, 10);
    assert_eq!(
        orch.get_group(g).expect("g").status,
        GroupStatus::DualFillAnomaly
    );
    assert!(
        df.events
            .iter()
            .any(|ev| matches!(ev, ContingentEvent::DualFillAnomaly { .. }))
    );
    assert!(
        find_cancel_id(&df.actions, LegRole::StopLoss).is_some(),
        "expected fresh CancelOrder(StopLoss) on DualFillAnomaly after prior CancelFailed: {:?}",
        df.actions
    );
}

#[test]
fn issue_160_3_working_entry_cancel_failed_with_terminal_over_executed_exits_reports_unprotected() {
    let mut reg = new_reg();
    let mut orch = ContingentOrchestrator::with_config(OrchestratorConfig {
        id_prefix: String::from("c160-3d"),
        next_group_id: Some(1),
        next_cancel_seq: Some(1),
        max_cancel_retries: 0,
    })
    .expect("orch");

    let e = send_and_ack(
        &mut reg,
        &limit_spec("E3D", Side::Buy, 20, 10_000),
        "VE3D",
        1,
        2,
    );
    let g = orch
        .register_bracket(
            e,
            limit_spec("TP3D", Side::Sell, 20, 10_500),
            limit_spec("SL3D", Side::Sell, 20, 9_500),
            TriggerPolicy::OnFirstFill,
            OcoCancelPolicy::OnFullFill,
        )
        .expect("register");

    fill(&mut reg, e, "FE3D", 15, 10_000, 3);
    let trig = step(&mut orch, &reg, e, 3);
    let tp_spec = match &trig.actions[0] {
        ContingentAction::SubmitOrder { spec, .. } => **spec,
        other => panic!("expected TP submit, got {other:?}"),
    };
    let sl_spec = match &trig.actions[1] {
        ContingentAction::SubmitOrder { spec, .. } => **spec,
        other => panic!("expected SL submit, got {other:?}"),
    };
    let tp = send_and_ack(&mut reg, &tp_spec, "VTP3D", 4, 5);
    let sl = send_and_ack(&mut reg, &sl_spec, "VSL3D", 6, 7);
    orch.bind_triggered_leg(g, LegRole::TakeProfit, tp)
        .expect("bind tp");
    orch.bind_triggered_leg(g, LegRole::StopLoss, sl)
        .expect("bind sl");

    // TP fills 5 and is canceled by venue; SL fills 15/15 -> both exits terminal (20 > entry 15),
    // orchestrator emits CancelOrder(Entry).
    fill(&mut reg, tp, "FTP3D", 5, 10_500, 8);
    venue_cancel(&mut reg, tp, 9);
    let _ = step(&mut orch, &reg, tp, 9);
    fill(&mut reg, sl, "FSL3D", 15, 9_500, 10);
    let sl_step = step(&mut orch, &reg, sl, 10);
    assert!(find_cancel_id(&sl_step.actions, LegRole::Entry).is_some());

    // Entry cancel fails -> must report CancelFailed(Entry) AND UnprotectedPosition(15)!
    let rej = orch
        .on_cancel_rejected(e, Timestamp(11))
        .expect("entry reject");
    assert!(rej.events.iter().any(|ev| matches!(
        ev,
        ContingentEvent::CancelFailed {
            role: LegRole::Entry,
            ..
        }
    )));
    assert!(
        rej.events.iter().any(|ev| matches!(
            ev,
            ContingentEvent::UnprotectedPosition {
                group_id,
                entry_key,
                executed_qty,
            } if *group_id == g && *entry_key == e && *executed_qty == Qty::try_new(15, 0).unwrap()
        )),
        "expected UnprotectedPosition(15) when entry cancel fails with terminal over-executed exits: {:?}",
        rej.events
    );
}

#[test]
fn issue_160_1_dual_fill_reopened_leg_after_bust_emits_cancel_and_allows_purge_once_closed() {
    let mut reg = new_reg();
    let mut orch = ContingentOrchestrator::new();

    let a = send_and_ack(
        &mut reg,
        &limit_spec("OCO-A", Side::Sell, 10, 10_500),
        "VA",
        1,
        2,
    );
    let b = send_and_ack(
        &mut reg,
        &limit_spec("OCO-B", Side::Sell, 10, 9_500),
        "VB",
        3,
        4,
    );
    let g = orch
        .register_oco(a, b, OcoCancelPolicy::OnFirstFill)
        .expect("register oco");

    fill(&mut reg, a, "FA1", 10, 10_500, 5);
    let _ = step(&mut orch, &reg, a, 5);
    fill(&mut reg, b, "FB1", 10, 9_500, 6);
    let df = step(&mut orch, &reg, b, 6);
    assert_eq!(
        orch.get_group(g).expect("g").status,
        GroupStatus::DualFillAnomaly
    );
    assert!(
        df.events
            .iter()
            .any(|ev| matches!(ev, ContingentEvent::DualFillAnomaly { .. }))
    );

    // Bust A's fill -> A reopens while group is DualFillAnomaly -> must emit CancelOrder(OcoA)
    // and keep purge rejected until A closes.
    bust(&mut reg, a, "FA1-BUST", "FA1", 7);
    let reopened = step(&mut orch, &reg, a, 7);
    let a_cxl = find_cancel_id(&reopened.actions, LegRole::OcoA).expect("CancelOrder(OcoA)");
    assert_eq!(
        orch.purge_terminal_group(g),
        Err(ContingentError::GroupNotTerminal(g))
    );

    cancel_ack(&mut reg, a, a_cxl, 8, 9);
    let _ = step(&mut orch, &reg, a, 9);
    assert_eq!(orch.purge_terminal_group(g), Ok(()));
}
