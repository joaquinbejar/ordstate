//! End-to-end integration tests for `ordstate-contingent` driven by
//! `ordstate_core::ClientRegistry` and `ordstate_core::VenueRegistry`.

use ordstate_contingent::{
    ChildOrderSpec, ContingentAction, ContingentError, ContingentEvent, ContingentOrchestrator,
    GroupStatus, LegRole, OcoCancelPolicy, OrchestratorConfig, StepOutput, TriggerPolicy,
};
use ordstate_core::prelude::*;

fn cl(s: &str) -> ClOrdId {
    ClOrdId::try_new(s.as_bytes()).expect("valid cl_ord_id")
}

fn inst(s: &str) -> InstrumentId {
    InstrumentId::try_new(s.as_bytes()).expect("valid instrument_id")
}

fn exec(s: &str) -> ExecId {
    ExecId::try_new(s.as_bytes()).expect("valid exec_id")
}

fn ven(s: &str) -> VenueOrderId {
    VenueOrderId::try_new(s.as_bytes()).expect("valid venue_order_id")
}

fn px(raw: i64) -> Price {
    Price::try_new(raw, 2).expect("valid price")
}

fn nz_qty(raw: i64) -> NonZeroQty {
    NonZeroQty::try_new(raw, 0).expect("valid non-zero qty")
}

fn limit_spec(cl_id: &str, side: Side, qty: i64, limit: i64) -> ChildOrderSpec {
    ChildOrderSpec {
        cl_ord_id: cl(cl_id),
        instrument_id: inst("AAPL"),
        side,
        ord_type: OrdType::Limit,
        tif: TimeInForce::Gtc,
        term_price_scale: 2,
        term_qty_scale: 0,
        qty: nz_qty(qty),
        limit_px: Some(px(limit)),
        stop_px: None,
        expire_at: None,
        exec_inst: ExecInstFlags::NONE,
        display_qty: None,
        min_qty: None,
        price_spec: PriceSpec::None,
        user_data: UserData(0),
    }
}

fn stop_spec(cl_id: &str, side: Side, qty: i64, stop: i64) -> ChildOrderSpec {
    ChildOrderSpec {
        cl_ord_id: cl(cl_id),
        instrument_id: inst("AAPL"),
        side,
        ord_type: OrdType::Stop,
        tif: TimeInForce::Gtc,
        term_price_scale: 2,
        term_qty_scale: 0,
        qty: nz_qty(qty),
        limit_px: None,
        stop_px: Some(px(stop)),
        expire_at: None,
        exec_inst: ExecInstFlags::NONE,
        display_qty: None,
        min_qty: None,
        price_spec: PriceSpec::None,
        user_data: UserData(0),
    }
}

fn step_client(
    orch: &mut ContingentOrchestrator,
    reg: &ClientRegistry,
    key: OrderKey,
    ts: u64,
) -> StepOutput {
    let view = reg.get_order(key).expect("client order view");
    orch.on_order_update(key, &view, Timestamp(ts))
        .expect("on_order_update")
}

fn step_venue(
    orch: &mut ContingentOrchestrator,
    reg: &VenueRegistry,
    key: OrderKey,
    ts: u64,
) -> StepOutput {
    let view = reg.get_order(key).expect("venue order view");
    orch.on_order_update(key, &view, Timestamp(ts))
        .expect("on_order_update")
}

/// Helper: submits a `ChildOrderSpec` into `ClientRegistry` and immediately acks it.
fn client_send_and_ack(
    reg: &mut ClientRegistry,
    spec: &ChildOrderSpec,
    venue_id: &str,
    ts_send: u64,
    ts_ack: u64,
) -> OrderKey {
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];
    let res = reg
        .apply(
            ClientInput::SendNew {
                cl_ord_id: spec.cl_ord_id,
                instrument_id: spec.instrument_id,
                side: spec.side,
                ord_type: spec.ord_type,
                tif: spec.tif,
                term_price_scale: spec.term_price_scale,
                term_qty_scale: spec.term_qty_scale,
                qty: spec.qty,
                limit_px: spec.limit_px,
                stop_px: spec.stop_px,
                expire_at: spec.expire_at,
                exec_inst: spec.exec_inst,
                display_qty: spec.display_qty,
                min_qty: spec.min_qty,
                price_spec: spec.price_spec,
                user_data: spec.user_data,
                ts: Timestamp(ts_send),
            },
            &mut buf,
        )
        .expect("send new");
    let key = res.key.expect("order key");
    let _ = reg
        .apply(
            ClientInput::OnAckNew {
                target: OrderRef::Key(key),
                cl_ord_id: None,
                venue_order_id: Some(ven(venue_id)),
                obs_boundary: None,
                ts: Timestamp(ts_ack),
            },
            &mut buf,
        )
        .expect("ack new");
    key
}

fn client_fill(
    reg: &mut ClientRegistry,
    key: OrderKey,
    exec_id: &str,
    last_qty: i64,
    last_px: i64,
    ts: u64,
) {
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];
    let _ = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(key),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                exec_id: exec(exec_id),
                last_qty: nz_qty(last_qty),
                last_px: px(last_px),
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
        .expect("client fill");
}

fn client_send_and_ack_cancel(
    reg: &mut ClientRegistry,
    key: OrderKey,
    req_cl_ord_id: ClOrdId,
    ts_req: u64,
    ts_ack: u64,
) {
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];
    let _ = reg
        .apply(
            ClientInput::SendCancel {
                req_cl_ord_id,
                target: OrderRef::Key(key),
                ts: Timestamp(ts_req),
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
                reported_leaves: Some(Qty::ZERO),
                reported_avg_px: None,
                ts: Timestamp(ts_ack),
            },
            &mut buf,
        )
        .expect("on canceled");
}

