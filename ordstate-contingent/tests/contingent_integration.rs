//! End-to-end integration tests for `ordstate-contingent` driven by
//! `ordstate_core::ClientRegistry` and `ordstate_core::VenueRegistry`.

use ordstate_contingent::{
    ChildOrderSpec, ContingentAction, ContingentError, ContingentEvent, ContingentOrchestrator,
    GroupStatus, LegRole, MAX_ORCHESTRATOR_PREFIX_LEN, OcoCancelPolicy, OrchestratorConfig,
    StepOutput, TriggerPolicy,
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
    let mut orch1 = ContingentOrchestrator::with_id_prefix("inst1").expect("valid prefix");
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
    let mut orch2 = ContingentOrchestrator::with_config(saved_cfg).expect("valid config");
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

#[test]
fn issue_57_on_first_fill_keeps_group_alive_until_entry_terminates_and_handles_late_fill() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(32, [0x57; 16])).expect("reg");
    let mut orch = ContingentOrchestrator::new();

    // Case 1a: Bracket OnFirstFill, entry buy 100. Entry fills 10 -> TP/SL submitted for 10.
    // TP fills 10, SL canceled -> group stays alive and emits CancelOrder for Entry.
    // Once Entry cancels at cum=10 -> GroupCompleted.
    let entry1 = client_send_and_ack(
        &mut reg,
        &limit_spec("I57-E1", Side::Buy, 100, 10_000),
        "VE57-1",
        10,
        11,
    );
    let gid1 = orch
        .register_bracket(
            entry1,
            limit_spec("I57-TP1", Side::Sell, 100, 10_500),
            stop_spec("I57-SL1", Side::Sell, 100, 9_500),
            TriggerPolicy::OnFirstFill,
            OcoCancelPolicy::OnFirstFill,
        )
        .expect("register bracket 1");

    client_fill(&mut reg, entry1, "EX57-1A", 10, 10_000, 12);
    let trig1 = step_client(&mut orch, &reg, entry1, 12);
    assert_eq!(trig1.actions.len(), 2);
    let (tp1_spec, sl1_spec) = match (&trig1.actions[0], &trig1.actions[1]) {
        (
            ContingentAction::SubmitOrder { spec: tp, .. },
            ContingentAction::SubmitOrder { spec: sl, .. },
        ) => (**tp, **sl),
        other => panic!("expected 2 SubmitOrder actions, got {other:?}"),
    };
    let tp1 = client_send_and_ack(&mut reg, &tp1_spec, "VTP57-1", 13, 14);
    let sl1 = client_send_and_ack(&mut reg, &sl1_spec, "VSL57-1", 13, 14);
    orch.bind_triggered_leg(gid1, LegRole::TakeProfit, tp1)
        .expect("bind tp1");
    orch.bind_triggered_leg(gid1, LegRole::StopLoss, sl1)
        .expect("bind sl1");

    // TP fills 10 -> SL cancel emitted.
    client_fill(&mut reg, tp1, "EX57-TP1", 10, 10_500, 15);
    let s_tp = step_client(&mut orch, &reg, tp1, 15);
    let sl_cxl = match &s_tp.actions[0] {
        ContingentAction::CancelOrder {
            role: LegRole::StopLoss,
            req_cl_ord_id,
            ..
        } => *req_cl_ord_id,
        other => panic!("expected StopLoss CancelOrder, got {other:?}"),
    };
    client_send_and_ack_cancel(&mut reg, sl1, sl_cxl, 16, 17);
    let s_sl = step_client(&mut orch, &reg, sl1, 17);

    // Group must NOT be Completed while Entry is still open; it must cancel Entry remainder!
    assert_ne!(
        orch.get_group(gid1).expect("g1").status,
        GroupStatus::Completed
    );
    assert!(s_sl.events.is_empty());
    assert_eq!(s_sl.actions.len(), 1);
    let entry_cxl = match &s_sl.actions[0] {
        ContingentAction::CancelOrder {
            role: LegRole::Entry,
            order_key,
            req_cl_ord_id,
            ..
        } => {
            assert_eq!(*order_key, entry1);
            *req_cl_ord_id
        }
        other => panic!("expected Entry CancelOrder, got {other:?}"),
    };

    // Entry cancels cleanly at cum=10 -> GroupCompleted.
    client_send_and_ack_cancel(&mut reg, entry1, entry_cxl, 18, 19);
    let s_done = step_client(&mut orch, &reg, entry1, 19);
    assert_eq!(
        s_done.events,
        vec![ContingentEvent::GroupCompleted { group_id: gid1 }]
    );
    assert_eq!(
        orch.get_group(gid1).expect("g1").status,
        GroupStatus::Completed
    );

    // Case 1b: Same Bracket OnFirstFill, but Entry fills remaining 90 after exits close
    // -> must emit UnprotectedPosition (not silently ignored!).
    let entry2 = client_send_and_ack(
        &mut reg,
        &limit_spec("I57-E2", Side::Buy, 100, 10_000),
        "VE57-2",
        30,
        31,
    );
    let gid2 = orch
        .register_bracket(
            entry2,
            limit_spec("I57-TP2", Side::Sell, 100, 10_500),
            stop_spec("I57-SL2", Side::Sell, 100, 9_500),
            TriggerPolicy::OnFirstFill,
            OcoCancelPolicy::OnFirstFill,
        )
        .expect("register bracket 2");
    client_fill(&mut reg, entry2, "EX57-2A", 10, 10_000, 32);
    let trig2 = step_client(&mut orch, &reg, entry2, 32);
    let (tp2_spec, sl2_spec) = match (&trig2.actions[0], &trig2.actions[1]) {
        (
            ContingentAction::SubmitOrder { spec: tp, .. },
            ContingentAction::SubmitOrder { spec: sl, .. },
        ) => (**tp, **sl),
        other => panic!("expected 2 SubmitOrder actions, got {other:?}"),
    };
    let tp2 = client_send_and_ack(&mut reg, &tp2_spec, "VTP57-2", 33, 34);
    let sl2 = client_send_and_ack(&mut reg, &sl2_spec, "VSL57-2", 33, 34);
    orch.bind_triggered_leg(gid2, LegRole::TakeProfit, tp2)
        .expect("bind tp2");
    orch.bind_triggered_leg(gid2, LegRole::StopLoss, sl2)
        .expect("bind sl2");

    client_fill(&mut reg, tp2, "EX57-TP2", 10, 10_500, 35);
    let s_tp2 = step_client(&mut orch, &reg, tp2, 35);
    let sl2_cxl = match &s_tp2.actions[0] {
        ContingentAction::CancelOrder { req_cl_ord_id, .. } => *req_cl_ord_id,
        other => panic!("expected SL2 cancel, got {other:?}"),
    };
    client_send_and_ack_cancel(&mut reg, sl2, sl2_cxl, 36, 37);
    let _ = step_client(&mut orch, &reg, sl2, 37);

    // Entry fills remaining 90 before cancel lands!
    client_fill(&mut reg, entry2, "EX57-2B", 90, 10_000, 38);
    let s_late = step_client(&mut orch, &reg, entry2, 38);
    assert_eq!(
        s_late.events,
        vec![ContingentEvent::UnprotectedPosition {
            group_id: gid2,
            entry_key: entry2,
            executed_qty: Qty::try_new(100, 0).expect("q"),
        }]
    );
    assert_eq!(
        orch.get_group(gid2).expect("g2").status,
        GroupStatus::UnprotectedPosition
    );
}