#[test]
fn oco_on_first_fill_cancels_sibling_and_completes() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(16, [0x11; 16])).expect("reg");
    let mut orch = ContingentOrchestrator::new();

    let key_a = client_send_and_ack(
        &mut reg,
        &limit_spec("TP-1", Side::Sell, 100, 10_500),
        "V-A",
        10,
        20,
    );
    let key_b = client_send_and_ack(
        &mut reg,
        &stop_spec("SL-1", Side::Sell, 100, 9_500),
        "V-B",
        11,
        21,
    );

    let gid = orch
        .register_oco(key_a, key_b, OcoCancelPolicy::OnFirstFill)
        .expect("register oco");
    assert_eq!(orch.get_group(gid).expect("g").status, GroupStatus::Active);

    // Partial fill on leg A triggers immediate sibling cancellation under OnFirstFill.
    client_fill(&mut reg, key_a, "EX-1", 40, 10_500, 30);
    let step1 = step_client(&mut orch, &reg, key_a, 30);

    assert_eq!(step1.actions.len(), 1);
    let req_cl_id = match &step1.actions[0] {
        ContingentAction::CancelOrder {
            group_id,
            role,
            order_key,
            req_cl_ord_id,
            ..
        } => {
            assert_eq!(*group_id, gid);
            assert_eq!(*role, LegRole::OcoB);
            assert_eq!(*order_key, key_b);
            *req_cl_ord_id
        }
        other => panic!("expected CancelOrder, got {other:?}"),
    };
    assert_eq!(
        orch.get_group(gid).expect("g").status,
        GroupStatus::CancelingSibling
    );

    // Complete fill on leg A: no duplicate cancel emitted.
    client_fill(&mut reg, key_a, "EX-2", 60, 10_500, 40);
    let step2 = step_client(&mut orch, &reg, key_a, 40);
    assert!(step2.actions.is_empty());
    assert!(step2.events.is_empty());

    // Execute sibling cancel and feed update to orchestrator.
    client_send_and_ack_cancel(&mut reg, key_b, req_cl_id, 45, 50);
    let step3 = step_client(&mut orch, &reg, key_b, 50);
    assert!(step3.actions.is_empty());
    assert_eq!(
        step3.events,
        vec![ContingentEvent::GroupCompleted { group_id: gid }]
    );
    assert_eq!(
        orch.get_group(gid).expect("g").status,
        GroupStatus::Completed
    );

    // Purge terminal group cleanly.
    orch.purge_terminal_group(gid).expect("purge");
    assert_eq!(orch.active_group_count(), 0);
    assert_eq!(orch.group_for_order(key_a), None);
    assert_eq!(orch.group_for_order(key_b), None);
}

#[test]
fn oco_on_full_fill_waits_for_full_fill_before_canceling_sibling() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(16, [0x22; 16])).expect("reg");
    let mut orch = ContingentOrchestrator::new();

    let key_a = client_send_and_ack(
        &mut reg,
        &limit_spec("A-1", Side::Sell, 100, 10_500),
        "V-A",
        10,
        20,
    );
    let key_b = client_send_and_ack(
        &mut reg,
        &stop_spec("B-1", Side::Sell, 100, 9_500),
        "V-B",
        11,
        21,
    );

    let gid = orch
        .register_oco(key_a, key_b, OcoCancelPolicy::OnFullFill)
        .expect("register oco");

    // Partial fill on A should NOT cancel B yet.
    client_fill(&mut reg, key_a, "EX-1", 50, 10_500, 30);
    let step1 = step_client(&mut orch, &reg, key_a, 30);
    assert!(step1.is_empty());
    assert_eq!(orch.get_group(gid).expect("g").status, GroupStatus::Active);

    // Remaining fill completes A and cancels B.
    client_fill(&mut reg, key_a, "EX-2", 50, 10_500, 40);
    let step2 = step_client(&mut orch, &reg, key_a, 40);
    assert_eq!(step2.actions.len(), 1);
    assert!(matches!(
        step2.actions[0],
        ContingentAction::CancelOrder {
            role: LegRole::OcoB,
            order_key,
            ..
        } if order_key == key_b
    ));
}

#[test]
fn oco_dual_fill_race_emits_anomaly_and_completes() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(16, [0x33; 16])).expect("reg");
    let mut orch = ContingentOrchestrator::new();

    let key_a = client_send_and_ack(
        &mut reg,
        &limit_spec("A-1", Side::Sell, 100, 10_500),
        "V-A",
        10,
        20,
    );
    let key_b = client_send_and_ack(
        &mut reg,
        &stop_spec("B-1", Side::Sell, 100, 9_500),
        "V-B",
        11,
        21,
    );

    let gid = orch
        .register_oco(key_a, key_b, OcoCancelPolicy::OnFirstFill)
        .expect("register oco");

    // Leg A fills fully -> orchestrator emits CancelOrder for leg B.
    client_fill(&mut reg, key_a, "EX-A", 100, 10_500, 30);
    let step1 = step_client(&mut orch, &reg, key_a, 30);
    assert_eq!(step1.actions.len(), 1);

    // Race: before cancel hits the exchange, leg B ALSO fills!
    client_fill(&mut reg, key_b, "EX-B", 100, 9_500, 31);
    let step2 = step_client(&mut orch, &reg, key_b, 31);

    assert_eq!(
        step2.events,
        vec![ContingentEvent::DualFillAnomaly {
            group_id: gid,
            leg_a: key_a,
            leg_b: key_b,
        }]
    );
    assert_eq!(
        orch.get_group(gid).expect("g").status,
        GroupStatus::DualFillAnomaly
    );
    // DualFillAnomaly is terminal and can be purged after risk intervention.
    orch.purge_terminal_group(gid).expect("purge anomaly");
    assert_eq!(orch.active_group_count(), 0);
}