#[test]
fn issue_57_on_first_fill_resizes_exits_down_on_trade_bust_and_clamps_display_min_qty() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(32, [0x58; 16])).expect("reg");
    let mut orch = ContingentOrchestrator::new();
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];

    // Part 2: Exits resize DOWN when an entry fill is busted via OnTradeCancel.
    let entry = client_send_and_ack(
        &mut reg,
        &limit_spec("I57-BUST-E", Side::Buy, 100, 10_000),
        "VE-BUST",
        10,
        11,
    );
    let gid = orch
        .register_bracket(
            entry,
            limit_spec("I57-BUST-TP", Side::Sell, 100, 10_500),
            stop_spec("I57-BUST-SL", Side::Sell, 100, 9_500),
            TriggerPolicy::OnFirstFill,
            OcoCancelPolicy::OnFirstFill,
        )
        .expect("register bracket");

    // Fill 10 -> exits sized to 10.
    client_fill(&mut reg, entry, "EX-BUST-1", 10, 10_000, 12);
    let s1 = step_client(&mut orch, &reg, entry, 12);
    let (tp_spec, sl_spec) = match (&s1.actions[0], &s1.actions[1]) {
        (
            ContingentAction::SubmitOrder { spec: tp, .. },
            ContingentAction::SubmitOrder { spec: sl, .. },
        ) => (**tp, **sl),
        other => panic!("expected 2 SubmitOrder actions, got {other:?}"),
    };
    let tp = client_send_and_ack(&mut reg, &tp_spec, "VTP-BUST", 13, 14);
    let sl = client_send_and_ack(&mut reg, &sl_spec, "VSL-BUST", 13, 14);
    orch.bind_triggered_leg(gid, LegRole::TakeProfit, tp)
        .expect("bind tp");
    orch.bind_triggered_leg(gid, LegRole::StopLoss, sl)
        .expect("bind sl");

    // Fill 90 (cum=100, Filled) -> ResizeOrder(100) emitted for TP and SL.
    client_fill(&mut reg, entry, "EX-BUST-2", 90, 10_000, 15);
    let s2 = step_client(&mut orch, &reg, entry, 15);
    assert_eq!(s2.actions.len(), 2);
    for act in &s2.actions {
        match act {
            ContingentAction::ResizeOrder { new_qty, .. } => assert_eq!(*new_qty, nz_qty(100)),
            other => panic!("expected ResizeOrder(100), got {other:?}"),
        }
    }

    // Bust the 90 fill via OnTradeCancel -> entry returns to PartiallyFilled cum=10.
    let _ = reg
        .apply(
            ClientInput::OnTradeCancel {
                target: OrderRef::Key(entry),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                exec_id: exec("EX-BUST-CANCEL"),
                exec_ref_id: exec("EX-BUST-2"),
                rev_num: None,
                reported_cum: None,
                reported_leaves: None,
                reported_status: None,
                freshness_proven: false,
                predecessor_proven: false,
                ts: Timestamp(16),
            },
            &mut buf,
        )
        .expect("trade cancel");
    assert_eq!(
        reg.get_order(entry).expect("v").cum_executed,
        Qty::try_new(10, 0).expect("q")
    );

    // Feeding entry's busted view must emit ResizeOrder(10) for BOTH TP and SL!
    let s3 = step_client(&mut orch, &reg, entry, 16);
    assert_eq!(s3.actions.len(), 2);
    for act in &s3.actions {
        match act {
            ContingentAction::ResizeOrder { new_qty, .. } => assert_eq!(*new_qty, nz_qty(10)),
            other => panic!("expected ResizeOrder(10), got {other:?}"),
        }
    }
    let g = orch.get_group(gid).expect("g");
    assert_eq!(g.legs[1].synced_qty, Some(nz_qty(10)));
    assert_eq!(g.legs[2].synced_qty, Some(nz_qty(10)));

    // Part 3: OTO child blueprint with display_qty=50, min_qty=80; entry fills 3 -> clamped to 3!
    let entry_oto = client_send_and_ack(
        &mut reg,
        &limit_spec("I57-OTO-E", Side::Buy, 100, 10_000),
        "VE-OTO",
        20,
        21,
    );
    let mut child_bp = limit_spec("I57-OTO-C", Side::Sell, 100, 10_500);
    child_bp.display_qty = Some(nz_qty(50));
    child_bp.min_qty = Some(nz_qty(80));
    let _gid_oto = orch
        .register_oto(entry_oto, child_bp, TriggerPolicy::OnFirstFill)
        .expect("register oto");

    client_fill(&mut reg, entry_oto, "EX-OTO-1", 3, 10_000, 22);
    let s_oto = step_client(&mut orch, &reg, entry_oto, 22);
    assert_eq!(s_oto.actions.len(), 1);
    let submitted_spec = match &s_oto.actions[0] {
        ContingentAction::SubmitOrder { spec, .. } => **spec,
        other => panic!("expected SubmitOrder, got {other:?}"),
    };
    assert_eq!(submitted_spec.qty, nz_qty(3));
    assert_eq!(submitted_spec.display_qty, Some(nz_qty(3)));
    assert_eq!(submitted_spec.min_qty, Some(nz_qty(3)));
    // Must be accepted cleanly by ClientRegistry without validation errors!
    let _child_key = client_send_and_ack(&mut reg, &submitted_spec, "VC-OTO", 23, 24);
}

#[test]
fn issue_58_no_spurious_cancel_reject_before_send_and_bounded_retries() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(32, [0x59; 16])).expect("reg");
    let mut orch = ContingentOrchestrator::with_config(OrchestratorConfig {
        id_prefix: String::from("cxl"),
        next_group_id: 1,
        next_cancel_seq: 1,
        max_cancel_retries: 3,
    })
    .expect("valid config");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];

    let key_a = client_send_and_ack(
        &mut reg,
        &limit_spec("I58-A", Side::Sell, 100, 10_500),
        "VA58",
        10,
        11,
    );
    let key_b = client_send_and_ack(
        &mut reg,
        &stop_spec("I58-B", Side::Sell, 100, 9_500),
        "VB58",
        12,
        13,
    );
    let gid = orch
        .register_oco(key_a, key_b, OcoCancelPolicy::OnFirstFill)
        .expect("register oco");

    // Fill A -> orchestrator emits first CancelOrder for B.
    client_fill(&mut reg, key_a, "EX58-A", 100, 10_500, 20);
    let s1 = step_client(&mut orch, &reg, key_a, 20);
    assert_eq!(s1.actions.len(), 1);
    let mut current_cxl_id = match &s1.actions[0] {
        ContingentAction::CancelOrder { req_cl_ord_id, .. } => *req_cl_ord_id,
        other => panic!("expected CancelOrder, got {other:?}"),
    };

    // Part 1: Before SendCancel is applied, feeding B's New view must NOT emit
    // spurious CancelRejected or a duplicate CancelOrder!
    let s_before_send = step_client(&mut orch, &reg, key_b, 21);
    assert!(s_before_send.actions.is_empty());
    assert!(s_before_send.events.is_empty());

    // Part 2: Venue rejects every cancel -> retries must be bounded by max_cancel_retries (3),
    // emitting 3 CancelRejected retries and then a single CancelFailed { attempts: 4 }.
    let mut total_cancels: u32 = 1;
    let mut cancel_rejected_events: u32 = 0;
    let mut cancel_failed_events: Vec<ContingentEvent> = Vec::new();
    let mut ts = 30u64;

    for _ in 0..10 {
        let _ = reg
            .apply(
                ClientInput::SendCancel {
                    req_cl_ord_id: current_cxl_id,
                    target: OrderRef::Key(key_b),
                    ts: Timestamp(ts),
                },
                &mut buf,
            )
            .expect("send cancel");
        let s_pending = step_client(&mut orch, &reg, key_b, ts);
        assert!(s_pending.is_empty());
        ts += 1;

        let _ = reg
            .apply(
                ClientInput::OnCancelReject {
                    target: OrderRef::Key(key_b),
                    cl_ord_id: None,
                    venue_order_id: None,
                    obs_boundary: None,
                    req_cl_ord_id: current_cxl_id,
                    response_to: CxlRejResponseTo::Cancel,
                    reason: CxlRejReason::BrokerOption,
                    reported_status: None,
                    venue_code: 0,
                    ts: Timestamp(ts),
                },
                &mut buf,
            )
            .expect("cancel reject");
        let s_after = step_client(&mut orch, &reg, key_b, ts);
        ts += 1;

        for ev in &s_after.events {
            match ev {
                ContingentEvent::CancelRejected { .. } => cancel_rejected_events += 1,
                ContingentEvent::CancelFailed { .. } => cancel_failed_events.push(*ev),
                other => panic!("unexpected event {other:?}"),
            }
        }
        if let Some(ContingentAction::CancelOrder { req_cl_ord_id, .. }) = s_after.actions.first() {
            total_cancels += 1;
            current_cxl_id = *req_cl_ord_id;
        } else {
            break;
        }
    }

    assert_eq!(total_cancels, 4);
    assert_eq!(cancel_rejected_events, 3);
    assert_eq!(
        cancel_failed_events,
        vec![ContingentEvent::CancelFailed {
            group_id: gid,
            role: LegRole::OcoB,
            order_key: key_b,
            attempts: 4,
        }]
    );

    // Subsequent updates on B produce no further cancels or duplicate CancelFailed events.
    let s_extra = step_client(&mut orch, &reg, key_b, ts + 1);
    assert!(s_extra.is_empty());
}