#[test]
fn oto_triggers_child_on_full_fill_and_completes() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(16, [0x44; 16])).expect("reg");
    let mut orch = ContingentOrchestrator::new();

    let entry_key = client_send_and_ack(
        &mut reg,
        &limit_spec("ENT-1", Side::Buy, 100, 10_000),
        "V-E",
        10,
        20,
    );
    let child_spec = limit_spec("CHD-1", Side::Sell, 100, 10_500);

    let gid = orch
        .register_oto(entry_key, child_spec, TriggerPolicy::OnFullFill)
        .expect("register oto");
    assert_eq!(orch.get_group(gid).expect("g").status, GroupStatus::Armed);

    // Partial fill does not trigger under OnFullFill.
    client_fill(&mut reg, entry_key, "EX-1", 30, 10_000, 30);
    let step1 = step_client(&mut orch, &reg, entry_key, 30);
    assert!(step1.is_empty());
    assert_eq!(orch.get_group(gid).expect("g").status, GroupStatus::Armed);

    // Full fill triggers child submission.
    client_fill(&mut reg, entry_key, "EX-2", 70, 10_000, 40);
    let step2 = step_client(&mut orch, &reg, entry_key, 40);
    assert_eq!(
        step2.events,
        vec![ContingentEvent::GroupTriggered {
            group_id: gid,
            entry_key,
        }]
    );
    assert_eq!(step2.actions.len(), 1);
    let submitted_spec = match &step2.actions[0] {
        ContingentAction::SubmitOrder {
            group_id,
            role,
            spec,
            ..
        } => {
            assert_eq!(*group_id, gid);
            assert_eq!(*role, LegRole::Child);
            **spec
        }
        other => panic!("expected SubmitOrder, got {other:?}"),
    };

    // Host submits child order and binds its key.
    let child_key = client_send_and_ack(&mut reg, &submitted_spec, "V-C", 41, 42);
    orch.bind_triggered_leg(gid, LegRole::Child, child_key)
        .expect("bind child");
    assert_eq!(orch.get_group(gid).expect("g").status, GroupStatus::Active);

    // Child fills -> OTO group completes.
    client_fill(&mut reg, child_key, "EX-3", 100, 10_500, 50);
    let step3 = step_client(&mut orch, &reg, child_key, 50);
    assert_eq!(
        step3.events,
        vec![ContingentEvent::GroupCompleted { group_id: gid }]
    );
    assert_eq!(
        orch.get_group(gid).expect("g").status,
        GroupStatus::Completed
    );
}

#[test]
fn oto_entry_canceled_after_partial_fill_under_on_full_fill_emits_unprotected_position() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(16, [0x45; 16])).expect("reg");
    let mut orch = ContingentOrchestrator::new();

    let entry_key = client_send_and_ack(
        &mut reg,
        &limit_spec("ENT-2", Side::Buy, 100, 10_000),
        "V-E",
        10,
        20,
    );
    let gid = orch
        .register_oto(
            entry_key,
            limit_spec("CHD-2", Side::Sell, 100, 10_500),
            TriggerPolicy::OnFullFill,
        )
        .expect("register oto");

    client_fill(&mut reg, entry_key, "EX-1", 25, 10_000, 30);
    let _ = step_client(&mut orch, &reg, entry_key, 30);

    client_send_and_ack_cancel(&mut reg, entry_key, cl("CXL-E2"), 35, 40);
    let step2 = step_client(&mut orch, &reg, entry_key, 40);

    assert!(step2.actions.is_empty());
    assert_eq!(
        step2.events,
        vec![ContingentEvent::UnprotectedPosition {
            group_id: gid,
            entry_key,
            executed_qty: Qty::try_new(25, 0).expect("qty"),
        }]
    );
    assert_eq!(
        orch.get_group(gid).expect("g").status,
        GroupStatus::UnprotectedPosition
    );
    assert!(orch.get_group(gid).expect("g").status.is_terminal());
    orch.purge_terminal_group(gid).expect("purge");
}

#[test]
fn bracket_full_lifecycle_take_profit_wins_cancels_stop_loss() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(16, [0x55; 16])).expect("reg");
    let mut orch = ContingentOrchestrator::new();

    let entry_key = client_send_and_ack(
        &mut reg,
        &limit_spec("BRK-E", Side::Buy, 100, 10_000),
        "V-E",
        10,
        20,
    );
    let tp_spec = limit_spec("BRK-TP", Side::Sell, 100, 10_800);
    let sl_spec = stop_spec("BRK-SL", Side::Sell, 100, 9_600);

    let gid = orch
        .register_bracket(
            entry_key,
            tp_spec,
            sl_spec,
            TriggerPolicy::OnFullFill,
            OcoCancelPolicy::OnFirstFill,
        )
        .expect("register bracket");
    assert_eq!(orch.get_group(gid).expect("g").status, GroupStatus::Armed);

    // Entry fills -> both TP and SL are emitted deterministically in order [TP, SL].
    client_fill(&mut reg, entry_key, "EX-E", 100, 10_000, 30);
    let step1 = step_client(&mut orch, &reg, entry_key, 30);
    assert_eq!(
        step1.events,
        vec![ContingentEvent::GroupTriggered {
            group_id: gid,
            entry_key,
        }]
    );
    assert_eq!(step1.actions.len(), 2);

    let tp_action_spec = match &step1.actions[0] {
        ContingentAction::SubmitOrder {
            role: LegRole::TakeProfit,
            spec,
            ..
        } => **spec,
        other => panic!("expected TP SubmitOrder, got {other:?}"),
    };
    let sl_action_spec = match &step1.actions[1] {
        ContingentAction::SubmitOrder {
            role: LegRole::StopLoss,
            spec,
            ..
        } => **spec,
        other => panic!("expected SL SubmitOrder, got {other:?}"),
    };

    let tp_key = client_send_and_ack(&mut reg, &tp_action_spec, "V-TP", 31, 32);
    let sl_key = client_send_and_ack(&mut reg, &sl_action_spec, "V-SL", 33, 34);
    orch.bind_triggered_leg(gid, LegRole::TakeProfit, tp_key)
        .expect("bind tp");
    orch.bind_triggered_leg(gid, LegRole::StopLoss, sl_key)
        .expect("bind sl");

    // Take-profit fills -> Stop-loss must be canceled.
    client_fill(&mut reg, tp_key, "EX-TP", 100, 10_800, 50);
    let step2 = step_client(&mut orch, &reg, tp_key, 50);
    assert_eq!(step2.actions.len(), 1);
    let sl_cxl_id = match &step2.actions[0] {
        ContingentAction::CancelOrder {
            role: LegRole::StopLoss,
            order_key,
            req_cl_ord_id,
            ..
        } => {
            assert_eq!(*order_key, sl_key);
            *req_cl_ord_id
        }
        other => panic!("expected SL CancelOrder, got {other:?}"),
    };

    client_send_and_ack_cancel(&mut reg, sl_key, sl_cxl_id, 51, 52);
    let step3 = step_client(&mut orch, &reg, sl_key, 52);
    assert_eq!(
        step3.events,
        vec![ContingentEvent::GroupCompleted { group_id: gid }]
    );
    assert_eq!(
        orch.get_group(gid).expect("g").status,
        GroupStatus::Completed
    );
}

#[test]
fn bracket_cancel_group_before_and_after_entry_fill() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(16, [0x66; 16])).expect("reg");
    let mut orch = ContingentOrchestrator::new();

    // Case 1: Cancel while Armed (disarms TP and SL, cancels Entry).
    let entry1 = client_send_and_ack(
        &mut reg,
        &limit_spec("E1", Side::Buy, 50, 10_000),
        "V-E1",
        10,
        11,
    );
    let gid1 = orch
        .register_bracket(
            entry1,
            limit_spec("TP1", Side::Sell, 50, 10_500),
            stop_spec("SL1", Side::Sell, 50, 9_500),
            TriggerPolicy::OnFirstFill,
            OcoCancelPolicy::OnFirstFill,
        )
        .expect("bracket 1");

    let cxl1 = orch.cancel_group(gid1, Timestamp(20)).expect("cancel 1");
    assert_eq!(cxl1.actions.len(), 1);
    let req1 = match &cxl1.actions[0] {
        ContingentAction::CancelOrder {
            role: LegRole::Entry,
            order_key,
            req_cl_ord_id,
            ..
        } => {
            assert_eq!(*order_key, entry1);
            *req_cl_ord_id
        }
        other => panic!("expected Entry cancel, got {other:?}"),
    };
    client_send_and_ack_cancel(&mut reg, entry1, req1, 21, 22);
    let done1 = step_client(&mut orch, &reg, entry1, 22);
    assert_eq!(
        done1.events,
        vec![ContingentEvent::GroupCanceled { group_id: gid1 }]
    );

    // Case 2: Cancel while Active (cancels both resting TP and SL).
    let entry2 = client_send_and_ack(
        &mut reg,
        &limit_spec("E2", Side::Buy, 50, 10_000),
        "V-E2",
        30,
        31,
    );
    let gid2 = orch
        .register_bracket(
            entry2,
            limit_spec("TP2", Side::Sell, 50, 10_500),
            stop_spec("SL2", Side::Sell, 50, 9_500),
            TriggerPolicy::OnFirstFill,
            OcoCancelPolicy::OnFirstFill,
        )
        .expect("bracket 2");
    client_fill(&mut reg, entry2, "EX-E2", 50, 10_000, 35);
    let trig2 = step_client(&mut orch, &reg, entry2, 35);
    assert_eq!(trig2.actions.len(), 2);

    let tp2 = client_send_and_ack(
        &mut reg,
        &limit_spec("TP2", Side::Sell, 50, 10_500),
        "V-TP2",
        36,
        37,
    );
    let sl2 = client_send_and_ack(
        &mut reg,
        &stop_spec("SL2", Side::Sell, 50, 9_500),
        "V-SL2",
        38,
        39,
    );
    orch.bind_triggered_leg(gid2, LegRole::TakeProfit, tp2)
        .expect("bind tp2");
    orch.bind_triggered_leg(gid2, LegRole::StopLoss, sl2)
        .expect("bind sl2");

    let cxl2 = orch.cancel_group(gid2, Timestamp(40)).expect("cancel 2");
    assert_eq!(cxl2.actions.len(), 2);
    for action in &cxl2.actions {
        if let ContingentAction::CancelOrder {
            order_key,
            req_cl_ord_id,
            ..
        } = *action
        {
            client_send_and_ack_cancel(&mut reg, order_key, req_cl_ord_id, 41, 42);
            let _ = step_client(&mut orch, &reg, order_key, 42);
        }
    }
    assert_eq!(
        orch.get_group(gid2).expect("g2").status,
        GroupStatus::Canceled
    );
}