#[test]
fn issue_59_cancel_group_oco_on_full_fill_and_degraded_bracket_protective_leg() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(32, [0x5A; 16])).expect("reg");
    let mut orch = ContingentOrchestrator::new();
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];

    // Part 1: cancel_group on an OCO with OnFullFill + partial fill on leg A before cancel lands
    // must NOT emit DualFillAnomaly; group finishes as Canceled once both legs are terminal.
    let a = client_send_and_ack(
        &mut reg,
        &limit_spec("I59-A", Side::Sell, 100, 10_500),
        "VA59",
        10,
        11,
    );
    let b = client_send_and_ack(
        &mut reg,
        &stop_spec("I59-B", Side::Sell, 100, 9_500),
        "VB59",
        12,
        13,
    );
    let gid_oco = orch
        .register_oco(a, b, OcoCancelPolicy::OnFullFill)
        .expect("register oco");
    let cxl_out = orch.cancel_group(gid_oco, Timestamp(14)).expect("cancel");
    assert_eq!(cxl_out.actions.len(), 2);
    let (cxl_a, cxl_b) = match (&cxl_out.actions[0], &cxl_out.actions[1]) {
        (
            ContingentAction::CancelOrder {
                req_cl_ord_id: ca, ..
            },
            ContingentAction::CancelOrder {
                req_cl_ord_id: cb, ..
            },
        ) => (*ca, *cb),
        other => panic!("expected 2 CancelOrder actions, got {other:?}"),
    };

    // SendCancel on A, then partial fill 10 arrives before cancel ack.
    let _ = reg
        .apply(
            ClientInput::SendCancel {
                req_cl_ord_id: cxl_a,
                target: OrderRef::Key(a),
                ts: Timestamp(15),
            },
            &mut buf,
        )
        .expect("send cancel A");
    client_fill(&mut reg, a, "EX59-A1", 10, 10_500, 16);
    let s_partial = step_client(&mut orch, &reg, a, 16);
    assert!(s_partial.events.is_empty());
    assert_eq!(
        orch.get_group(gid_oco).expect("g").status,
        GroupStatus::CancelingGroup
    );

    // Ack cancel on A and cancel B -> GroupCanceled.
    let _ = reg
        .apply(
            ClientInput::OnCanceled {
                target: OrderRef::Key(a),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                reported_cum: None,
                reported_leaves: None,
                reported_avg_px: None,
                ts: Timestamp(17),
            },
            &mut buf,
        )
        .expect("ack cancel A");
    let _ = step_client(&mut orch, &reg, a, 17);
    client_send_and_ack_cancel(&mut reg, b, cxl_b, 18, 19);
    let s_done = step_client(&mut orch, &reg, b, 19);
    assert_eq!(
        s_done.events,
        vec![ContingentEvent::GroupCanceled { group_id: gid_oco }]
    );
    assert_eq!(
        orch.get_group(gid_oco).expect("g").status,
        GroupStatus::Canceled
    );

    // Part 2: Bracket whose StopLoss terminates unfilled while TakeProfit is still open
    // transitions to GroupStatus::Degraded and emits ProtectiveLegClosed; if TP also closes
    // unfilled, transitions to UnprotectedPosition.
    let entry = client_send_and_ack(
        &mut reg,
        &limit_spec("I59-E", Side::Buy, 100, 10_000),
        "VE59",
        30,
        31,
    );
    let gid_b = orch
        .register_bracket(
            entry,
            limit_spec("I59-TP", Side::Sell, 100, 10_500),
            stop_spec("I59-SL", Side::Sell, 100, 9_500),
            TriggerPolicy::OnFullFill,
            OcoCancelPolicy::OnFirstFill,
        )
        .expect("register bracket");
    client_fill(&mut reg, entry, "EX59-E", 100, 10_000, 32);
    let trig = step_client(&mut orch, &reg, entry, 32);
    let (tp_spec, sl_spec) = match (&trig.actions[0], &trig.actions[1]) {
        (
            ContingentAction::SubmitOrder { spec: tp, .. },
            ContingentAction::SubmitOrder { spec: sl, .. },
        ) => (**tp, **sl),
        other => panic!("expected 2 SubmitOrder, got {other:?}"),
    };
    let tp = client_send_and_ack(&mut reg, &tp_spec, "VTP59", 33, 34);
    let sl = client_send_and_ack(&mut reg, &sl_spec, "VSL59", 33, 34);
    orch.bind_triggered_leg(gid_b, LegRole::TakeProfit, tp)
        .expect("bind tp");
    orch.bind_triggered_leg(gid_b, LegRole::StopLoss, sl)
        .expect("bind sl");

    // SL cancels unfilled (e.g. triggered into empty book / unsolicited cancel).
    let _ = reg
        .apply(
            ClientInput::OnCanceled {
                target: OrderRef::Key(sl),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                reported_cum: None,
                reported_leaves: None,
                reported_avg_px: None,
                ts: Timestamp(35),
            },
            &mut buf,
        )
        .expect("unsolicited sl cancel");
    let s_deg = step_client(&mut orch, &reg, sl, 35);
    assert_eq!(
        s_deg.events,
        vec![ContingentEvent::ProtectiveLegClosed {
            group_id: gid_b,
            role: LegRole::StopLoss,
            order_key: sl,
        }]
    );
    assert_eq!(
        orch.get_group(gid_b).expect("gb").status,
        GroupStatus::Degraded
    );
    assert!(!orch.get_group(gid_b).expect("gb").status.is_terminal());

    // If TP also closes unfilled, the position is now completely unprotected.
    let _ = reg
        .apply(
            ClientInput::OnCanceled {
                target: OrderRef::Key(tp),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                reported_cum: None,
                reported_leaves: None,
                reported_avg_px: None,
                ts: Timestamp(36),
            },
            &mut buf,
        )
        .expect("unsolicited tp cancel");
    let s_unprot = step_client(&mut orch, &reg, tp, 36);
    assert_eq!(
        s_unprot.events,
        vec![ContingentEvent::UnprotectedPosition {
            group_id: gid_b,
            entry_key: entry,
            executed_qty: Qty::try_new(100, 0).expect("q"),
        }]
    );
    assert_eq!(
        orch.get_group(gid_b).expect("gb").status,
        GroupStatus::UnprotectedPosition
    );
}

#[test]
fn issue_61_orchestrator_validates_id_prefix_at_construction() {
    let too_long = "x".repeat(60);
    let err = ContingentOrchestrator::with_id_prefix(too_long).expect_err("prefix too long");
    assert_eq!(
        err,
        ContingentError::Id(IdError::IdTooLong {
            len: 60,
            max: MAX_ORCHESTRATOR_PREFIX_LEN,
        })
    );

    let empty_err = ContingentOrchestrator::with_id_prefix("").expect_err("empty prefix");
    assert_eq!(
        empty_err,
        ContingentError::Id(IdError::EmptyId { field: "id_prefix" })
    );

    let cfg_err = ContingentOrchestrator::with_config(OrchestratorConfig {
        id_prefix: "x".repeat(MAX_ORCHESTRATOR_PREFIX_LEN + 1),
        ..Default::default()
    })
    .expect_err("config prefix too long");
    assert!(matches!(
        cfg_err,
        ContingentError::Id(IdError::IdTooLong { .. })
    ));

    // Max-length prefix with u64::MAX counters still fits within 64-byte ClOrdId!
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(8, [0x61; 16])).expect("reg");
    let mut orch = ContingentOrchestrator::with_config(OrchestratorConfig {
        id_prefix: "p".repeat(MAX_ORCHESTRATOR_PREFIX_LEN),
        next_group_id: u64::MAX,
        next_cancel_seq: u64::MAX,
        max_cancel_retries: 3,
    })
    .expect("max-len prefix valid");
    let a = client_send_and_ack(
        &mut reg,
        &limit_spec("I61-A", Side::Sell, 10, 10_500),
        "VA61",
        1,
        2,
    );
    let b = client_send_and_ack(
        &mut reg,
        &stop_spec("I61-B", Side::Sell, 10, 9_500),
        "VB61",
        3,
        4,
    );
    let _g = orch
        .register_oco(a, b, OcoCancelPolicy::OnFirstFill)
        .expect("register oco");
    client_fill(&mut reg, a, "EX61-A", 10, 10_500, 5);
    let out = step_client(&mut orch, &reg, a, 5);
    assert_eq!(out.actions.len(), 1);
}

#[test]
fn issue_74_bind_triggered_leg_rejects_canceling_terminal_and_closed_legs() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(16, [0x74; 16])).expect("reg");
    let mut orch = ContingentOrchestrator::new();

    let entry = client_send_and_ack(
        &mut reg,
        &limit_spec("E74", Side::Buy, 100, 10_000),
        "VE74",
        1,
        2,
    );
    let gid = orch
        .register_bracket(
            entry,
            limit_spec("TP74", Side::Sell, 100, 10_500),
            stop_spec("SL74", Side::Sell, 100, 9_500),
            TriggerPolicy::OnFirstFill,
            OcoCancelPolicy::OnFirstFill,
        )
        .expect("register bracket");

    // Entry partially fills -> triggers both TP and SL.
    client_fill(&mut reg, entry, "EX74-1", 10, 10_000, 3);
    let trig = step_client(&mut orch, &reg, entry, 3);
    assert_eq!(trig.actions.len(), 2);

    // Host fails to submit TP and cancels the group -> status is CancelingGroup, TP/SL closed.
    let _cxl = orch.cancel_group(gid, Timestamp(4)).expect("cancel_group");
    assert_eq!(
        orch.get_group(gid).expect("g").status,
        GroupStatus::CancelingGroup
    );

    // Attempting to bind SL while group is CancelingGroup (and leg is closed) MUST fail!
    let stray = client_send_and_ack(
        &mut reg,
        &stop_spec("SL74-STRAY", Side::Sell, 10, 9_500),
        "VSL74",
        5,
        6,
    );
    let err = orch
        .bind_triggered_leg(gid, LegRole::StopLoss, stray)
        .expect_err("must reject binding to CancelingGroup / closed leg");
    assert!(matches!(
        err,
        ContingentError::InvalidLegBinding {
            group_id,
            role: LegRole::StopLoss
        } if group_id == gid
    ));
    assert_eq!(orch.group_for_order(stray), None);
}