#[test]
fn venue_registry_end_to_end_oco() {
    let mut reg = VenueRegistry::try_new(RegistryConfig::for_orders(16, [0x77; 16])).expect("reg");
    let mut orch = ContingentOrchestrator::new();
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];

    // Submit and accept two resting legs on VenueRegistry.
    let res_a = reg
        .apply(
            VenueInput::ClientNewOrder {
                cl_ord_id: cl("V-TP"),
                report_exec_id: exec("R-1"),
                instrument_id: inst("AAPL"),
                side: Side::Sell,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: Qty::try_new(100, 0).expect("qty"),
                limit_px: Some(px(10_500)),
                stop_px: None,
                expire_at: None,
                exec_inst: ExecInstFlags::NONE,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                user_data: UserData(0),
                ts: Timestamp(10),
            },
            &mut buf,
        )
        .expect("new a");
    let key_a = res_a.key.expect("key a");
    let _ = reg
        .apply(
            VenueInput::EngineAcceptNew {
                key: key_a,
                exec_id: exec("E-A1"),
                venue_order_id: ven("VO-A"),
                ts: Timestamp(11),
            },
            &mut buf,
        )
        .expect("accept a");

    let res_b = reg
        .apply(
            VenueInput::ClientNewOrder {
                cl_ord_id: cl("V-SL"),
                report_exec_id: exec("R-2"),
                instrument_id: inst("AAPL"),
                side: Side::Sell,
                ord_type: OrdType::Stop,
                tif: TimeInForce::Gtc,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: Qty::try_new(100, 0).expect("qty"),
                limit_px: None,
                stop_px: Some(px(9_500)),
                expire_at: None,
                exec_inst: ExecInstFlags::NONE,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                user_data: UserData(0),
                ts: Timestamp(12),
            },
            &mut buf,
        )
        .expect("new b");
    let key_b = res_b.key.expect("key b");
    let _ = reg
        .apply(
            VenueInput::EngineAcceptNew {
                key: key_b,
                exec_id: exec("E-B1"),
                venue_order_id: ven("VO-B"),
                ts: Timestamp(13),
            },
            &mut buf,
        )
        .expect("accept b");

    let gid = orch
        .register_oco(key_a, key_b, OcoCancelPolicy::OnFirstFill)
        .expect("register venue oco");

    // Engine fills leg A -> orchestrator emits CancelOrder for leg B.
    let _ = reg
        .apply(
            VenueInput::EngineFill {
                key: key_a,
                exec_id: exec("E-A2"),
                last_qty: nz_qty(100),
                last_px: px(10_500),
                ts: Timestamp(20),
            },
            &mut buf,
        )
        .expect("fill a");

    let step1 = step_venue(&mut orch, &reg, key_a, 20);
    assert_eq!(step1.actions.len(), 1);
    let req_id = match &step1.actions[0] {
        ContingentAction::CancelOrder {
            order_key,
            req_cl_ord_id,
            ..
        } => {
            assert_eq!(*order_key, key_b);
            *req_cl_ord_id
        }
        other => panic!("expected CancelOrder, got {other:?}"),
    };

    // Venue processes cancel for leg B.
    let _ = reg
        .apply(
            VenueInput::ClientCancelRequest {
                cl_ord_id: req_id,
                orig_cl_ord_id: cl("V-SL"),
                report_exec_id: exec("R-3"),
                ts: Timestamp(21),
            },
            &mut buf,
        )
        .expect("cxl req");
    let _ = reg
        .apply(
            VenueInput::EngineAcceptCancel {
                key: key_b,
                exec_id: exec("E-B2"),
                req_cl_ord_id: Some(req_id),
                ts: Timestamp(22),
            },
            &mut buf,
        )
        .expect("cxl ack");

    let step2 = step_venue(&mut orch, &reg, key_b, 22);
    assert_eq!(
        step2.events,
        vec![ContingentEvent::GroupCompleted { group_id: gid }]
    );
    assert_eq!(
        orch.get_group(gid).expect("g").status,
        GroupStatus::Completed
    );
}

#[test]
fn error_paths_and_invariants() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(8, [0x88; 16])).expect("reg");
    let mut orch = ContingentOrchestrator::new();

    let k1 = client_send_and_ack(
        &mut reg,
        &limit_spec("K1", Side::Buy, 10, 10_000),
        "V1",
        1,
        2,
    );
    let k2 = client_send_and_ack(
        &mut reg,
        &limit_spec("K2", Side::Sell, 10, 10_500),
        "V2",
        3,
        4,
    );

    // Duplicate leg key rejected.
    assert_eq!(
        orch.register_oco(k1, k1, OcoCancelPolicy::OnFirstFill),
        Err(ContingentError::DuplicateLegKey(k1))
    );

    let gid = orch
        .register_oco(k1, k2, OcoCancelPolicy::OnFirstFill)
        .expect("register");

    // Re-binding an already bound key rejected.
    assert_eq!(
        orch.register_oto(
            k1,
            limit_spec("C1", Side::Sell, 10, 10_500),
            TriggerPolicy::OnFullFill
        ),
        Err(ContingentError::OrderAlreadyBound {
            key: k1,
            existing_group: gid,
        })
    );

    // Purging a non-terminal group rejected.
    assert_eq!(
        orch.purge_terminal_group(gid),
        Err(ContingentError::GroupNotTerminal(gid))
    );

    // Binding invalid role rejected (use a fresh unbound key).
    let k3 = client_send_and_ack(
        &mut reg,
        &limit_spec("K3", Side::Sell, 10, 10_600),
        "V3",
        5,
        6,
    );
    assert_eq!(
        orch.bind_triggered_leg(gid, LegRole::Child, k3),
        Err(ContingentError::InvalidLegBinding {
            group_id: gid,
            role: LegRole::Child,
        })
    );
}