#[test]
fn issue_78_partially_filled_exit_canceled_entry_bust_below_exit_and_cancel_group_filled_entry() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(32, [0x78; 16])).expect("reg");
    let mut orch = ContingentOrchestrator::new();
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];

    // 1. Partially filled exit that is cancelled moves Bracket to Degraded + ProtectiveLegClosed.
    let e1 = client_send_and_ack(
        &mut reg,
        &limit_spec("E78-1", Side::Buy, 100, 10_000),
        "VE1",
        1,
        2,
    );
    let g1 = orch
        .register_bracket(
            e1,
            limit_spec("TP78-1", Side::Sell, 100, 10_500),
            stop_spec("SL78-1", Side::Sell, 100, 9_500),
            TriggerPolicy::OnFullFill,
            OcoCancelPolicy::OnFullFill,
        )
        .expect("register bracket 1");
    client_fill(&mut reg, e1, "EX78-1E", 100, 10_000, 3);
    let trig1 = step_client(&mut orch, &reg, e1, 3);
    assert_eq!(trig1.actions.len(), 2);
    let tp1 = client_send_and_ack(
        &mut reg,
        &limit_spec("TP78-1", Side::Sell, 100, 10_500),
        "VTP1",
        4,
        5,
    );
    let sl1 = client_send_and_ack(
        &mut reg,
        &stop_spec("SL78-1", Side::Sell, 100, 9_500),
        "VSL1",
        4,
        5,
    );
    orch.bind_triggered_leg(g1, LegRole::TakeProfit, tp1)
        .expect("bind tp1");
    orch.bind_triggered_leg(g1, LegRole::StopLoss, sl1)
        .expect("bind sl1");

    // TP partially fills 30 then is canceled externally while SL remains open.
    client_fill(&mut reg, tp1, "EX78-TP30", 30, 10_500, 6);
    let _ = step_client(&mut orch, &reg, tp1, 6);
    assert_eq!(orch.get_group(g1).expect("g1").status, GroupStatus::Active);

    client_send_and_ack_cancel(&mut reg, tp1, cl("CXL-TP78-1"), 7, 8);
    let cxl_tp = step_client(&mut orch, &reg, tp1, 8);
    assert_eq!(
        orch.get_group(g1).expect("g1").status,
        GroupStatus::Degraded
    );
    assert_eq!(
        cxl_tp.events,
        vec![ContingentEvent::ProtectiveLegClosed {
            group_id: g1,
            role: LegRole::TakeProfit,
            order_key: tp1,
        }]
    );

    // 2. Entry bust below what the exit already executed cancels the exit and emits anomaly.
    let e2 = client_send_and_ack(
        &mut reg,
        &limit_spec("E78-2", Side::Buy, 100, 10_000),
        "VE2",
        10,
        11,
    );
    let g2 = orch
        .register_bracket(
            e2,
            limit_spec("TP78-2", Side::Sell, 100, 10_500),
            stop_spec("SL78-2", Side::Sell, 100, 9_500),
            TriggerPolicy::OnFirstFill,
            OcoCancelPolicy::OnFullFill,
        )
        .expect("register bracket 2");
    client_fill(&mut reg, e2, "EX78-2A", 10, 10_000, 12);
    let trig2 = step_client(&mut orch, &reg, e2, 12);
    assert_eq!(trig2.actions.len(), 2);
    let tp2 = client_send_and_ack(
        &mut reg,
        &limit_spec("TP78-2", Side::Sell, 10, 10_500),
        "VTP2",
        13,
        14,
    );
    let sl2 = client_send_and_ack(
        &mut reg,
        &stop_spec("SL78-2", Side::Sell, 10, 9_500),
        "VSL2",
        13,
        14,
    );
    orch.bind_triggered_leg(g2, LegRole::TakeProfit, tp2)
        .expect("bind tp2");
    orch.bind_triggered_leg(g2, LegRole::StopLoss, sl2)
        .expect("bind sl2");

    // Entry fills remaining 90 -> exits resize to 100.
    client_fill(&mut reg, e2, "EX78-2B", 90, 10_000, 15);
    let rsz2 = step_client(&mut orch, &reg, e2, 15);
    assert_eq!(rsz2.actions.len(), 2);
    for act in &rsz2.actions {
        if let ContingentAction::ResizeOrder {
            order_key,
            req_cl_ord_id,
            new_qty,
            ..
        } = act
        {
            let _ = reg
                .apply(
                    ClientInput::SendReplace {
                        req_cl_ord_id: *req_cl_ord_id,
                        target: OrderRef::Key(*order_key),
                        new_qty: *new_qty,
                        new_limit_px: FieldUpdate::Keep,
                        new_stop_px: FieldUpdate::Keep,
                        new_expire_at: FieldUpdate::Keep,
                        new_display_qty: FieldUpdate::Keep,
                        new_min_qty: FieldUpdate::Keep,
                        new_price_spec: FieldUpdate::Keep,
                        ts: Timestamp(16),
                    },
                    &mut buf,
                )
                .expect("send replace");
            let _ = reg
                .apply(
                    ClientInput::OnReplaced {
                        target: OrderRef::Key(*order_key),
                        cl_ord_id: Some(*req_cl_ord_id),
                        venue_order_id: None,
                        obs_boundary: None,
                        req_cl_ord_id: Some(*req_cl_ord_id),
                        unsolicited: false,
                        new_venue_order_id: None,
                        new_qty: *new_qty,
                        new_limit_px: FieldUpdate::Keep,
                        new_stop_px: FieldUpdate::Keep,
                        new_expire_at: FieldUpdate::Keep,
                        new_display_qty: FieldUpdate::Keep,
                        new_min_qty: FieldUpdate::Keep,
                        new_price_spec: FieldUpdate::Keep,
                        resets_cum_baseline: false,
                        ts: Timestamp(17),
                    },
                    &mut buf,
                )
                .expect("on replaced");
        }
    }

    // TP fills 60, then the 90-lot entry fill is busted (entry cum drops to 10 < TP cum 60).
    client_fill(&mut reg, tp2, "EX78-TP60", 60, 10_500, 18);
    let _ = step_client(&mut orch, &reg, tp2, 18);
    let _ = reg
        .apply(
            ClientInput::OnTradeCancel {
                target: OrderRef::Key(e2),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                exec_id: exec("EX78-2B-BUST"),
                exec_ref_id: exec("EX78-2B"),
                rev_num: None,
                reported_cum: None,
                reported_leaves: None,
                reported_status: None,
                freshness_proven: false,
                predecessor_proven: false,
                ts: Timestamp(19),
            },
            &mut buf,
        )
        .expect("bust 90");
    let bust_step = step_client(&mut orch, &reg, e2, 19);
    assert!(
        bust_step.actions.iter().any(|a| matches!(
            a,
            ContingentAction::CancelOrder {
                role: LegRole::TakeProfit,
                order_key,
                ..
            } if *order_key == tp2
        )),
        "over-executed TP must be canceled on entry bust: {bust_step:?}"
    );
    assert!(
        bust_step.actions.iter().any(|a| matches!(
            a,
            ContingentAction::ResizeOrder {
                role: LegRole::StopLoss,
                order_key,
                new_qty,
                ..
            } if *order_key == sl2 && new_qty.mantissa() == 10
        )),
        "SL must still resize down to 10: {bust_step:?}"
    );
    assert!(
        bust_step.events.iter().any(|e| matches!(
            e,
            ContingentEvent::UnprotectedPosition {
                group_id,
                entry_key,
                executed_qty,
            } if *group_id == g2 && *entry_key == e2 && executed_qty.mantissa() == 10
        )),
        "entry bust below exit fills must emit UnprotectedPosition anomaly: {bust_step:?}"
    );

    // 3. cancel_group with a filled entry whose child was never submitted -> UnprotectedPosition.
    let e3 = client_send_and_ack(
        &mut reg,
        &limit_spec("E78-3", Side::Buy, 50, 10_000),
        "VE3",
        30,
        31,
    );
    let g3 = orch
        .register_oto(
            e3,
            limit_spec("C78-3", Side::Sell, 50, 10_500),
            TriggerPolicy::OnFullFill,
        )
        .expect("register oto 3");
    client_fill(&mut reg, e3, "EX78-3", 50, 10_000, 32);
    let trig3 = step_client(&mut orch, &reg, e3, 32);
    assert_eq!(trig3.actions.len(), 1);
    // Child submission failed; host calls cancel_group directly.
    let cxl3 = orch
        .cancel_group(g3, Timestamp(33))
        .expect("cancel_group 3");
    assert!(cxl3.actions.is_empty());
    assert_eq!(
        orch.get_group(g3).expect("g3").status,
        GroupStatus::UnprotectedPosition
    );
    assert_eq!(
        cxl3.events,
        vec![ContingentEvent::UnprotectedPosition {
            group_id: g3,
            entry_key: e3,
            executed_qty: Qty::try_new(50, 0).unwrap(),
        }]
    );
}

#[test]
fn issue_87_coalesced_fill_and_cancel_reject_retries_in_one_call() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(16, [0x87; 16])).expect("reg");
    let mut orch = ContingentOrchestrator::new();
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];

    let entry = client_send_and_ack(
        &mut reg,
        &limit_spec("E87", Side::Buy, 100, 10_000),
        "VE87",
        1,
        2,
    );
    let gid = orch
        .register_oto(
            entry,
            limit_spec("C87", Side::Sell, 100, 10_500),
            TriggerPolicy::OnFirstFill,
        )
        .expect("register oto");

    // Entry partially fills 10 -> triggers child of 10.
    client_fill(&mut reg, entry, "EX87-E1", 10, 10_000, 3);
    let trig = step_client(&mut orch, &reg, entry, 3);
    assert_eq!(trig.actions.len(), 1);
    let child = client_send_and_ack(
        &mut reg,
        &limit_spec("C87", Side::Sell, 10, 10_500),
        "VC87",
        4,
        5,
    );
    orch.bind_triggered_leg(gid, LegRole::Child, child)
        .expect("bind child");

    // Child fills 10 -> orchestrator requests CancelOrder on entry remainder.
    client_fill(&mut reg, child, "EX87-C1", 10, 10_500, 6);
    let step_c = step_client(&mut orch, &reg, child, 6);
    assert_eq!(step_c.actions.len(), 1);
    let cxl_req = match &step_c.actions[0] {
        ContingentAction::CancelOrder { req_cl_ord_id, .. } => *req_cl_ord_id,
        other => panic!("expected CancelOrder, got {other:?}"),
    };

    // Host sends cancel and feeds the PendingCancel view.
    let _ = reg
        .apply(
            ClientInput::SendCancel {
                req_cl_ord_id: cxl_req,
                target: OrderRef::Key(entry),
                ts: Timestamp(7),
            },
            &mut buf,
        )
        .expect("send cancel");
    let _ = step_client(&mut orch, &reg, entry, 7);

    // Coalesced batch: one more partial fill (5) AND cancel reject before next on_order_update.
    client_fill(&mut reg, entry, "EX87-E2", 5, 10_000, 8);
    let _ = reg
        .apply(
            ClientInput::OnCancelReject {
                target: OrderRef::Key(entry),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                req_cl_ord_id: cxl_req,
                response_to: CxlRejResponseTo::Cancel,
                reason: CxlRejReason::Other,
                reported_status: None,
                venue_code: 0,
                ts: Timestamp(9),
            },
            &mut buf,
        )
        .expect("cancel reject");

    // Single on_order_update call MUST immediately detect the cancel reject and emit a retry!
    let coalesced = step_client(&mut orch, &reg, entry, 9);
    assert_eq!(coalesced.actions.len(), 1);
    assert!(matches!(
        coalesced.actions[0],
        ContingentAction::CancelOrder {
            role: LegRole::Entry,
            order_key,
            ..
        } if order_key == entry
    ));
    assert_eq!(
        coalesced.events,
        vec![ContingentEvent::CancelRejected {
            group_id: gid,
            role: LegRole::Entry,
            order_key: entry,
        }]
    );
}