#[test]
fn issue_25_bracket_partial_fill_then_cancel_and_cancel_race_and_on_first_fill_sizing() {
    // Case 1: OnFullFill bracket entry partially fills 40 then cancels -> UnprotectedPosition.
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(32, [0x91; 16])).expect("reg");
    let mut orch = ContingentOrchestrator::new();

    let e1 = client_send_and_ack(
        &mut reg,
        &limit_spec("I25-E1", Side::Buy, 100, 10_000),
        "VE1",
        10,
        11,
    );
    let g1 = orch
        .register_bracket(
            e1,
            limit_spec("I25-TP1", Side::Sell, 100, 10_500),
            stop_spec("I25-SL1", Side::Sell, 100, 9_500),
            TriggerPolicy::OnFullFill,
            OcoCancelPolicy::OnFirstFill,
        )
        .expect("register g1");

    client_fill(&mut reg, e1, "EX-25-1", 40, 10_000, 12);
    let s1 = step_client(&mut orch, &reg, e1, 12);
    assert!(s1.is_empty());

    client_send_and_ack_cancel(&mut reg, e1, cl("CXL-25-1"), 13, 14);
    let s2 = step_client(&mut orch, &reg, e1, 14);
    assert!(s2.actions.is_empty());
    assert_eq!(
        s2.events,
        vec![ContingentEvent::UnprotectedPosition {
            group_id: g1,
            entry_key: e1,
            executed_qty: Qty::try_new(40, 0).expect("q"),
        }]
    );
    assert_eq!(
        orch.get_group(g1).expect("g1").status,
        GroupStatus::UnprotectedPosition
    );

    // Case 2: cancel_group races with entry fill -> UnprotectedPosition (not Canceled).
    let e2 = client_send_and_ack(
        &mut reg,
        &limit_spec("I25-E2", Side::Buy, 100, 10_000),
        "VE2",
        20,
        21,
    );
    let g2 = orch
        .register_bracket(
            e2,
            limit_spec("I25-TP2", Side::Sell, 100, 10_500),
            stop_spec("I25-SL2", Side::Sell, 100, 9_500),
            TriggerPolicy::OnFullFill,
            OcoCancelPolicy::OnFirstFill,
        )
        .expect("register g2");

    let cxl_out = orch.cancel_group(g2, Timestamp(22)).expect("cancel_group");
    assert_eq!(cxl_out.actions.len(), 1);
    assert_eq!(
        orch.get_group(g2).expect("g2").status,
        GroupStatus::CancelingGroup
    );
    // Entry fills completely before cancel lands.
    client_fill(&mut reg, e2, "EX-25-2", 100, 10_000, 23);
    let race_step = step_client(&mut orch, &reg, e2, 23);
    assert_eq!(
        race_step.events,
        vec![ContingentEvent::UnprotectedPosition {
            group_id: g2,
            entry_key: e2,
            executed_qty: Qty::try_new(100, 0).expect("q"),
        }]
    );
    assert_eq!(
        orch.get_group(g2).expect("g2").status,
        GroupStatus::UnprotectedPosition
    );

    // Case 3: OnFirstFill sizes exits to executed qty (10), then emits ResizeOrder on later fill (50).
    let e3 = client_send_and_ack(
        &mut reg,
        &limit_spec("I25-E3", Side::Buy, 100, 10_000),
        "VE3",
        30,
        31,
    );
    let g3 = orch
        .register_bracket(
            e3,
            limit_spec("I25-TP3", Side::Sell, 100, 10_500),
            stop_spec("I25-SL3", Side::Sell, 100, 9_500),
            TriggerPolicy::OnFirstFill,
            OcoCancelPolicy::OnFirstFill,
        )
        .expect("register g3");

    client_fill(&mut reg, e3, "EX-25-3A", 10, 10_000, 32);
    let trig = step_client(&mut orch, &reg, e3, 32);
    assert_eq!(trig.actions.len(), 2);
    let tp_spec = match &trig.actions[0] {
        ContingentAction::SubmitOrder {
            role: LegRole::TakeProfit,
            spec,
            ..
        } => {
            assert_eq!(spec.qty.mantissa(), 10);
            **spec
        }
        other => panic!("expected TP SubmitOrder, got {other:?}"),
    };
    let sl_spec = match &trig.actions[1] {
        ContingentAction::SubmitOrder {
            role: LegRole::StopLoss,
            spec,
            ..
        } => {
            assert_eq!(spec.qty.mantissa(), 10);
            **spec
        }
        other => panic!("expected SL SubmitOrder, got {other:?}"),
    };

    let tp3 = client_send_and_ack(&mut reg, &tp_spec, "VTP3", 33, 34);
    let sl3 = client_send_and_ack(&mut reg, &sl_spec, "VSL3", 35, 36);
    orch.bind_triggered_leg(g3, LegRole::TakeProfit, tp3)
        .expect("bind tp3");
    orch.bind_triggered_leg(g3, LegRole::StopLoss, sl3)
        .expect("bind sl3");

    // Additional fill of 40 (cum=50) emits ResizeOrder(50) for both TP and SL.
    client_fill(&mut reg, e3, "EX-25-3B", 40, 10_000, 37);
    let resize_step = step_client(&mut orch, &reg, e3, 37);
    assert_eq!(resize_step.actions.len(), 2);
    for (idx, expected_role) in [(0, LegRole::TakeProfit), (1, LegRole::StopLoss)] {
        match &resize_step.actions[idx] {
            ContingentAction::ResizeOrder { role, new_qty, .. } => {
                assert_eq!(*role, expected_role);
                assert_eq!(new_qty.mantissa(), 50);
            }
            other => panic!("expected ResizeOrder, got {other:?}"),
        }
    }
}

#[test]
fn issue_26_oco_on_full_fill_allows_partial_fills_on_both_legs_and_cancels_on_full_fill() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(16, [0x92; 16])).expect("reg");
    let mut orch = ContingentOrchestrator::new();

    let key_a = client_send_and_ack(
        &mut reg,
        &limit_spec("I26-A", Side::Sell, 100, 10_500),
        "VA",
        10,
        11,
    );
    let key_b = client_send_and_ack(
        &mut reg,
        &stop_spec("I26-B", Side::Sell, 100, 9_500),
        "VB",
        12,
        13,
    );

    let gid = orch
        .register_oco(key_a, key_b, OcoCancelPolicy::OnFullFill)
        .expect("register oco");

    // Partial fill 10 on A -> still Active, no actions/events.
    client_fill(&mut reg, key_a, "EX-A1", 10, 10_500, 20);
    let s1 = step_client(&mut orch, &reg, key_a, 20);
    assert!(s1.is_empty());
    assert_eq!(orch.get_group(gid).expect("g").status, GroupStatus::Active);

    // Partial fill 10 on B -> STILL Active under OnFullFill (no premature DualFillAnomaly!).
    client_fill(&mut reg, key_b, "EX-B1", 10, 9_500, 21);
    let s2 = step_client(&mut orch, &reg, key_b, 21);
    assert!(s2.is_empty());
    assert_eq!(orch.get_group(gid).expect("g").status, GroupStatus::Active);

    // Remaining 90 fills on A -> A is Filled -> CancelOrder emitted for B!
    client_fill(&mut reg, key_a, "EX-A2", 90, 10_500, 22);
    let s3 = step_client(&mut orch, &reg, key_a, 22);
    assert!(s3.events.is_empty());
    assert_eq!(s3.actions.len(), 1);
    let cxl_id = match &s3.actions[0] {
        ContingentAction::CancelOrder {
            role: LegRole::OcoB,
            order_key,
            req_cl_ord_id,
            ..
        } => {
            assert_eq!(*order_key, key_b);
            *req_cl_ord_id
        }
        other => panic!("expected CancelOrder for B, got {other:?}"),
    };
    assert_eq!(
        orch.get_group(gid).expect("g").status,
        GroupStatus::CancelingSibling
    );

    // Clean cancel of B completes the group.
    client_send_and_ack_cancel(&mut reg, key_b, cxl_id, 23, 24);
    let s4 = step_client(&mut orch, &reg, key_b, 24);
    assert_eq!(
        s4.events,
        vec![ContingentEvent::GroupCompleted { group_id: gid }]
    );
    assert_eq!(
        orch.get_group(gid).expect("g").status,
        GroupStatus::Completed
    );

    // Also verify post-cancel fill on B under OnFullFill DOES raise DualFillAnomaly.
    let key_c = client_send_and_ack(
        &mut reg,
        &limit_spec("I26-C", Side::Sell, 100, 10_500),
        "VC",
        30,
        31,
    );
    let key_d = client_send_and_ack(
        &mut reg,
        &stop_spec("I26-D", Side::Sell, 100, 9_500),
        "VD",
        32,
        33,
    );
    let gid2 = orch
        .register_oco(key_c, key_d, OcoCancelPolicy::OnFullFill)
        .expect("register oco 2");
    client_fill(&mut reg, key_d, "EX-D1", 10, 9_500, 34);
    assert!(step_client(&mut orch, &reg, key_d, 34).is_empty());
    client_fill(&mut reg, key_c, "EX-C1", 100, 10_500, 35);
    assert_eq!(step_client(&mut orch, &reg, key_c, 35).actions.len(), 1);
    // D executes 5 MORE after its cancel was requested -> DualFillAnomaly!
    client_fill(&mut reg, key_d, "EX-D2", 5, 9_500, 36);
    let anomaly = step_client(&mut orch, &reg, key_d, 36);
    assert_eq!(
        anomaly.events,
        vec![ContingentEvent::DualFillAnomaly {
            group_id: gid2,
            leg_a: key_c,
            leg_b: key_d,
        }]
    );
    assert_eq!(
        orch.get_group(gid2).expect("g2").status,
        GroupStatus::DualFillAnomaly
    );
}