#[test]
fn issue_105_entry_bust_to_zero_on_first_fill_and_any_bust_on_full_fill() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(32, [0xA5; 16])).expect("reg");
    let mut orch = ContingentOrchestrator::new();
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];

    // 1. Bracket + OnFirstFill: entry fills 10 -> exits go live for 10 -> bust F1 down to 0.
    //    Both open exits must be canceled even when they have zero executions.
    let e1 = client_send_and_ack(
        &mut reg,
        &limit_spec("E105-1", Side::Buy, 100, 10_000),
        "VE105-1",
        1,
        2,
    );
    let g1 = orch
        .register_bracket(
            e1,
            limit_spec("TP105-1", Side::Sell, 100, 10_500),
            limit_spec("SL105-1", Side::Sell, 100, 9_500),
            TriggerPolicy::OnFirstFill,
            OcoCancelPolicy::OnFirstFill,
        )
        .expect("register bracket 1");
    client_fill(&mut reg, e1, "EX105-1", 10, 10_000, 3);
    let trig1 = step_client(&mut orch, &reg, e1, 3);
    assert_eq!(trig1.actions.len(), 2);
    let tp1 = client_send_and_ack(
        &mut reg,
        &limit_spec("TP105-1", Side::Sell, 10, 10_500),
        "VTP105-1",
        4,
        5,
    );
    let sl1 = client_send_and_ack(
        &mut reg,
        &limit_spec("SL105-1", Side::Sell, 10, 9_500),
        "VSL105-1",
        6,
        7,
    );
    orch.bind_triggered_leg(g1, LegRole::TakeProfit, tp1)
        .expect("bind tp1");
    orch.bind_triggered_leg(g1, LegRole::StopLoss, sl1)
        .expect("bind sl1");

    let _ = reg
        .apply(
            ClientInput::OnTradeCancel {
                target: OrderRef::Key(e1),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                exec_id: ExecId::try_new(b"BUST105-1").unwrap(),
                exec_ref_id: ExecId::try_new(b"EX105-1").unwrap(),
                rev_num: None,
                reported_cum: None,
                reported_leaves: None,
                reported_status: None,
                freshness_proven: false,
                predecessor_proven: false,
                ts: Timestamp(8),
            },
            &mut buf,
        )
        .expect("bust F1");
    let bust1 = step_client(&mut orch, &reg, e1, 8);
    assert_eq!(
        bust1.actions.len(),
        2,
        "must cancel both TP and SL: {bust1:?}"
    );
    assert!(bust1.actions.iter().any(|a| matches!(
        a,
        ContingentAction::CancelOrder {
            role: LegRole::TakeProfit,
            order_key,
            ..
        } if *order_key == tp1
    )));
    assert!(bust1.actions.iter().any(|a| matches!(
        a,
        ContingentAction::CancelOrder {
            role: LegRole::StopLoss,
            order_key,
            ..
        } if *order_key == sl1
    )));
    assert!(
        bust1.events.is_empty(),
        "no UnprotectedPosition when exits have 0 fills: {bust1:?}"
    );

    // 2. OTO + OnFirstFill: entry fills 10 -> child live for 10 -> bust down to 0 -> cancel child.
    let e2 = client_send_and_ack(
        &mut reg,
        &limit_spec("E105-2", Side::Buy, 100, 10_000),
        "VE105-2",
        10,
        11,
    );
    let g2 = orch
        .register_oto(
            e2,
            limit_spec("C105-2", Side::Sell, 100, 10_500),
            TriggerPolicy::OnFirstFill,
        )
        .expect("register oto 2");
    client_fill(&mut reg, e2, "EX105-2", 10, 10_000, 12);
    let _ = step_client(&mut orch, &reg, e2, 12);
    let c2 = client_send_and_ack(
        &mut reg,
        &limit_spec("C105-2", Side::Sell, 10, 10_500),
        "VC105-2",
        13,
        14,
    );
    orch.bind_triggered_leg(g2, LegRole::Child, c2)
        .expect("bind c2");
    let _ = reg
        .apply(
            ClientInput::OnTradeCancel {
                target: OrderRef::Key(e2),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                exec_id: ExecId::try_new(b"BUST105-2").unwrap(),
                exec_ref_id: ExecId::try_new(b"EX105-2").unwrap(),
                rev_num: None,
                reported_cum: None,
                reported_leaves: None,
                reported_status: None,
                freshness_proven: false,
                predecessor_proven: false,
                ts: Timestamp(15),
            },
            &mut buf,
        )
        .expect("bust F2");
    let bust2 = step_client(&mut orch, &reg, e2, 15);
    assert_eq!(bust2.actions.len(), 1);
    assert!(matches!(
        bust2.actions[0],
        ContingentAction::CancelOrder {
            role: LegRole::Child,
            order_key,
            ..
        } if order_key == c2
    ));

    // 3. Bracket + OnFullFill: entry fills 40 + 60 -> exits live for 100 -> bust 60 -> resize to 40
    //    -> bust remaining 40 -> cancel both exits.
    let e3 = client_send_and_ack(
        &mut reg,
        &limit_spec("E105-3", Side::Buy, 100, 10_000),
        "VE105-3",
        20,
        21,
    );
    let g3 = orch
        .register_bracket(
            e3,
            limit_spec("TP105-3", Side::Sell, 100, 10_500),
            limit_spec("SL105-3", Side::Sell, 100, 9_500),
            TriggerPolicy::OnFullFill,
            OcoCancelPolicy::OnFirstFill,
        )
        .expect("register bracket 3");
    client_fill(&mut reg, e3, "EX105-3A", 40, 10_000, 22);
    let _ = step_client(&mut orch, &reg, e3, 22);
    client_fill(&mut reg, e3, "EX105-3B", 60, 10_000, 23);
    let trig3 = step_client(&mut orch, &reg, e3, 23);
    assert_eq!(trig3.actions.len(), 2);
    let tp3 = client_send_and_ack(
        &mut reg,
        &limit_spec("TP105-3", Side::Sell, 100, 10_500),
        "VTP105-3",
        24,
        25,
    );
    let sl3 = client_send_and_ack(
        &mut reg,
        &limit_spec("SL105-3", Side::Sell, 100, 9_500),
        "VSL105-3",
        26,
        27,
    );
    orch.bind_triggered_leg(g3, LegRole::TakeProfit, tp3)
        .expect("bind tp3");
    orch.bind_triggered_leg(g3, LegRole::StopLoss, sl3)
        .expect("bind sl3");

    // Bust 60 -> entry drops to 40 -> both exits must resize to 40.
    let _ = reg
        .apply(
            ClientInput::OnTradeCancel {
                target: OrderRef::Key(e3),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                exec_id: ExecId::try_new(b"BUST105-3B").unwrap(),
                exec_ref_id: ExecId::try_new(b"EX105-3B").unwrap(),
                rev_num: None,
                reported_cum: None,
                reported_leaves: None,
                reported_status: None,
                freshness_proven: false,
                predecessor_proven: false,
                ts: Timestamp(28),
            },
            &mut buf,
        )
        .expect("bust 3B");
    let bust3b = step_client(&mut orch, &reg, e3, 28);
    assert_eq!(
        bust3b.actions.len(),
        2,
        "OnFullFill bust to 40 must resize both exits to 40: {bust3b:?}"
    );
    assert!(bust3b.actions.iter().any(|a| matches!(
        a,
        ContingentAction::ResizeOrder {
            role: LegRole::TakeProfit,
            order_key,
            new_qty,
            ..
        } if *order_key == tp3 && new_qty.mantissa() == 40
    )));
    assert!(bust3b.actions.iter().any(|a| matches!(
        a,
        ContingentAction::ResizeOrder {
            role: LegRole::StopLoss,
            order_key,
            new_qty,
            ..
        } if *order_key == sl3 && new_qty.mantissa() == 40
    )));

    // Bust remaining 40 -> entry drops to 0 -> both exits must cancel.
    let _ = reg
        .apply(
            ClientInput::OnTradeCancel {
                target: OrderRef::Key(e3),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                exec_id: ExecId::try_new(b"BUST105-3A").unwrap(),
                exec_ref_id: ExecId::try_new(b"EX105-3A").unwrap(),
                rev_num: None,
                reported_cum: None,
                reported_leaves: None,
                reported_status: None,
                freshness_proven: false,
                predecessor_proven: false,
                ts: Timestamp(29),
            },
            &mut buf,
        )
        .expect("bust 3A");
    let bust3a = step_client(&mut orch, &reg, e3, 29);
    assert_eq!(bust3a.actions.len(), 2);
    assert!(
        bust3a
            .actions
            .iter()
            .all(|a| matches!(a, ContingentAction::CancelOrder { .. }))
    );

    // 4. OTO + OnFullFill: entry fills 100, child fills 50, entry busts 60 -> entry=40 < child=50
    //    -> cancel child + emit UnprotectedPosition.
    let e4 = client_send_and_ack(
        &mut reg,
        &limit_spec("E105-4", Side::Buy, 100, 10_000),
        "VE105-4",
        30,
        31,
    );
    let g4 = orch
        .register_oto(
            e4,
            limit_spec("C105-4", Side::Sell, 100, 10_500),
            TriggerPolicy::OnFullFill,
        )
        .expect("register oto 4");
    client_fill(&mut reg, e4, "EX105-4A", 40, 10_000, 32);
    client_fill(&mut reg, e4, "EX105-4B", 60, 10_000, 33);
    let _ = step_client(&mut orch, &reg, e4, 33);
    let c4 = client_send_and_ack(
        &mut reg,
        &limit_spec("C105-4", Side::Sell, 100, 10_500),
        "VC105-4",
        34,
        35,
    );
    orch.bind_triggered_leg(g4, LegRole::Child, c4)
        .expect("bind c4");
    client_fill(&mut reg, c4, "EX105-4C", 50, 10_500, 36);
    let _ = step_client(&mut orch, &reg, c4, 36);

    let _ = reg
        .apply(
            ClientInput::OnTradeCancel {
                target: OrderRef::Key(e4),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                exec_id: ExecId::try_new(b"BUST105-4B").unwrap(),
                exec_ref_id: ExecId::try_new(b"EX105-4B").unwrap(),
                rev_num: None,
                reported_cum: None,
                reported_leaves: None,
                reported_status: None,
                freshness_proven: false,
                predecessor_proven: false,
                ts: Timestamp(37),
            },
            &mut buf,
        )
        .expect("bust 4B");
    let bust4 = step_client(&mut orch, &reg, e4, 37);
    assert_eq!(bust4.actions.len(), 1);
    assert!(matches!(
        bust4.actions[0],
        ContingentAction::CancelOrder {
            role: LegRole::Child,
            order_key,
            ..
        } if order_key == c4
    ));
    assert!(bust4.events.iter().any(|ev| matches!(
        ev,
        ContingentEvent::UnprotectedPosition {
            group_id,
            entry_key,
            executed_qty,
        } if *group_id == g4 && *entry_key == e4 && executed_qty.mantissa() == 40
    )));
}