#[test]
fn issue_27_rejected_sibling_cancel_reemits_fresh_cancel_and_completes() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(16, [0x93; 16])).expect("reg");
    let mut orch = ContingentOrchestrator::new();
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];

    let key_a = client_send_and_ack(
        &mut reg,
        &limit_spec("I27-A", Side::Sell, 100, 10_500),
        "VA",
        10,
        11,
    );
    let key_b = client_send_and_ack(
        &mut reg,
        &stop_spec("I27-B", Side::Sell, 100, 9_500),
        "VB",
        12,
        13,
    );
    let gid = orch
        .register_oco(key_a, key_b, OcoCancelPolicy::OnFirstFill)
        .expect("register oco");

    // Fill A completely -> orchestrator emits first CancelOrder for B.
    client_fill(&mut reg, key_a, "EX-27-A", 100, 10_500, 20);
    let s1 = step_client(&mut orch, &reg, key_a, 20);
    assert_eq!(s1.actions.len(), 1);
    let cxl_id_1 = match &s1.actions[0] {
        ContingentAction::CancelOrder { req_cl_ord_id, .. } => *req_cl_ord_id,
        other => panic!("expected CancelOrder, got {other:?}"),
    };

    // SendCancel -> B is PendingCancel.
    let _ = reg
        .apply(
            ClientInput::SendCancel {
                req_cl_ord_id: cxl_id_1,
                target: OrderRef::Key(key_b),
                ts: Timestamp(21),
            },
            &mut buf,
        )
        .expect("send cancel 1");
    let s_pending = step_client(&mut orch, &reg, key_b, 21);
    assert!(s_pending.is_empty());

    // Venue rejects cancel -> B goes back to New with has_pending_cancel == false.
    let _ = reg
        .apply(
            ClientInput::OnCancelReject {
                target: OrderRef::Key(key_b),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                req_cl_ord_id: cxl_id_1,
                response_to: CxlRejResponseTo::Cancel,
                reason: CxlRejReason::BrokerOption,
                reported_status: None,
                venue_code: 0,
                ts: Timestamp(22),
            },
            &mut buf,
        )
        .expect("cancel reject");

    // Feeding B's view detects !has_pending_cancel, emits CancelRejected + fresh CancelOrder!
    let s_retry = step_client(&mut orch, &reg, key_b, 22);
    assert_eq!(
        s_retry.events,
        vec![ContingentEvent::CancelRejected {
            group_id: gid,
            role: LegRole::OcoB,
            order_key: key_b,
        }]
    );
    assert_eq!(s_retry.actions.len(), 1);
    let cxl_id_2 = match &s_retry.actions[0] {
        ContingentAction::CancelOrder {
            order_key,
            req_cl_ord_id,
            ..
        } => {
            assert_eq!(*order_key, key_b);
            assert_ne!(*req_cl_ord_id, cxl_id_1);
            *req_cl_ord_id
        }
        other => panic!("expected retry CancelOrder, got {other:?}"),
    };

    // Applying the retried cancel completes the group!
    client_send_and_ack_cancel(&mut reg, key_b, cxl_id_2, 23, 24);
    let s_done = step_client(&mut orch, &reg, key_b, 24);
    assert_eq!(
        s_done.events,
        vec![ContingentEvent::GroupCompleted { group_id: gid }]
    );
    assert_eq!(
        orch.get_group(gid).expect("g").status,
        GroupStatus::Completed
    );
}

#[test]
fn issue_28_orchestrator_prefix_and_config_prevent_cancel_cl_ord_id_collisions() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(16, [0x94; 16])).expect("reg");

    // Instance 1 with custom prefix "inst1"
    let mut orch1 = ContingentOrchestrator::with_id_prefix("inst1");
    let a1 = client_send_and_ack(
        &mut reg,
        &limit_spec("I28-A1", Side::Sell, 10, 10_500),
        "VA1",
        10,
        11,
    );
    let b1 = client_send_and_ack(
        &mut reg,
        &stop_spec("I28-B1", Side::Sell, 10, 9_500),
        "VB1",
        12,
        13,
    );
    let _g1 = orch1
        .register_oco(a1, b1, OcoCancelPolicy::OnFirstFill)
        .expect("oco 1");
    client_fill(&mut reg, a1, "EX-28-1", 10, 10_500, 14);
    let out1 = step_client(&mut orch1, &reg, a1, 14);
    let cxl1 = match &out1.actions[0] {
        ContingentAction::CancelOrder { req_cl_ord_id, .. } => *req_cl_ord_id,
        other => panic!("expected CancelOrder, got {other:?}"),
    };
    client_send_and_ack_cancel(&mut reg, b1, cxl1, 15, 16);

    // Instance 2 restored from persisted config (simulating process restart on same registry!)
    let saved_cfg: OrchestratorConfig = orch1.config();
    let mut orch2 = ContingentOrchestrator::with_config(saved_cfg);
    let a2 = client_send_and_ack(
        &mut reg,
        &limit_spec("I28-A2", Side::Sell, 10, 10_500),
        "VA2",
        20,
        21,
    );
    let b2 = client_send_and_ack(
        &mut reg,
        &stop_spec("I28-B2", Side::Sell, 10, 9_500),
        "VB2",
        22,
        23,
    );
    let _g2 = orch2
        .register_oco(a2, b2, OcoCancelPolicy::OnFirstFill)
        .expect("oco 2");
    client_fill(&mut reg, a2, "EX-28-2", 10, 10_500, 24);
    let out2 = step_client(&mut orch2, &reg, a2, 24);
    let cxl2 = match &out2.actions[0] {
        ContingentAction::CancelOrder { req_cl_ord_id, .. } => *req_cl_ord_id,
        other => panic!("expected CancelOrder, got {other:?}"),
    };
    assert_ne!(cxl1, cxl2);
    // Applying cxl2 on the SAME ClientRegistry succeeds without DuplicateClOrdId!
    client_send_and_ack_cancel(&mut reg, b2, cxl2, 25, 26);
}
