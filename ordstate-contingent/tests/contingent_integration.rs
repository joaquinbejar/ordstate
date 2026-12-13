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
            ContingentAction::ResizeOrder {
                order_key,
                req_cl_ord_id,
                new_qty,
                ..
            } => {
                assert_eq!(*new_qty, nz_qty(100));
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
                            ts: Timestamp(15),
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
                            ts: Timestamp(15),
                        },
                        &mut buf,
                    )
                    .expect("on replaced");
                let _ = step_client(&mut orch, &reg, *order_key, 15);
            }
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
        next_group_id: Some(1),
        next_cancel_seq: Some(1),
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
        next_group_id: Some(u64::MAX),
        next_cancel_seq: Some(u64::MAX),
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
            let _ = step_client(&mut orch, &reg, *order_key, 17);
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

#[test]
fn issue_107_rejected_resize_observed_and_coalesced_and_bounded_retries() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(32, [0xA7; 16])).expect("reg");
    let mut orch = ContingentOrchestrator::with_config(OrchestratorConfig {
        id_prefix: String::from("cxl"),
        next_group_id: Some(1),
        next_cancel_seq: Some(1),
        max_cancel_retries: 2,
    })
    .expect("orch");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];

    // 1. Observed PendingReplace -> OnCancelReject(CancelReplace) triggers bounded retry then ResizeFailed.
    let e1 = client_send_and_ack(
        &mut reg,
        &limit_spec("E107-1", Side::Buy, 100, 10_000),
        "VE107-1",
        1,
        2,
    );
    let g1 = orch
        .register_oto(
            e1,
            limit_spec("C107-1", Side::Sell, 100, 10_500),
            TriggerPolicy::OnFirstFill,
        )
        .expect("register oto");
    client_fill(&mut reg, e1, "EX107-1A", 10, 10_000, 3);
    let trig = step_client(&mut orch, &reg, e1, 3);
    let child_spec = match &trig.actions[0] {
        ContingentAction::SubmitOrder { spec, .. } => **spec,
        other => panic!("expected SubmitOrder, got {other:?}"),
    };
    let c1 = client_send_and_ack(&mut reg, &child_spec, "VC107-1", 4, 5);
    orch.bind_triggered_leg(g1, LegRole::Child, c1)
        .expect("bind c1");
    let _ = step_client(&mut orch, &reg, c1, 5);

    // Fill 20 more on entry -> emits ResizeOrder(30).
    client_fill(&mut reg, e1, "EX107-1B", 20, 10_000, 6);
    let mut cur_step = step_client(&mut orch, &reg, e1, 6);
    assert_eq!(cur_step.actions.len(), 1);

    // Feeding an ordinary view BEFORE SendReplace must NOT spam another ResizeOrder.
    assert!(step_client(&mut orch, &reg, c1, 6).is_empty());

    for attempt in 0..=2u32 {
        let (req_id, new_qty, new_disp, new_min) = match cur_step.actions[0] {
            ContingentAction::ResizeOrder {
                req_cl_ord_id,
                new_qty,
                new_display_qty,
                new_min_qty,
                ..
            } => (req_cl_ord_id, new_qty, new_display_qty, new_min_qty),
            ref other => panic!("attempt {attempt}: expected ResizeOrder, got {other:?}"),
        };
        assert_eq!(new_qty, nz_qty(30));

        // Send replace and feed PendingReplace view -> must NOT spam while in flight.
        let _ = reg
            .apply(
                ClientInput::SendReplace {
                    target: OrderRef::Key(c1),
                    req_cl_ord_id: req_id,
                    new_qty,
                    new_limit_px: FieldUpdate::Keep,
                    new_stop_px: FieldUpdate::Keep,
                    new_expire_at: FieldUpdate::Keep,
                    new_display_qty: new_disp,
                    new_min_qty: new_min,
                    new_price_spec: FieldUpdate::Keep,
                    ts: Timestamp(10 + u64::from(attempt) * 2),
                },
                &mut buf,
            )
            .expect("send replace");
        let pending_step = step_client(&mut orch, &reg, c1, 10 + u64::from(attempt) * 2);
        assert!(
            pending_step.is_empty(),
            "in-flight PendingReplace must not spam actions: {pending_step:?}"
        );

        // Broker rejects the replace -> feed post-reject view.
        let _ = reg
            .apply(
                ClientInput::OnCancelReject {
                    target: OrderRef::Key(c1),
                    cl_ord_id: Some(req_id),
                    req_cl_ord_id: req_id,
                    venue_order_id: None,
                    obs_boundary: None,
                    response_to: CxlRejResponseTo::CancelReplace,
                    reason: CxlRejReason::Other,
                    venue_code: 0,
                    reported_status: None,
                    ts: Timestamp(11 + u64::from(attempt) * 2),
                },
                &mut buf,
            )
            .expect("cancel reject replace");
        cur_step = step_client(&mut orch, &reg, c1, 11 + u64::from(attempt) * 2);

        if attempt < 2 {
            assert!(cur_step.events.iter().any(|e| matches!(
                e,
                ContingentEvent::ResizeRejected {
                    group_id,
                    role: LegRole::Child,
                    order_key,
                    requested_qty,
                    active_qty,
                } if *group_id == g1
                    && *order_key == c1
                    && *requested_qty == nz_qty(30)
                    && active_qty.mantissa() == 10
            )));
            assert_eq!(cur_step.actions.len(), 1);
        } else {
            assert!(cur_step.actions.is_empty());
            assert!(cur_step.events.iter().any(|e| matches!(
                e,
                ContingentEvent::ResizeFailed {
                    group_id,
                    role: LegRole::Child,
                    order_key,
                    requested_qty,
                    active_qty,
                    attempts: 3,
                } if *group_id == g1
                    && *order_key == c1
                    && *requested_qty == nz_qty(30)
                    && active_qty.mantissa() == 10
            )));
            assert_eq!(
                orch.get_group(g1).expect("g1").legs[1].synced_qty,
                Some(nz_qty(10))
            );
        }
    }

    // Subsequent ordinary views do not spam after ResizeFailed.
    assert!(step_client(&mut orch, &reg, c1, 20).is_empty());

    // 2. Coalesced rejection via explicit `on_resize_rejected`.
    let e2 = client_send_and_ack(
        &mut reg,
        &limit_spec("E107-2", Side::Buy, 100, 10_000),
        "VE107-2",
        30,
        31,
    );
    let g2 = orch
        .register_oto(
            e2,
            limit_spec("C107-2", Side::Sell, 100, 10_500),
            TriggerPolicy::OnFirstFill,
        )
        .expect("register oto 2");
    client_fill(&mut reg, e2, "EX107-2A", 10, 10_000, 32);
    let trig2 = step_client(&mut orch, &reg, e2, 32);
    let child_spec2 = match &trig2.actions[0] {
        ContingentAction::SubmitOrder { spec, .. } => **spec,
        other => panic!("expected SubmitOrder, got {other:?}"),
    };
    let c2 = client_send_and_ack(&mut reg, &child_spec2, "VC107-2", 33, 34);
    orch.bind_triggered_leg(g2, LegRole::Child, c2)
        .expect("bind c2");
    client_fill(&mut reg, e2, "EX107-2B", 20, 10_000, 35);
    let r2 = step_client(&mut orch, &reg, e2, 35);
    assert_eq!(r2.actions.len(), 1);
    let rej2 = orch
        .on_resize_rejected(c2, Timestamp(36))
        .expect("on_resize_rejected");
    assert!(rej2.events.iter().any(|e| matches!(
        e,
        ContingentEvent::ResizeRejected {
            order_key,
            requested_qty,
            active_qty,
            ..
        } if *order_key == c2 && *requested_qty == nz_qty(30) && active_qty.mantissa() == 10
    )));
    assert_eq!(rej2.actions.len(), 1);
}

#[test]
fn issue_108_on_full_fill_partial_exit_closure_reports_unprotected_position() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(32, [0xA8; 16])).expect("reg");
    let mut orch = ContingentOrchestrator::new();

    // 1. OTO OnFullFill: entry fills 10, child fills 4 then cancels -> UnprotectedPosition.
    let e1 = client_send_and_ack(
        &mut reg,
        &limit_spec("E108-1", Side::Buy, 10, 10_000),
        "VE108-1",
        1,
        2,
    );
    let g1 = orch
        .register_oto(
            e1,
            limit_spec("C108-1", Side::Sell, 10, 10_500),
            TriggerPolicy::OnFullFill,
        )
        .expect("oto 1");
    client_fill(&mut reg, e1, "EX108-1", 10, 10_000, 3);
    let _ = step_client(&mut orch, &reg, e1, 3);
    let c1 = client_send_and_ack(
        &mut reg,
        &limit_spec("C108-1", Side::Sell, 10, 10_500),
        "VC108-1",
        4,
        5,
    );
    orch.bind_triggered_leg(g1, LegRole::Child, c1)
        .expect("bind c1");
    client_fill(&mut reg, c1, "EX108-1C", 4, 10_500, 6);
    let _ = step_client(&mut orch, &reg, c1, 6);
    client_send_and_ack_cancel(&mut reg, c1, cl("CXL108-1"), 7, 8);
    let end1 = step_client(&mut orch, &reg, c1, 8);
    assert_eq!(
        orch.get_group(g1).expect("g1").status,
        GroupStatus::UnprotectedPosition
    );
    assert!(end1.events.iter().any(|e| matches!(
        e,
        ContingentEvent::UnprotectedPosition {
            group_id,
            entry_key,
            executed_qty,
        } if *group_id == g1 && *entry_key == e1 && executed_qty.mantissa() == 10
    )));

    // 2. Bracket OnFullFill: entry fills 10, TP fills 4 then cancels, SL cancels -> UnprotectedPosition.
    let e2 = client_send_and_ack(
        &mut reg,
        &limit_spec("E108-2", Side::Buy, 10, 10_000),
        "VE108-2",
        10,
        11,
    );
    let g2 = orch
        .register_bracket(
            e2,
            limit_spec("TP108-2", Side::Sell, 10, 10_500),
            limit_spec("SL108-2", Side::Sell, 10, 9_500),
            TriggerPolicy::OnFullFill,
            OcoCancelPolicy::OnFullFill,
        )
        .expect("bracket 2");
    client_fill(&mut reg, e2, "EX108-2", 10, 10_000, 12);
    let _ = step_client(&mut orch, &reg, e2, 12);
    let tp2 = client_send_and_ack(
        &mut reg,
        &limit_spec("TP108-2", Side::Sell, 10, 10_500),
        "VTP108-2",
        13,
        14,
    );
    let sl2 = client_send_and_ack(
        &mut reg,
        &limit_spec("SL108-2", Side::Sell, 10, 9_500),
        "VSL108-2",
        15,
        16,
    );
    orch.bind_triggered_leg(g2, LegRole::TakeProfit, tp2)
        .expect("bind tp2");
    orch.bind_triggered_leg(g2, LegRole::StopLoss, sl2)
        .expect("bind sl2");
    client_fill(&mut reg, tp2, "EX108-2TP", 4, 10_500, 17);
    let _ = step_client(&mut orch, &reg, tp2, 17);
    client_send_and_ack_cancel(&mut reg, tp2, cl("CXL108-2TP"), 18, 19);
    let deg = step_client(&mut orch, &reg, tp2, 19);
    assert!(
        deg.events
            .iter()
            .any(|e| matches!(e, ContingentEvent::ProtectiveLegClosed { .. }))
    );
    client_send_and_ack_cancel(&mut reg, sl2, cl("CXL108-2SL"), 20, 21);
    let end2 = step_client(&mut orch, &reg, sl2, 21);
    assert_eq!(
        orch.get_group(g2).expect("g2").status,
        GroupStatus::UnprotectedPosition
    );
    assert!(end2.events.iter().any(|e| matches!(
        e,
        ContingentEvent::UnprotectedPosition {
            group_id,
            entry_key,
            executed_qty,
        } if *group_id == g2 && *entry_key == e2 && executed_qty.mantissa() == 10
    )));
}

#[test]
fn issue_116_over_executed_exit_emits_single_unprotected_position_across_cancel_retries() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(32, [0xB6; 16])).expect("reg");
    let mut orch = ContingentOrchestrator::new();
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];

    // Bracket OnFirstFill, OcoCancelPolicy::OnFullFill, default max_cancel_retries = 3.
    let e = client_send_and_ack(
        &mut reg,
        &limit_spec("E116", Side::Buy, 100, 10_000),
        "VE116",
        1,
        2,
    );
    let gid = orch
        .register_bracket(
            e,
            limit_spec("TP116", Side::Sell, 100, 10_500),
            limit_spec("SL116", Side::Sell, 100, 9_500),
            TriggerPolicy::OnFirstFill,
            OcoCancelPolicy::OnFullFill,
        )
        .expect("register bracket");
    client_fill(&mut reg, e, "EX116-1", 10, 10_000, 3);
    let _ = step_client(&mut orch, &reg, e, 3);
    let tp = client_send_and_ack(
        &mut reg,
        &limit_spec("TP116", Side::Sell, 10, 10_500),
        "VTP116",
        4,
        5,
    );
    let sl = client_send_and_ack(
        &mut reg,
        &limit_spec("SL116", Side::Sell, 10, 9_500),
        "VSL116",
        6,
        7,
    );
    orch.bind_triggered_leg(gid, LegRole::TakeProfit, tp)
        .expect("bind tp");
    orch.bind_triggered_leg(gid, LegRole::StopLoss, sl)
        .expect("bind sl");

    // Fill 90 more -> resize TP & SL to 100.
    client_fill(&mut reg, e, "EX116-2", 90, 10_000, 8);
    let r = step_client(&mut orch, &reg, e, 8);
    for act in &r.actions {
        if let ContingentAction::ResizeOrder {
            order_key,
            req_cl_ord_id,
            new_qty,
            ..
        } = *act
        {
            let _ = reg
                .apply(
                    ClientInput::SendReplace {
                        target: OrderRef::Key(order_key),
                        req_cl_ord_id,
                        new_qty,
                        new_limit_px: FieldUpdate::Keep,
                        new_stop_px: FieldUpdate::Keep,
                        new_expire_at: FieldUpdate::Keep,
                        new_display_qty: FieldUpdate::Keep,
                        new_min_qty: FieldUpdate::Keep,
                        new_price_spec: FieldUpdate::Keep,
                        ts: Timestamp(9),
                    },
                    &mut buf,
                )
                .expect("send replace");
            let _ = reg
                .apply(
                    ClientInput::OnReplaced {
                        target: OrderRef::Key(order_key),
                        cl_ord_id: Some(req_cl_ord_id),
                        req_cl_ord_id: Some(req_cl_ord_id),
                        venue_order_id: None,
                        obs_boundary: None,
                        unsolicited: false,
                        new_venue_order_id: None,
                        resets_cum_baseline: false,
                        new_qty,
                        new_limit_px: FieldUpdate::Keep,
                        new_stop_px: FieldUpdate::Keep,
                        new_expire_at: FieldUpdate::Keep,
                        new_display_qty: FieldUpdate::Keep,
                        new_min_qty: FieldUpdate::Keep,
                        new_price_spec: FieldUpdate::Keep,
                        ts: Timestamp(10),
                    },
                    &mut buf,
                )
                .expect("on replaced");
            let _ = step_client(&mut orch, &reg, order_key, 10);
        }
    }

    // Take profit fills 60.
    client_fill(&mut reg, tp, "EX116-TP", 60, 10_500, 11);
    let _ = step_client(&mut orch, &reg, tp, 11);

    // Bust the 90 fill on entry (entry cum=10, TP cum=60).
    let _ = reg
        .apply(
            ClientInput::OnTradeCancel {
                target: OrderRef::Key(e),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                exec_id: ExecId::try_new(b"BUST116-2").unwrap(),
                exec_ref_id: ExecId::try_new(b"EX116-2").unwrap(),
                rev_num: None,
                reported_cum: None,
                reported_leaves: None,
                reported_status: None,
                freshness_proven: false,
                predecessor_proven: false,
                ts: Timestamp(12),
            },
            &mut buf,
        )
        .expect("bust 90");

    let mut unprotected_count = 0usize;
    let mut cur = step_client(&mut orch, &reg, e, 12);
    unprotected_count += cur
        .events
        .iter()
        .filter(|ev| matches!(ev, ContingentEvent::UnprotectedPosition { .. }))
        .count();
    assert_eq!(unprotected_count, 1);

    // Reject 4 consecutive cancel attempts on TP (initial + 3 retries -> CancelFailed).
    for attempt in 0..4u64 {
        let cxl_id = cur
            .actions
            .iter()
            .find_map(|a| match *a {
                ContingentAction::CancelOrder {
                    role: LegRole::TakeProfit,
                    req_cl_ord_id,
                    ..
                } => Some(req_cl_ord_id),
                _ => None,
            })
            .expect("cancel TP action");
        let _ = reg
            .apply(
                ClientInput::SendCancel {
                    target: OrderRef::Key(tp),
                    req_cl_ord_id: cxl_id,
                    ts: Timestamp(20 + attempt * 2),
                },
                &mut buf,
            )
            .expect("send cancel");
        let _ = step_client(&mut orch, &reg, tp, 20 + attempt * 2);
        let _ = reg
            .apply(
                ClientInput::OnCancelReject {
                    target: OrderRef::Key(tp),
                    cl_ord_id: Some(cxl_id),
                    req_cl_ord_id: cxl_id,
                    venue_order_id: None,
                    obs_boundary: None,
                    response_to: CxlRejResponseTo::Cancel,
                    reason: CxlRejReason::Other,
                    venue_code: 0,
                    reported_status: None,
                    ts: Timestamp(21 + attempt * 2),
                },
                &mut buf,
            )
            .expect("cancel reject");
        cur = step_client(&mut orch, &reg, tp, 21 + attempt * 2);
        unprotected_count += cur
            .events
            .iter()
            .filter(|ev| matches!(ev, ContingentEvent::UnprotectedPosition { .. }))
            .count();
    }

    assert_eq!(
        unprotected_count, 1,
        "UnprotectedPosition must be emitted only once for a single bust across cancel retries"
    );
    assert!(
        cur.events
            .iter()
            .any(|ev| matches!(ev, ContingentEvent::CancelFailed { attempts: 4, .. }))
    );
}

#[test]
fn issue_117_cancel_group_fills_and_post_bust_exit_fill_report_terminal_state() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(64, [0xB7; 16])).expect("reg");
    let mut orch = ContingentOrchestrator::new();
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];

    // 1a. Bracket cancel_group where BOTH TP and SL fill 100 during cancel -> DualFillAnomaly.
    let e1 = client_send_and_ack(
        &mut reg,
        &limit_spec("E117-1", Side::Buy, 100, 10_000),
        "VE117-1",
        1,
        2,
    );
    let g1 = orch
        .register_bracket(
            e1,
            limit_spec("TP117-1", Side::Sell, 100, 10_500),
            limit_spec("SL117-1", Side::Sell, 100, 9_500),
            TriggerPolicy::OnFullFill,
            OcoCancelPolicy::OnFirstFill,
        )
        .expect("b1");
    client_fill(&mut reg, e1, "EX117-1", 100, 10_000, 3);
    let _ = step_client(&mut orch, &reg, e1, 3);
    let tp1 = client_send_and_ack(
        &mut reg,
        &limit_spec("TP117-1", Side::Sell, 100, 10_500),
        "VTP117-1",
        4,
        5,
    );
    let sl1 = client_send_and_ack(
        &mut reg,
        &limit_spec("SL117-1", Side::Sell, 100, 9_500),
        "VSL117-1",
        6,
        7,
    );
    orch.bind_triggered_leg(g1, LegRole::TakeProfit, tp1)
        .expect("bind tp1");
    orch.bind_triggered_leg(g1, LegRole::StopLoss, sl1)
        .expect("bind sl1");
    let _ = orch.cancel_group(g1, Timestamp(8)).expect("cancel_group 1");
    client_fill(&mut reg, tp1, "EX117-1TP", 100, 10_500, 9);
    let _ = step_client(&mut orch, &reg, tp1, 9);
    client_fill(&mut reg, sl1, "EX117-1SL", 100, 9_500, 10);
    let end1 = step_client(&mut orch, &reg, sl1, 10);
    assert_eq!(
        orch.get_group(g1).expect("g1").status,
        GroupStatus::DualFillAnomaly
    );
    assert!(end1.events.iter().any(
        |e| matches!(e, ContingentEvent::DualFillAnomaly { group_id, .. } if *group_id == g1)
    ));

    // 1b. Bracket cancel_group where TP fills 100 and SL cancels -> GroupCompleted.
    let e2 = client_send_and_ack(
        &mut reg,
        &limit_spec("E117-2", Side::Buy, 100, 10_000),
        "VE117-2",
        20,
        21,
    );
    let g2 = orch
        .register_bracket(
            e2,
            limit_spec("TP117-2", Side::Sell, 100, 10_500),
            limit_spec("SL117-2", Side::Sell, 100, 9_500),
            TriggerPolicy::OnFullFill,
            OcoCancelPolicy::OnFirstFill,
        )
        .expect("b2");
    client_fill(&mut reg, e2, "EX117-2", 100, 10_000, 22);
    let _ = step_client(&mut orch, &reg, e2, 22);
    let tp2 = client_send_and_ack(
        &mut reg,
        &limit_spec("TP117-2", Side::Sell, 100, 10_500),
        "VTP117-2",
        23,
        24,
    );
    let sl2 = client_send_and_ack(
        &mut reg,
        &limit_spec("SL117-2", Side::Sell, 100, 9_500),
        "VSL117-2",
        25,
        26,
    );
    orch.bind_triggered_leg(g2, LegRole::TakeProfit, tp2)
        .expect("bind tp2");
    orch.bind_triggered_leg(g2, LegRole::StopLoss, sl2)
        .expect("bind sl2");
    let cxl2 = orch
        .cancel_group(g2, Timestamp(27))
        .expect("cancel_group 2");
    let sl2_cxl = cxl2
        .actions
        .iter()
        .find_map(|a| match *a {
            ContingentAction::CancelOrder {
                role: LegRole::StopLoss,
                req_cl_ord_id,
                ..
            } => Some(req_cl_ord_id),
            _ => None,
        })
        .expect("sl2 cxl");
    client_fill(&mut reg, tp2, "EX117-2TP", 100, 10_500, 28);
    let _ = step_client(&mut orch, &reg, tp2, 28);
    client_send_and_ack_cancel(&mut reg, sl2, sl2_cxl, 29, 30);
    let end2 = step_client(&mut orch, &reg, sl2, 30);
    assert_eq!(
        orch.get_group(g2).expect("g2").status,
        GroupStatus::Completed
    );
    assert!(
        end2.events
            .iter()
            .any(|e| matches!(e, ContingentEvent::GroupCompleted { group_id } if *group_id == g2))
    );

    // 1c. Bracket cancel_group where TP had filled 30 before cancel and SL cancels -> UnprotectedPosition.
    let e3 = client_send_and_ack(
        &mut reg,
        &limit_spec("E117-3", Side::Buy, 100, 10_000),
        "VE117-3",
        40,
        41,
    );
    let g3 = orch
        .register_bracket(
            e3,
            limit_spec("TP117-3", Side::Sell, 100, 10_500),
            limit_spec("SL117-3", Side::Sell, 100, 9_500),
            TriggerPolicy::OnFullFill,
            OcoCancelPolicy::OnFullFill,
        )
        .expect("b3");
    client_fill(&mut reg, e3, "EX117-3", 100, 10_000, 42);
    let _ = step_client(&mut orch, &reg, e3, 42);
    let tp3 = client_send_and_ack(
        &mut reg,
        &limit_spec("TP117-3", Side::Sell, 100, 10_500),
        "VTP117-3",
        43,
        44,
    );
    let sl3 = client_send_and_ack(
        &mut reg,
        &limit_spec("SL117-3", Side::Sell, 100, 9_500),
        "VSL117-3",
        45,
        46,
    );
    orch.bind_triggered_leg(g3, LegRole::TakeProfit, tp3)
        .expect("bind tp3");
    orch.bind_triggered_leg(g3, LegRole::StopLoss, sl3)
        .expect("bind sl3");
    client_fill(&mut reg, tp3, "EX117-3TP", 30, 10_500, 47);
    let _ = step_client(&mut orch, &reg, tp3, 47);
    let cxl3 = orch
        .cancel_group(g3, Timestamp(48))
        .expect("cancel_group 3");
    for act in &cxl3.actions {
        if let ContingentAction::CancelOrder {
            order_key,
            req_cl_ord_id,
            ..
        } = *act
        {
            client_send_and_ack_cancel(&mut reg, order_key, req_cl_ord_id, 49, 50);
            let _ = step_client(&mut orch, &reg, order_key, 50);
        }
    }
    assert_eq!(
        orch.get_group(g3).expect("g3").status,
        GroupStatus::UnprotectedPosition
    );

    // 2. OTO OnFirstFill: entry fills 10, child goes live, entry busts to 0, child fills 10
    //    before cancel lands, entry cancels -> UnprotectedPosition (not Completed).
    let e4 = client_send_and_ack(
        &mut reg,
        &limit_spec("E117-4", Side::Buy, 100, 10_000),
        "VE117-4",
        60,
        61,
    );
    let g4 = orch
        .register_oto(
            e4,
            limit_spec("C117-4", Side::Sell, 100, 10_500),
            TriggerPolicy::OnFirstFill,
        )
        .expect("oto 4");
    client_fill(&mut reg, e4, "EX117-4", 10, 10_000, 62);
    let trig4 = step_client(&mut orch, &reg, e4, 62);
    let spec4 = match &trig4.actions[0] {
        ContingentAction::SubmitOrder { spec, .. } => **spec,
        other => panic!("expected SubmitOrder, got {other:?}"),
    };
    let c4 = client_send_and_ack(&mut reg, &spec4, "VC117-4", 63, 64);
    orch.bind_triggered_leg(g4, LegRole::Child, c4)
        .expect("bind c4");
    let _ = reg
        .apply(
            ClientInput::OnTradeCancel {
                target: OrderRef::Key(e4),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                exec_id: ExecId::try_new(b"BUST117-4").unwrap(),
                exec_ref_id: ExecId::try_new(b"EX117-4").unwrap(),
                rev_num: None,
                reported_cum: None,
                reported_leaves: None,
                reported_status: None,
                freshness_proven: false,
                predecessor_proven: false,
                ts: Timestamp(65),
            },
            &mut buf,
        )
        .expect("bust e4");
    let _ = step_client(&mut orch, &reg, e4, 65);
    // Child fills 10 before cancel lands -> orchestrator cancels entry.
    client_fill(&mut reg, c4, "EX117-4C", 10, 10_500, 66);
    let cxl_e4_step = step_client(&mut orch, &reg, c4, 66);
    let e4_cxl_id = match cxl_e4_step.actions[0] {
        ContingentAction::CancelOrder {
            role: LegRole::Entry,
            req_cl_ord_id,
            ..
        } => req_cl_ord_id,
        ref other => panic!("expected CancelOrder(Entry), got {other:?}"),
    };
    client_send_and_ack_cancel(&mut reg, e4, e4_cxl_id, 67, 68);
    let end4 = step_client(&mut orch, &reg, e4, 68);
    assert_eq!(
        orch.get_group(g4).expect("g4").status,
        GroupStatus::UnprotectedPosition
    );
    assert!(end4.events.iter().any(|ev| matches!(
        ev,
        ContingentEvent::UnprotectedPosition {
            group_id,
            entry_key,
            executed_qty,
        } if *group_id == g4 && *entry_key == e4 && executed_qty.mantissa() == 0
    )));
}

#[test]
fn issue_118_resize_order_carries_clamped_display_and_min_qty() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(16, [0xB8; 16])).expect("reg");
    let mut orch = ContingentOrchestrator::new();
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];

    let e = client_send_and_ack(
        &mut reg,
        &limit_spec("E118", Side::Buy, 100, 10_000),
        "VE118",
        1,
        2,
    );
    let mut child_bp = limit_spec("C118", Side::Sell, 100, 10_500);
    child_bp.display_qty = Some(nz_qty(50));
    child_bp.min_qty = Some(nz_qty(40));
    let gid = orch
        .register_oto(e, child_bp, TriggerPolicy::OnFirstFill)
        .expect("register oto");

    // Entry fills 60 -> child submitted with qty=60, display=50, min=40.
    client_fill(&mut reg, e, "EX118-1", 60, 10_000, 3);
    let trig = step_client(&mut orch, &reg, e, 3);
    let spec = match &trig.actions[0] {
        ContingentAction::SubmitOrder { spec, .. } => **spec,
        other => panic!("expected SubmitOrder, got {other:?}"),
    };
    assert_eq!(spec.qty, nz_qty(60));
    assert_eq!(spec.display_qty, Some(nz_qty(50)));
    assert_eq!(spec.min_qty, Some(nz_qty(40)));
    let c = client_send_and_ack(&mut reg, &spec, "VC118", 4, 5);
    orch.bind_triggered_leg(gid, LegRole::Child, c)
        .expect("bind c");
    let _ = step_client(&mut orch, &reg, c, 5);

    // Entry fills 40 more (cum=100) -> ResizeOrder(100, Keep, Keep) -> apply directly.
    client_fill(&mut reg, e, "EX118-2", 40, 10_000, 6);
    let r1 = step_client(&mut orch, &reg, e, 6);
    let (req1, q1, d1, m1) = match r1.actions[0] {
        ContingentAction::ResizeOrder {
            req_cl_ord_id,
            new_qty,
            new_display_qty,
            new_min_qty,
            ..
        } => (req_cl_ord_id, new_qty, new_display_qty, new_min_qty),
        ref other => panic!("expected ResizeOrder, got {other:?}"),
    };
    assert_eq!(q1, nz_qty(100));
    assert_eq!(d1, FieldUpdate::Keep);
    assert_eq!(m1, FieldUpdate::Keep);
    let _ = reg
        .apply(
            ClientInput::SendReplace {
                target: OrderRef::Key(c),
                req_cl_ord_id: req1,
                new_qty: q1,
                new_limit_px: FieldUpdate::Keep,
                new_stop_px: FieldUpdate::Keep,
                new_expire_at: FieldUpdate::Keep,
                new_display_qty: d1,
                new_min_qty: m1,
                new_price_spec: FieldUpdate::Keep,
                ts: Timestamp(7),
            },
            &mut buf,
        )
        .expect("send replace 100");
    let _ = reg
        .apply(
            ClientInput::OnReplaced {
                target: OrderRef::Key(c),
                cl_ord_id: Some(req1),
                req_cl_ord_id: Some(req1),
                venue_order_id: None,
                obs_boundary: None,
                unsolicited: false,
                new_venue_order_id: None,
                resets_cum_baseline: false,
                new_qty: nz_qty(100),
                new_limit_px: FieldUpdate::Keep,
                new_stop_px: FieldUpdate::Keep,
                new_expire_at: FieldUpdate::Keep,
                new_display_qty: FieldUpdate::Keep,
                new_min_qty: FieldUpdate::Keep,
                new_price_spec: FieldUpdate::Keep,
                ts: Timestamp(8),
            },
            &mut buf,
        )
        .expect("on replaced 100");
    let _ = step_client(&mut orch, &reg, c, 8);

    // Bust the 60 fill -> entry cum=40 -> ResizeOrder(40, Set(40), Keep) must apply directly!
    let _ = reg
        .apply(
            ClientInput::OnTradeCancel {
                target: OrderRef::Key(e),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                exec_id: ExecId::try_new(b"BUST118-1").unwrap(),
                exec_ref_id: ExecId::try_new(b"EX118-1").unwrap(),
                rev_num: None,
                reported_cum: None,
                reported_leaves: None,
                reported_status: None,
                freshness_proven: false,
                predecessor_proven: false,
                ts: Timestamp(9),
            },
            &mut buf,
        )
        .expect("bust 60");
    let r2 = step_client(&mut orch, &reg, e, 9);
    let (req2, q2, d2, m2) = match r2.actions[0] {
        ContingentAction::ResizeOrder {
            req_cl_ord_id,
            new_qty,
            new_display_qty,
            new_min_qty,
            ..
        } => (req_cl_ord_id, new_qty, new_display_qty, new_min_qty),
        ref other => panic!("expected ResizeOrder(40), got {other:?}"),
    };
    assert_eq!(q2, nz_qty(40));
    assert_eq!(d2, FieldUpdate::Set(nz_qty(40)));
    assert_eq!(m2, FieldUpdate::Keep);

    // Forward directly to SendReplace without any extra host clamping logic!
    let _ = reg
        .apply(
            ClientInput::SendReplace {
                target: OrderRef::Key(c),
                req_cl_ord_id: req2,
                new_qty: q2,
                new_limit_px: FieldUpdate::Keep,
                new_stop_px: FieldUpdate::Keep,
                new_expire_at: FieldUpdate::Keep,
                new_display_qty: d2,
                new_min_qty: m2,
                new_price_spec: FieldUpdate::Keep,
                ts: Timestamp(10),
            },
            &mut buf,
        )
        .expect("clamped ResizeOrder must be accepted by ClientRegistry::SendReplace");
}

#[test]
fn issue_125_serialize_contingent_exit_resizes_while_replace_is_pending() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(32, [0xC5; 16])).expect("reg");
    let mut orch = ContingentOrchestrator::new();
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];

    // 1. OTO: entry fills 10 -> child 10 -> entry fills +20 (ResizeOrder(30) in flight) ->
    //    entry fills +20 while 30 is pending -> NO second ResizeOrder while pending ->
    //    once 30 is acknowledged, ONE ResizeOrder(50) is emitted and accepted by ClientRegistry.
    let e1 = client_send_and_ack(
        &mut reg,
        &limit_spec("E125-OTO", Side::Buy, 100, 10_000),
        "VE125-1",
        1,
        2,
    );
    let g1 = orch
        .register_oto(
            e1,
            limit_spec("C125-OTO", Side::Sell, 100, 10_500),
            TriggerPolicy::OnFirstFill,
        )
        .expect("register oto");

    client_fill(&mut reg, e1, "EX125-1A", 10, 10_000, 3);
    let trig1 = step_client(&mut orch, &reg, e1, 3);
    assert_eq!(trig1.actions.len(), 1);
    let c1 = client_send_and_ack(
        &mut reg,
        &limit_spec("C125-OTO", Side::Sell, 10, 10_500),
        "VC125-1",
        4,
        5,
    );
    orch.bind_triggered_leg(g1, LegRole::Child, c1)
        .expect("bind child");

    // Entry fills +20 (cum=30) -> emits ResizeOrder(30).
    client_fill(&mut reg, e1, "EX125-1B", 20, 10_000, 6);
    let r30 = step_client(&mut orch, &reg, e1, 6);
    assert_eq!(r30.actions.len(), 1);
    let req30 = match &r30.actions[0] {
        ContingentAction::ResizeOrder {
            order_key,
            req_cl_ord_id,
            new_qty,
            ..
        } => {
            assert_eq!(*order_key, c1);
            assert_eq!(*new_qty, nz_qty(30));
            *req_cl_ord_id
        }
        other => panic!("expected ResizeOrder(30), got {other:?}"),
    };

    // Forward ResizeOrder(30) to ClientRegistry and feed PendingReplace view back to orch.
    let _ = reg
        .apply(
            ClientInput::SendReplace {
                req_cl_ord_id: req30,
                target: OrderRef::Key(c1),
                new_qty: nz_qty(30),
                new_limit_px: FieldUpdate::Keep,
                new_stop_px: FieldUpdate::Keep,
                new_expire_at: FieldUpdate::Keep,
                new_display_qty: FieldUpdate::Keep,
                new_min_qty: FieldUpdate::Keep,
                new_price_spec: FieldUpdate::Keep,
                ts: Timestamp(7),
            },
            &mut buf,
        )
        .expect("send replace 30");
    let pend30 = step_client(&mut orch, &reg, c1, 7);
    assert!(pend30.actions.is_empty());

    // Entry fills +20 (cum=50) while replace 30 is STILL pending -> must NOT emit ResizeOrder(50).
    client_fill(&mut reg, e1, "EX125-1C", 20, 10_000, 8);
    let while_pending = step_client(&mut orch, &reg, e1, 8);
    assert!(
        while_pending.actions.is_empty(),
        "must not emit second ResizeOrder while replace 30 is pending: {while_pending:?}"
    );
    assert_eq!(
        orch.get_group(g1).expect("g1").legs[1].resize_requested_qty,
        Some(nz_qty(30))
    );

    // Venue acknowledges replace 30 -> orch immediately emits ONE ResizeOrder(50).
    let _ = reg
        .apply(
            ClientInput::OnReplaced {
                target: OrderRef::Key(c1),
                cl_ord_id: Some(req30),
                venue_order_id: None,
                obs_boundary: None,
                req_cl_ord_id: Some(req30),
                unsolicited: false,
                new_venue_order_id: None,
                new_qty: nz_qty(30),
                new_limit_px: FieldUpdate::Keep,
                new_stop_px: FieldUpdate::Keep,
                new_expire_at: FieldUpdate::Keep,
                new_display_qty: FieldUpdate::Keep,
                new_min_qty: FieldUpdate::Keep,
                new_price_spec: FieldUpdate::Keep,
                resets_cum_baseline: false,
                ts: Timestamp(9),
            },
            &mut buf,
        )
        .expect("ack replace 30");
    let after_ack = step_client(&mut orch, &reg, c1, 9);
    assert_eq!(after_ack.actions.len(), 1);
    let req50 = match &after_ack.actions[0] {
        ContingentAction::ResizeOrder {
            order_key,
            req_cl_ord_id,
            new_qty,
            ..
        } => {
            assert_eq!(*order_key, c1);
            assert_eq!(*new_qty, nz_qty(50));
            *req_cl_ord_id
        }
        other => panic!("expected ResizeOrder(50), got {other:?}"),
    };
    let _ = reg
        .apply(
            ClientInput::SendReplace {
                req_cl_ord_id: req50,
                target: OrderRef::Key(c1),
                new_qty: nz_qty(50),
                new_limit_px: FieldUpdate::Keep,
                new_stop_px: FieldUpdate::Keep,
                new_expire_at: FieldUpdate::Keep,
                new_display_qty: FieldUpdate::Keep,
                new_min_qty: FieldUpdate::Keep,
                new_price_spec: FieldUpdate::Keep,
                ts: Timestamp(10),
            },
            &mut buf,
        )
        .expect("ClientRegistry must accept follow-up SendReplace(50)");

    // 2. Bracket: same pending-replace serialization + rejection attributed to 30 before retrying 50.
    let e2 = client_send_and_ack(
        &mut reg,
        &limit_spec("E125-BRK", Side::Buy, 100, 10_000),
        "VE125-2",
        20,
        21,
    );
    let g2 = orch
        .register_bracket(
            e2,
            limit_spec("TP125-BRK", Side::Sell, 100, 10_500),
            limit_spec("SL125-BRK", Side::Sell, 100, 9_500),
            TriggerPolicy::OnFirstFill,
            OcoCancelPolicy::OnFirstFill,
        )
        .expect("register bracket");
    client_fill(&mut reg, e2, "EX125-2A", 10, 10_000, 22);
    let _ = step_client(&mut orch, &reg, e2, 22);
    let tp2 = client_send_and_ack(
        &mut reg,
        &limit_spec("TP125-BRK", Side::Sell, 10, 10_500),
        "VTP125-2",
        23,
        24,
    );
    let sl2 = client_send_and_ack(
        &mut reg,
        &limit_spec("SL125-BRK", Side::Sell, 10, 9_500),
        "VSL125-2",
        23,
        24,
    );
    orch.bind_triggered_leg(g2, LegRole::TakeProfit, tp2)
        .expect("bind tp2");
    orch.bind_triggered_leg(g2, LegRole::StopLoss, sl2)
        .expect("bind sl2");

    // Entry fills +20 -> ResizeOrder(30) for TP and SL.
    client_fill(&mut reg, e2, "EX125-2B", 20, 10_000, 25);
    let br30 = step_client(&mut orch, &reg, e2, 25);
    assert_eq!(br30.actions.len(), 2);
    let mut tp_req30 = None;
    for act in &br30.actions {
        if let ContingentAction::ResizeOrder {
            order_key,
            req_cl_ord_id,
            new_qty,
            ..
        } = act
        {
            assert_eq!(*new_qty, nz_qty(30));
            if *order_key == tp2 {
                tp_req30 = Some(*req_cl_ord_id);
            }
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
                        ts: Timestamp(26),
                    },
                    &mut buf,
                )
                .expect("send replace 30");
            let _ = step_client(&mut orch, &reg, *order_key, 26);
        }
    }

    // Entry fills +20 (cum=50) while both exits are pending -> no actions emitted.
    client_fill(&mut reg, e2, "EX125-2C", 20, 10_000, 27);
    let br_pend = step_client(&mut orch, &reg, e2, 27);
    assert!(br_pend.actions.is_empty());

    // Reject TP's 30 replace -> ResizeRejected reports requested_qty=30 and emits ResizeOrder(50).
    let _ = reg
        .apply(
            ClientInput::OnCancelReject {
                target: OrderRef::Key(tp2),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                req_cl_ord_id: tp_req30.expect("tp req"),
                response_to: CxlRejResponseTo::CancelReplace,
                reason: CxlRejReason::Other,
                reported_status: None,
                venue_code: 0,
                ts: Timestamp(28),
            },
            &mut buf,
        )
        .expect("reject tp replace 30");
    let br_rej = step_client(&mut orch, &reg, tp2, 28);
    assert!(br_rej.events.iter().any(|ev| matches!(
        ev,
        ContingentEvent::ResizeRejected {
            role: LegRole::TakeProfit,
            requested_qty,
            ..
        } if *requested_qty == nz_qty(30)
    )));
    assert_eq!(br_rej.actions.len(), 1);
    assert!(matches!(
        br_rej.actions[0],
        ContingentAction::ResizeOrder {
            role: LegRole::TakeProfit,
            order_key,
            new_qty,
            ..
        } if order_key == tp2 && new_qty == nz_qty(50)
    ));
}

#[test]
fn issue_127_terminal_coverage_flat_groups_and_deduped_over_execution() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(64, [0xC7; 16])).expect("reg");
    let mut orch = ContingentOrchestrator::new();
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];

    // 1a. Bracket with partial TP (entry=10, TP=5, SL=10): SL fills 10, TP cancels -> Completed
    //     for all TriggerPolicy x OcoCancelPolicy combinations.
    let mut ts = 1u64;
    for (idx, (trig_pol, oco_pol)) in [
        (TriggerPolicy::OnFullFill, OcoCancelPolicy::OnFirstFill),
        (TriggerPolicy::OnFullFill, OcoCancelPolicy::OnFullFill),
        (TriggerPolicy::OnFirstFill, OcoCancelPolicy::OnFirstFill),
        (TriggerPolicy::OnFirstFill, OcoCancelPolicy::OnFullFill),
    ]
    .into_iter()
    .enumerate()
    {
        let e = client_send_and_ack(
            &mut reg,
            &limit_spec(&format!("E127-1A-{idx}"), Side::Buy, 10, 10_000),
            &format!("VE127-1A-{idx}"),
            ts,
            ts + 1,
        );
        ts += 2;
        let g = orch
            .register_bracket(
                e,
                limit_spec(&format!("TP127-1A-{idx}"), Side::Sell, 5, 10_500),
                limit_spec(&format!("SL127-1A-{idx}"), Side::Sell, 10, 9_500),
                trig_pol,
                oco_pol,
            )
            .expect("register bracket");
        client_fill(&mut reg, e, &format!("EX127-1A-E-{idx}"), 10, 10_000, ts);
        let trig = step_client(&mut orch, &reg, e, ts);
        ts += 1;
        assert_eq!(trig.actions.len(), 2);
        let tp_spec = match &trig.actions[0] {
            ContingentAction::SubmitOrder { spec, .. } => **spec,
            other => panic!("expected TP SubmitOrder, got {other:?}"),
        };
        let sl_spec = match &trig.actions[1] {
            ContingentAction::SubmitOrder { spec, .. } => **spec,
            other => panic!("expected SL SubmitOrder, got {other:?}"),
        };
        let tp = client_send_and_ack(&mut reg, &tp_spec, &format!("VTP127-1A-{idx}"), ts, ts + 1);
        ts += 2;
        let sl = client_send_and_ack(&mut reg, &sl_spec, &format!("VSL127-1A-{idx}"), ts, ts + 1);
        ts += 2;
        orch.bind_triggered_leg(g, LegRole::TakeProfit, tp)
            .expect("bind tp");
        orch.bind_triggered_leg(g, LegRole::StopLoss, sl)
            .expect("bind sl");

        // SL fills 10 -> CancelOrder(TakeProfit).
        client_fill(&mut reg, sl, &format!("EX127-1A-SL-{idx}"), 10, 9_500, ts);
        let sl_step = step_client(&mut orch, &reg, sl, ts);
        ts += 1;
        let tp_cxl_id = match sl_step.actions[0] {
            ContingentAction::CancelOrder {
                role: LegRole::TakeProfit,
                req_cl_ord_id,
                ..
            } => req_cl_ord_id,
            ref other => panic!("expected CancelOrder(TakeProfit), got {other:?}"),
        };
        client_send_and_ack_cancel(&mut reg, tp, tp_cxl_id, ts, ts + 1);
        let end = step_client(&mut orch, &reg, tp, ts + 1);
        ts += 2;
        assert_eq!(
            orch.get_group(g).expect("g").status,
            GroupStatus::Completed,
            "combo {idx} must end Completed"
        );
        assert!(end.events.iter().any(
            |ev| matches!(ev, ContingentEvent::GroupCompleted { group_id } if *group_id == g)
        ));
        assert!(
            !end.events
                .iter()
                .any(|ev| matches!(ev, ContingentEvent::UnprotectedPosition { .. }))
        );
    }

    // 1b. OTO OnFullFill: entry=10, child blueprint=20 -> child fills 20 -> Completed.
    let e_oto = client_send_and_ack(
        &mut reg,
        &limit_spec("E127-1B", Side::Buy, 10, 10_000),
        "VE127-1B",
        ts,
        ts + 1,
    );
    ts += 2;
    let g_oto = orch
        .register_oto(
            e_oto,
            limit_spec("C127-1B", Side::Sell, 20, 10_500),
            TriggerPolicy::OnFullFill,
        )
        .expect("register oto");
    client_fill(&mut reg, e_oto, "EX127-1B-E", 10, 10_000, ts);
    let trig_oto = step_client(&mut orch, &reg, e_oto, ts);
    ts += 1;
    let c_spec = match &trig_oto.actions[0] {
        ContingentAction::SubmitOrder { spec, .. } => **spec,
        other => panic!("expected Child SubmitOrder, got {other:?}"),
    };
    assert_eq!(c_spec.qty, nz_qty(20));
    let c_oto = client_send_and_ack(&mut reg, &c_spec, "VC127-1B", ts, ts + 1);
    ts += 2;
    orch.bind_triggered_leg(g_oto, LegRole::Child, c_oto)
        .expect("bind child");
    client_fill(&mut reg, c_oto, "EX127-1B-C", 20, 10_500, ts);
    let end_oto = step_client(&mut orch, &reg, c_oto, ts);
    ts += 1;
    assert_eq!(
        orch.get_group(g_oto).expect("g_oto").status,
        GroupStatus::Completed
    );
    assert!(end_oto.events.iter().any(
        |ev| matches!(ev, ContingentEvent::GroupCompleted { group_id } if *group_id == g_oto)
    ));

    // 2. Flat bracket after cancel_group + entry fill + bust (entry_cum=2, exits_cum=2 -> Completed).
    let e2 = client_send_and_ack(
        &mut reg,
        &limit_spec("E127-2", Side::Buy, 20, 10_000),
        "VE127-2",
        ts,
        ts + 1,
    );
    ts += 2;
    let g2 = orch
        .register_bracket(
            e2,
            limit_spec("TP127-2", Side::Sell, 20, 10_500),
            limit_spec("SL127-2", Side::Sell, 20, 9_500),
            TriggerPolicy::OnFirstFill,
            OcoCancelPolicy::OnFirstFill,
        )
        .expect("register bracket 2");
    client_fill(&mut reg, e2, "EX127-2-A", 3, 10_000, ts);
    let trig2 = step_client(&mut orch, &reg, e2, ts);
    ts += 1;
    let tp2_spec = match &trig2.actions[0] {
        ContingentAction::SubmitOrder { spec, .. } => **spec,
        other => panic!("expected TP SubmitOrder, got {other:?}"),
    };
    let sl2_spec = match &trig2.actions[1] {
        ContingentAction::SubmitOrder { spec, .. } => **spec,
        other => panic!("expected SL SubmitOrder, got {other:?}"),
    };
    let tp2 = client_send_and_ack(&mut reg, &tp2_spec, "VTP127-2", ts, ts + 1);
    ts += 2;
    let sl2 = client_send_and_ack(&mut reg, &sl2_spec, "VSL127-2", ts, ts + 1);
    ts += 2;
    orch.bind_triggered_leg(g2, LegRole::TakeProfit, tp2)
        .expect("bind tp2");
    orch.bind_triggered_leg(g2, LegRole::StopLoss, sl2)
        .expect("bind sl2");

    // Bust Entry 3 (cum=0) -> Cancel TP and SL.
    let _ = reg
        .apply(
            ClientInput::OnTradeCancel {
                target: OrderRef::Key(e2),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                exec_id: ExecId::try_new(b"BUST127-2A").unwrap(),
                exec_ref_id: ExecId::try_new(b"EX127-2-A").unwrap(),
                rev_num: None,
                reported_cum: None,
                reported_leaves: None,
                reported_status: None,
                freshness_proven: false,
                predecessor_proven: false,
                ts: Timestamp(ts),
            },
            &mut buf,
        )
        .expect("bust e2 3");
    let bust_step = step_client(&mut orch, &reg, e2, ts);
    ts += 1;
    let mut tp2_cxl = None;
    let mut sl2_cxl = None;
    for act in &bust_step.actions {
        if let ContingentAction::CancelOrder {
            role,
            req_cl_ord_id,
            ..
        } = *act
        {
            match role {
                LegRole::TakeProfit => tp2_cxl = Some(req_cl_ord_id),
                LegRole::StopLoss => sl2_cxl = Some(req_cl_ord_id),
                _ => {}
            }
        }
    }
    client_send_and_ack_cancel(&mut reg, sl2, sl2_cxl.expect("sl2 cxl"), ts, ts + 1);
    let _ = step_client(&mut orch, &reg, sl2, ts + 1);
    ts += 2;

    // cancel_group -> Cancel Entry.
    let cxl_grp = orch.cancel_group(g2, Timestamp(ts)).expect("cancel_group");
    ts += 1;
    let e2_cxl = cxl_grp
        .actions
        .iter()
        .find_map(|a| match *a {
            ContingentAction::CancelOrder {
                role: LegRole::Entry,
                req_cl_ord_id,
                ..
            } => Some(req_cl_ord_id),
            _ => None,
        })
        .expect("entry cxl");

    // Fill Entry 2 and Entry 8 before cancel lands, fill TP 2, cancel-ack Entry, bust Entry 8.
    client_fill(&mut reg, e2, "EX127-2-B", 2, 10_000, ts);
    let _ = step_client(&mut orch, &reg, e2, ts);
    ts += 1;
    client_fill(&mut reg, e2, "EX127-2-C", 8, 10_000, ts);
    let _ = step_client(&mut orch, &reg, e2, ts);
    ts += 1;
    client_fill(&mut reg, tp2, "EX127-2-TP", 2, 10_500, ts);
    let _ = step_client(&mut orch, &reg, tp2, ts);
    ts += 1;
    client_send_and_ack_cancel(&mut reg, e2, e2_cxl, ts, ts + 1);
    let _ = step_client(&mut orch, &reg, e2, ts + 1);
    ts += 2;
    let _ = reg
        .apply(
            ClientInput::OnTradeCancel {
                target: OrderRef::Key(e2),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                exec_id: ExecId::try_new(b"BUST127-2C").unwrap(),
                exec_ref_id: ExecId::try_new(b"EX127-2-C").unwrap(),
                rev_num: None,
                reported_cum: None,
                reported_leaves: None,
                reported_status: None,
                freshness_proven: false,
                predecessor_proven: false,
                ts: Timestamp(ts),
            },
            &mut buf,
        )
        .expect("bust e2 8");
    let _ = step_client(&mut orch, &reg, e2, ts);
    ts += 1;
    client_send_and_ack_cancel(&mut reg, tp2, tp2_cxl.expect("tp2 cxl"), ts, ts + 1);
    let end2 = step_client(&mut orch, &reg, tp2, ts + 1);
    ts += 2;
    assert_eq!(
        orch.get_group(g2).expect("g2").status,
        GroupStatus::Completed
    );
    assert!(
        end2.events.iter().any(
            |ev| matches!(ev, ContingentEvent::GroupCompleted { group_id } if *group_id == g2)
        )
    );
    assert!(
        !end2
            .events
            .iter()
            .any(|ev| matches!(ev, ContingentEvent::UnprotectedPosition { .. }))
    );

    // 3a. OTO over-execution deduplicated across interim bust and terminal child cancel ack.
    let e3 = client_send_and_ack(
        &mut reg,
        &limit_spec("E127-3", Side::Buy, 10, 10_000),
        "VE127-3",
        ts,
        ts + 1,
    );
    ts += 2;
    let g3 = orch
        .register_oto(
            e3,
            limit_spec("C127-3", Side::Sell, 10, 10_500),
            TriggerPolicy::OnFirstFill,
        )
        .expect("register oto 3");
    client_fill(&mut reg, e3, "EX127-3-E", 8, 10_000, ts);
    let trig3 = step_client(&mut orch, &reg, e3, ts);
    ts += 1;
    let c3_spec = match &trig3.actions[0] {
        ContingentAction::SubmitOrder { spec, .. } => **spec,
        other => panic!("expected Child SubmitOrder, got {other:?}"),
    };
    let c3 = client_send_and_ack(&mut reg, &c3_spec, "VC127-3", ts, ts + 1);
    ts += 2;
    orch.bind_triggered_leg(g3, LegRole::Child, c3)
        .expect("bind c3");
    client_fill(&mut reg, c3, "EX127-3-C", 6, 10_500, ts);
    let _ = step_client(&mut orch, &reg, c3, ts);
    ts += 1;
    // Entry canceled by venue, then its 8-fill is busted to 0.
    client_send_and_ack_cancel(&mut reg, e3, cl("CXL127-3E"), ts, ts + 1);
    let _ = step_client(&mut orch, &reg, e3, ts + 1);
    ts += 2;
    let _ = reg
        .apply(
            ClientInput::OnTradeCancel {
                target: OrderRef::Key(e3),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                exec_id: ExecId::try_new(b"BUST127-3E").unwrap(),
                exec_ref_id: ExecId::try_new(b"EX127-3-E").unwrap(),
                rev_num: None,
                reported_cum: None,
                reported_leaves: None,
                reported_status: None,
                freshness_proven: false,
                predecessor_proven: false,
                ts: Timestamp(ts),
            },
            &mut buf,
        )
        .expect("bust e3");
    let bust3 = step_client(&mut orch, &reg, e3, ts);
    ts += 1;
    let c3_cxl = match bust3.actions[0] {
        ContingentAction::CancelOrder {
            role: LegRole::Child,
            req_cl_ord_id,
            ..
        } => req_cl_ord_id,
        ref other => panic!("expected CancelOrder(Child), got {other:?}"),
    };
    let interim_unprot = bust3
        .events
        .iter()
        .filter(|ev| {
            matches!(
                ev,
                ContingentEvent::UnprotectedPosition {
                    group_id,
                    executed_qty,
                    ..
                } if *group_id == g3 && executed_qty.mantissa() == 0
            )
        })
        .count();
    assert_eq!(interim_unprot, 1);

    // Child cancel acked -> terminal UnprotectedPosition, must NOT emit duplicate event.
    client_send_and_ack_cancel(&mut reg, c3, c3_cxl, ts, ts + 1);
    let end3 = step_client(&mut orch, &reg, c3, ts + 1);
    ts += 2;
    assert_eq!(
        orch.get_group(g3).expect("g3").status,
        GroupStatus::UnprotectedPosition
    );
    assert!(
        !end3
            .events
            .iter()
            .any(|ev| matches!(ev, ContingentEvent::UnprotectedPosition { .. })),
        "terminal check must not re-emit duplicate UnprotectedPosition: {:?}",
        end3.events
    );

    // 3b. Bracket over-execution deduplicated across interim bust and terminal exit cancels.
    let e4 = client_send_and_ack(
        &mut reg,
        &limit_spec("E127-4", Side::Buy, 10, 10_000),
        "VE127-4",
        ts,
        ts + 1,
    );
    ts += 2;
    let g4 = orch
        .register_bracket(
            e4,
            limit_spec("TP127-4", Side::Sell, 10, 10_500),
            limit_spec("SL127-4", Side::Sell, 10, 9_500),
            TriggerPolicy::OnFirstFill,
            OcoCancelPolicy::OnFullFill,
        )
        .expect("register bracket 4");
    client_fill(&mut reg, e4, "EX127-4-E", 8, 10_000, ts);
    let trig4 = step_client(&mut orch, &reg, e4, ts);
    ts += 1;
    let tp4_spec = match &trig4.actions[0] {
        ContingentAction::SubmitOrder { spec, .. } => **spec,
        other => panic!("expected TP SubmitOrder, got {other:?}"),
    };
    let sl4_spec = match &trig4.actions[1] {
        ContingentAction::SubmitOrder { spec, .. } => **spec,
        other => panic!("expected SL SubmitOrder, got {other:?}"),
    };
    let tp4 = client_send_and_ack(&mut reg, &tp4_spec, "VTP127-4", ts, ts + 1);
    ts += 2;
    let sl4 = client_send_and_ack(&mut reg, &sl4_spec, "VSL127-4", ts, ts + 1);
    ts += 2;
    orch.bind_triggered_leg(g4, LegRole::TakeProfit, tp4)
        .expect("bind tp4");
    orch.bind_triggered_leg(g4, LegRole::StopLoss, sl4)
        .expect("bind sl4");
    client_fill(&mut reg, tp4, "EX127-4-TP", 6, 10_500, ts);
    let _ = step_client(&mut orch, &reg, tp4, ts);
    ts += 1;
    client_send_and_ack_cancel(&mut reg, e4, cl("CXL127-4E"), ts, ts + 1);
    let _ = step_client(&mut orch, &reg, e4, ts + 1);
    ts += 2;
    let _ = reg
        .apply(
            ClientInput::OnTradeCancel {
                target: OrderRef::Key(e4),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                exec_id: ExecId::try_new(b"BUST127-4E").unwrap(),
                exec_ref_id: ExecId::try_new(b"EX127-4-E").unwrap(),
                rev_num: None,
                reported_cum: None,
                reported_leaves: None,
                reported_status: None,
                freshness_proven: false,
                predecessor_proven: false,
                ts: Timestamp(ts),
            },
            &mut buf,
        )
        .expect("bust e4");
    let bust4 = step_client(&mut orch, &reg, e4, ts);
    ts += 1;
    let mut tp4_cxl = None;
    let mut sl4_cxl = None;
    for act in &bust4.actions {
        if let ContingentAction::CancelOrder {
            role,
            req_cl_ord_id,
            ..
        } = *act
        {
            match role {
                LegRole::TakeProfit => tp4_cxl = Some(req_cl_ord_id),
                LegRole::StopLoss => sl4_cxl = Some(req_cl_ord_id),
                _ => {}
            }
        }
    }
    assert_eq!(
        bust4
            .events
            .iter()
            .filter(|ev| matches!(ev, ContingentEvent::UnprotectedPosition { .. }))
            .count(),
        1
    );
    client_send_and_ack_cancel(&mut reg, tp4, tp4_cxl.expect("tp4 cxl"), ts, ts + 1);
    let mid4 = step_client(&mut orch, &reg, tp4, ts + 1);
    ts += 2;
    assert!(
        !mid4
            .events
            .iter()
            .any(|ev| matches!(ev, ContingentEvent::UnprotectedPosition { .. }))
    );
    client_send_and_ack_cancel(&mut reg, sl4, sl4_cxl.expect("sl4 cxl"), ts, ts + 1);
    let end4 = step_client(&mut orch, &reg, sl4, ts + 1);
    assert_eq!(
        orch.get_group(g4).expect("g4").status,
        GroupStatus::UnprotectedPosition
    );
    assert!(
        !end4
            .events
            .iter()
            .any(|ev| matches!(ev, ContingentEvent::UnprotectedPosition { .. })),
        "bracket terminal check must not re-emit duplicate UnprotectedPosition: {:?}",
        end4.events
    );
}

#[test]
fn issue_140_canceling_sibling_resizes_and_busts_per_target_budget_and_oversized_bracket() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(64, [0x40; 16])).expect("reg");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];
    let mut ts = 1u64;

    // 1a. Bracket (OnFirstFill, OnFirstFill): SL fills 1 of 10, TP cancel is confirmed,
    //     group stays CancelingSibling; entry then fills up to 30 -> SL must resize to 30.
    {
        let mut orch = ContingentOrchestrator::with_id_prefix("p140a").expect("orch");
        let e = client_send_and_ack(
            &mut reg,
            &limit_spec("E140-1A", Side::Buy, 30, 10_000),
            "VE140-1A",
            ts,
            ts + 1,
        );
        ts += 2;
        let g = orch
            .register_bracket(
                e,
                limit_spec("TP140-1A", Side::Sell, 30, 10_500),
                limit_spec("SL140-1A", Side::Sell, 30, 9_500),
                TriggerPolicy::OnFirstFill,
                OcoCancelPolicy::OnFirstFill,
            )
            .expect("register bracket");

        // Entry fills 10 -> both exits submitted at 10.
        client_fill(&mut reg, e, "EX140-1A-E1", 10, 10_000, ts);
        let trig = step_client(&mut orch, &reg, e, ts);
        ts += 1;
        assert_eq!(trig.actions.len(), 2);
        let tp_spec = match &trig.actions[0] {
            ContingentAction::SubmitOrder { spec, .. } => **spec,
            other => panic!("expected TP SubmitOrder, got {other:?}"),
        };
        let sl_spec = match &trig.actions[1] {
            ContingentAction::SubmitOrder { spec, .. } => **spec,
            other => panic!("expected SL SubmitOrder, got {other:?}"),
        };
        assert_eq!(tp_spec.qty, nz_qty(10));
        assert_eq!(sl_spec.qty, nz_qty(10));

        let tp = client_send_and_ack(&mut reg, &tp_spec, "VTP140-1A", ts, ts + 1);
        ts += 2;
        let sl = client_send_and_ack(&mut reg, &sl_spec, "VSL140-1A", ts, ts + 1);
        ts += 2;
        orch.bind_triggered_leg(g, LegRole::TakeProfit, tp)
            .expect("bind tp");
        orch.bind_triggered_leg(g, LegRole::StopLoss, sl)
            .expect("bind sl");

        // SL fills 1 of 10 -> CancelOrder(TakeProfit), group becomes CancelingSibling.
        client_fill(&mut reg, sl, "EX140-1A-SL1", 1, 9_500, ts);
        let sl_part = step_client(&mut orch, &reg, sl, ts);
        ts += 1;
        let tp_cxl = match sl_part.actions[0] {
            ContingentAction::CancelOrder {
                role: LegRole::TakeProfit,
                req_cl_ord_id,
                ..
            } => req_cl_ord_id,
            ref other => panic!("expected CancelOrder(TakeProfit), got {other:?}"),
        };
        client_send_and_ack_cancel(&mut reg, tp, tp_cxl, ts, ts + 1);
        let _ = step_client(&mut orch, &reg, tp, ts + 1);
        ts += 2;
        assert_eq!(
            orch.get_group(g).expect("g").status,
            GroupStatus::CancelingSibling
        );

        // Entry fills remaining 20 (cum=30) -> surviving SL MUST be resized to 30!
        client_fill(&mut reg, e, "EX140-1A-E2", 20, 10_000, ts);
        let grow = step_client(&mut orch, &reg, e, ts);
        ts += 1;
        assert_eq!(grow.actions.len(), 1);
        assert!(matches!(
            grow.actions[0],
            ContingentAction::ResizeOrder {
                role: LegRole::StopLoss,
                order_key,
                new_qty,
                ..
            } if order_key == sl && new_qty == nz_qty(30)
        ));
    }

    // 1b. Bracket (OnFirstFill, OnFirstFill): SL fills 6 of 10, TP cancel is confirmed,
    //     entry is busted from 10 down to 4 -> SL MUST be canceled + UnprotectedPosition emitted.
    {
        let mut orch = ContingentOrchestrator::with_id_prefix("p140b").expect("orch");
        let e = client_send_and_ack(
            &mut reg,
            &limit_spec("E140-1B", Side::Buy, 20, 10_000),
            "VE140-1B",
            ts,
            ts + 1,
        );
        ts += 2;
        let g = orch
            .register_bracket(
                e,
                limit_spec("TP140-1B", Side::Sell, 20, 10_500),
                limit_spec("SL140-1B", Side::Sell, 20, 9_500),
                TriggerPolicy::OnFirstFill,
                OcoCancelPolicy::OnFirstFill,
            )
            .expect("register bracket");

        client_fill(&mut reg, e, "EX140-1B-E1", 4, 10_000, ts);
        let trig = step_client(&mut orch, &reg, e, ts);
        ts += 1;
        let tp_spec = match &trig.actions[0] {
            ContingentAction::SubmitOrder { spec, .. } => **spec,
            other => panic!("expected TP SubmitOrder, got {other:?}"),
        };
        let sl_spec = match &trig.actions[1] {
            ContingentAction::SubmitOrder { spec, .. } => **spec,
            other => panic!("expected SL SubmitOrder, got {other:?}"),
        };
        let tp = client_send_and_ack(&mut reg, &tp_spec, "VTP140-1B", ts, ts + 1);
        ts += 2;
        let sl = client_send_and_ack(&mut reg, &sl_spec, "VSL140-1B", ts, ts + 1);
        ts += 2;
        orch.bind_triggered_leg(g, LegRole::TakeProfit, tp)
            .expect("bind tp");
        orch.bind_triggered_leg(g, LegRole::StopLoss, sl)
            .expect("bind sl");

        // Entry fills 6 more (cum=10) -> resize TP and SL to 10 and ack both.
        client_fill(&mut reg, e, "EX140-1B-E2", 6, 10_000, ts);
        let up = step_client(&mut orch, &reg, e, ts);
        ts += 1;
        assert_eq!(up.actions.len(), 2);
        for act in &up.actions {
            if let ContingentAction::ResizeOrder {
                order_key,
                req_cl_ord_id,
                new_qty,
                ..
            } = *act
            {
                let _ = reg
                    .apply(
                        ClientInput::SendReplace {
                            target: OrderRef::Key(order_key),
                            req_cl_ord_id,
                            new_qty,
                            new_limit_px: FieldUpdate::Keep,
                            new_stop_px: FieldUpdate::Keep,
                            new_display_qty: FieldUpdate::Keep,
                            new_min_qty: FieldUpdate::Keep,
                            new_price_spec: FieldUpdate::Keep,
                            new_expire_at: FieldUpdate::Keep,
                            ts: Timestamp(ts),
                        },
                        &mut buf,
                    )
                    .expect("send replace");
                let _ = reg
                    .apply(
                        ClientInput::OnReplaced {
                            target: OrderRef::Key(order_key),
                            cl_ord_id: Some(req_cl_ord_id),
                            venue_order_id: None,
                            obs_boundary: None,
                            req_cl_ord_id: Some(req_cl_ord_id),
                            unsolicited: false,
                            new_venue_order_id: None,
                            new_qty,
                            new_limit_px: FieldUpdate::Keep,
                            new_stop_px: FieldUpdate::Keep,
                            new_display_qty: FieldUpdate::Keep,
                            new_min_qty: FieldUpdate::Keep,
                            new_price_spec: FieldUpdate::Keep,
                            new_expire_at: FieldUpdate::Keep,
                            resets_cum_baseline: false,
                            ts: Timestamp(ts + 1),
                        },
                        &mut buf,
                    )
                    .expect("ack replace");
                let _ = step_client(&mut orch, &reg, order_key, ts + 1);
                ts += 2;
            }
        }

        // SL fills 6 of 10 -> TP canceled and confirmed.
        client_fill(&mut reg, sl, "EX140-1B-SL1", 6, 9_500, ts);
        let sl_step = step_client(&mut orch, &reg, sl, ts);
        ts += 1;
        let tp_cxl = match sl_step.actions[0] {
            ContingentAction::CancelOrder {
                role: LegRole::TakeProfit,
                req_cl_ord_id,
                ..
            } => req_cl_ord_id,
            ref other => panic!("expected CancelOrder(TakeProfit), got {other:?}"),
        };
        client_send_and_ack_cancel(&mut reg, tp, tp_cxl, ts, ts + 1);
        let _ = step_client(&mut orch, &reg, tp, ts + 1);
        ts += 2;
        assert_eq!(
            orch.get_group(g).expect("g").status,
            GroupStatus::CancelingSibling
        );

        // Bust the 6-lot entry fill so entry drops from 10 down to 4 (below SL's 6).
        let _ = reg
            .apply(
                ClientInput::OnTradeCancel {
                    target: OrderRef::Key(e),
                    cl_ord_id: None,
                    venue_order_id: None,
                    obs_boundary: None,
                    exec_id: ExecId::try_new(b"BUST140-1B").unwrap(),
                    exec_ref_id: ExecId::try_new(b"EX140-1B-E2").unwrap(),
                    rev_num: None,
                    reported_cum: None,
                    reported_leaves: None,
                    reported_status: None,
                    freshness_proven: false,
                    predecessor_proven: false,
                    ts: Timestamp(ts),
                },
                &mut buf,
            )
            .expect("bust entry");
        let bust = step_client(&mut orch, &reg, e, ts);
        ts += 1;
        assert!(
            bust.actions.iter().any(|act| matches!(
                act,
                ContingentAction::CancelOrder {
                    role: LegRole::StopLoss,
                    order_key,
                    ..
                } if *order_key == sl
            )),
            "surviving SL must be canceled on entry bust over-execution: {:?}",
            bust.actions
        );
        assert!(
            bust.events.iter().any(|ev| matches!(
                ev,
                ContingentEvent::UnprotectedPosition {
                    group_id,
                    executed_qty,
                    ..
                } if *group_id == g && executed_qty.mantissa() == 4
            )),
            "must emit UnprotectedPosition on entry bust over-execution: {:?}",
            bust.events
        );
    }

    // 3a. Per-target resize retry budget (#125 / #140): max_cancel_retries = 2.
    //     Reject resize to 20 twice, then entry fills to 30 -> resize to 30 gets a fresh
    //     budget of 2 retries (rejecting once emits ResizeRejected + retry, NOT ResizeFailed).
    {
        let mut orch = ContingentOrchestrator::with_config(OrchestratorConfig {
            id_prefix: String::from("r140"),
            next_group_id: Some(1),
            next_cancel_seq: Some(1),
            max_cancel_retries: 2,
        })
        .expect("orch");

        let e = client_send_and_ack(
            &mut reg,
            &limit_spec("E140-3A", Side::Buy, 50, 10_000),
            "VE140-3A",
            ts,
            ts + 1,
        );
        ts += 2;
        let g = orch
            .register_oto(
                e,
                limit_spec("C140-3A", Side::Sell, 50, 10_500),
                TriggerPolicy::OnFirstFill,
            )
            .expect("register oto");

        client_fill(&mut reg, e, "EX140-3A-1", 10, 10_000, ts);
        let trig = step_client(&mut orch, &reg, e, ts);
        ts += 1;
        let c_spec = match &trig.actions[0] {
            ContingentAction::SubmitOrder { spec, .. } => **spec,
            other => panic!("expected Child SubmitOrder, got {other:?}"),
        };
        let c = client_send_and_ack(&mut reg, &c_spec, "VC140-3A", ts, ts + 1);
        ts += 2;
        orch.bind_triggered_leg(g, LegRole::Child, c)
            .expect("bind child");

        // Entry fills to 20 -> ResizeOrder(20).
        client_fill(&mut reg, e, "EX140-3A-2", 10, 10_000, ts);
        let r20 = step_client(&mut orch, &reg, e, ts);
        ts += 1;
        assert!(matches!(
            r20.actions[0],
            ContingentAction::ResizeOrder { new_qty, .. } if new_qty == nz_qty(20)
        ));

        // Reject target 20 twice (retries 1 and 2).
        let rej1 = orch.on_resize_rejected(c, Timestamp(ts)).expect("rej1");
        ts += 1;
        assert!(rej1.events.iter().any(|ev| matches!(
            ev,
            ContingentEvent::ResizeRejected { requested_qty, .. } if *requested_qty == nz_qty(20)
        )));
        assert!(matches!(
            rej1.actions[0],
            ContingentAction::ResizeOrder { new_qty, .. } if new_qty == nz_qty(20)
        ));

        // Entry fills to 30 while retry #1 for 20 is in flight.
        client_fill(&mut reg, e, "EX140-3A-3", 10, 10_000, ts);
        let mid = step_client(&mut orch, &reg, e, ts);
        ts += 1;
        assert!(mid.actions.is_empty(), "serialized while 20 is in flight");

        // Second rejection of 20 -> emits ResizeRejected(20) and immediately emits ResizeOrder(30)
        // with a RESET retry budget (0)!
        let rej2 = orch.on_resize_rejected(c, Timestamp(ts)).expect("rej2");
        ts += 1;
        assert!(rej2.events.iter().any(|ev| matches!(
            ev,
            ContingentEvent::ResizeRejected { requested_qty, .. } if *requested_qty == nz_qty(20)
        )));
        assert_eq!(rej2.actions.len(), 1);
        assert!(matches!(
            rej2.actions[0],
            ContingentAction::ResizeOrder { new_qty, .. } if new_qty == nz_qty(30)
        ));

        // First rejection of target 30 MUST retry (ResizeRejected, NOT ResizeFailed)!
        let rej30_1 = orch.on_resize_rejected(c, Timestamp(ts)).expect("rej30_1");
        ts += 1;
        assert!(
            rej30_1.events.iter().any(|ev| matches!(
                ev,
                ContingentEvent::ResizeRejected { requested_qty, .. } if *requested_qty == nz_qty(30)
            )),
            "target 30 must get its own retry budget: {:?}",
            rej30_1.events
        );
        assert!(
            !rej30_1
                .events
                .iter()
                .any(|ev| matches!(ev, ContingentEvent::ResizeFailed { .. })),
            "target 30 must not fail on first reject"
        );
        assert_eq!(rej30_1.actions.len(), 1);
        assert!(matches!(
            rej30_1.actions[0],
            ContingentAction::ResizeOrder { new_qty, .. } if new_qty == nz_qty(30)
        ));

        // Second rejection of target 30 retries once more; third exhausts target 30's budget.
        let rej30_2 = orch.on_resize_rejected(c, Timestamp(ts)).expect("rej30_2");
        ts += 1;
        assert_eq!(rej30_2.actions.len(), 1);
        let rej30_3 = orch.on_resize_rejected(c, Timestamp(ts)).expect("rej30_3");
        ts += 1;
        assert!(rej30_3.events.iter().any(|ev| matches!(
            ev,
            ContingentEvent::ResizeFailed {
                requested_qty,
                attempts: 3,
                ..
            } if *requested_qty == nz_qty(30)
        )));
        assert!(rej30_3.actions.is_empty());
    }

    // 3e. Consistent verdict for oversized exit under OnFullFill:
    //     entry=10, exit blueprint=20 fills 20 -> Bracket ends Completed (matching OTO).
    {
        let mut orch = ContingentOrchestrator::with_id_prefix("p140e").expect("orch");
        let e = client_send_and_ack(
            &mut reg,
            &limit_spec("E140-3E", Side::Buy, 10, 10_000),
            "VE140-3E",
            ts,
            ts + 1,
        );
        ts += 2;
        let g = orch
            .register_bracket(
                e,
                limit_spec("TP140-3E", Side::Sell, 20, 10_500),
                limit_spec("SL140-3E", Side::Sell, 20, 9_500),
                TriggerPolicy::OnFullFill,
                OcoCancelPolicy::OnFullFill,
            )
            .expect("register bracket");

        client_fill(&mut reg, e, "EX140-3E-E", 10, 10_000, ts);
        let trig = step_client(&mut orch, &reg, e, ts);
        ts += 1;
        let tp_spec = match &trig.actions[0] {
            ContingentAction::SubmitOrder { spec, .. } => **spec,
            other => panic!("expected TP SubmitOrder, got {other:?}"),
        };
        let sl_spec = match &trig.actions[1] {
            ContingentAction::SubmitOrder { spec, .. } => **spec,
            other => panic!("expected SL SubmitOrder, got {other:?}"),
        };
        assert_eq!(tp_spec.qty, nz_qty(20));
        let tp = client_send_and_ack(&mut reg, &tp_spec, "VTP140-3E", ts, ts + 1);
        ts += 2;
        let sl = client_send_and_ack(&mut reg, &sl_spec, "VSL140-3E", ts, ts + 1);
        ts += 2;
        orch.bind_triggered_leg(g, LegRole::TakeProfit, tp)
            .expect("bind tp");
        orch.bind_triggered_leg(g, LegRole::StopLoss, sl)
            .expect("bind sl");

        // TP fills its full submitted blueprint (20) -> cancel SL -> Completed.
        client_fill(&mut reg, tp, "EX140-3E-TP", 20, 10_500, ts);
        let tp_done = step_client(&mut orch, &reg, tp, ts);
        ts += 1;
        let sl_cxl = match tp_done.actions[0] {
            ContingentAction::CancelOrder {
                role: LegRole::StopLoss,
                req_cl_ord_id,
                ..
            } => req_cl_ord_id,
            ref other => panic!("expected CancelOrder(StopLoss), got {other:?}"),
        };
        client_send_and_ack_cancel(&mut reg, sl, sl_cxl, ts, ts + 1);
        let end = step_client(&mut orch, &reg, sl, ts + 1);
        assert_eq!(orch.get_group(g).expect("g").status, GroupStatus::Completed);
        assert!(end.events.iter().any(
            |ev| matches!(ev, ContingentEvent::GroupCompleted { group_id } if *group_id == g)
        ));
        assert!(
            !end.events
                .iter()
                .any(|ev| matches!(ev, ContingentEvent::UnprotectedPosition { .. }))
        );
    }
}

#[test]
fn issue_147_orchestrator_bracket_events_canceling_sibling_and_no_contradictory_resize() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(128, [0xA7; 16]))
        .expect("create registry");
    let mut ts = 1u64;

    // 1. Unbound sibling disarmed when first exit closes covering/exceeding entry (#147 #1).
    for (fill_qty, expected_status, tag) in [
        (12i64, GroupStatus::UnprotectedPosition, "1A"),
        (10i64, GroupStatus::Completed, "1B"),
    ] {
        let mut orch = ContingentOrchestrator::new();
        let e = client_send_and_ack(
            &mut reg,
            &limit_spec(&format!("E147-{tag}"), Side::Buy, 10, 10_000),
            &format!("VE147-{tag}"),
            ts,
            ts + 1,
        );
        ts += 2;
        let g = orch
            .register_bracket(
                e,
                limit_spec(&format!("TP147-{tag}"), Side::Sell, 20, 10_500),
                limit_spec(&format!("SL147-{tag}"), Side::Sell, 20, 9_500),
                TriggerPolicy::OnFullFill,
                OcoCancelPolicy::OnFullFill,
            )
            .expect("register bracket");
        client_fill(&mut reg, e, &format!("EX147-{tag}-E"), 10, 10_000, ts);
        let trig = step_client(&mut orch, &reg, e, ts);
        ts += 1;
        let tp_spec = match &trig.actions[0] {
            ContingentAction::SubmitOrder { spec, .. } => **spec,
            other => panic!("expected TP SubmitOrder, got {other:?}"),
        };
        let tp = client_send_and_ack(&mut reg, &tp_spec, &format!("VTP147-{tag}"), ts, ts + 1);
        ts += 2;
        orch.bind_triggered_leg(g, LegRole::TakeProfit, tp)
            .expect("bind tp");

        // TP fills `fill_qty` (out of 20) and is canceled while SL is still unbound.
        client_fill(
            &mut reg,
            tp,
            &format!("EX147-{tag}-TP"),
            fill_qty,
            9_900,
            ts,
        );
        client_send_and_ack_cancel(
            &mut reg,
            tp,
            ClOrdId::try_new(format!("CXL147-{tag}-TP").as_bytes()).unwrap(),
            ts + 1,
            ts + 2,
        );
        let step = step_client(&mut orch, &reg, tp, ts + 2);
        ts += 3;

        let grp = orch.get_group(g).expect("g");
        assert_eq!(grp.status, expected_status, "case {tag}: {step:?}");
        assert!(grp.legs[2].is_terminal(), "unbound SL must be disarmed");
        assert_eq!(grp.legs[2].order_key, None);
        orch.purge_terminal_group(g)
            .expect("terminal group must be purgeable");
    }

    // 2. Oversized OnFullFill exit filling its blueprint emits NO UnprotectedPosition before
    //    GroupCompleted (#147 #2).
    {
        let mut orch = ContingentOrchestrator::with_config(OrchestratorConfig {
            id_prefix: String::from("c147-2"),
            next_group_id: Some(1),
            next_cancel_seq: Some(1),
            max_cancel_retries: 3,
        })
        .expect("orch");
        let e = client_send_and_ack(
            &mut reg,
            &limit_spec("E147-2", Side::Buy, 10, 10_000),
            "VE147-2",
            ts,
            ts + 1,
        );
        ts += 2;
        let g = orch
            .register_bracket(
                e,
                limit_spec("TP147-2", Side::Sell, 20, 10_500),
                limit_spec("SL147-2", Side::Sell, 20, 9_500),
                TriggerPolicy::OnFullFill,
                OcoCancelPolicy::OnFullFill,
            )
            .expect("register bracket");
        client_fill(&mut reg, e, "EX147-2-E", 10, 10_000, ts);
        let trig = step_client(&mut orch, &reg, e, ts);
        ts += 1;
        let tp_spec = match &trig.actions[0] {
            ContingentAction::SubmitOrder { spec, .. } => **spec,
            other => panic!("expected TP SubmitOrder, got {other:?}"),
        };
        let sl_spec = match &trig.actions[1] {
            ContingentAction::SubmitOrder { spec, .. } => **spec,
            other => panic!("expected SL SubmitOrder, got {other:?}"),
        };
        let tp = client_send_and_ack(&mut reg, &tp_spec, "VTP147-2", ts, ts + 1);
        ts += 2;
        let sl = client_send_and_ack(&mut reg, &sl_spec, "VSL147-2", ts, ts + 1);
        ts += 2;
        orch.bind_triggered_leg(g, LegRole::TakeProfit, tp)
            .expect("bind tp");
        orch.bind_triggered_leg(g, LegRole::StopLoss, sl)
            .expect("bind sl");

        client_fill(&mut reg, tp, "EX147-2-TP", 20, 10_500, ts);
        let tp_done = step_client(&mut orch, &reg, tp, ts);
        ts += 1;
        assert!(
            !tp_done
                .events
                .iter()
                .any(|ev| matches!(ev, ContingentEvent::UnprotectedPosition { .. })),
            "must NOT emit UnprotectedPosition before GroupCompleted: {:?}",
            tp_done.events
        );
        assert_eq!(
            orch.get_group(g).expect("g").status,
            GroupStatus::CancelingSibling
        );
        let sl_cxl = match tp_done.actions[0] {
            ContingentAction::CancelOrder {
                role: LegRole::StopLoss,
                req_cl_ord_id,
                ..
            } => req_cl_ord_id,
            ref other => panic!("expected CancelOrder(StopLoss), got {other:?}"),
        };
        client_send_and_ack_cancel(&mut reg, sl, sl_cxl, ts, ts + 1);
        let end = step_client(&mut orch, &reg, sl, ts + 1);
        ts += 2;
        assert_eq!(orch.get_group(g).expect("g").status, GroupStatus::Completed);
        assert!(end.events.iter().any(
            |ev| matches!(ev, ContingentEvent::GroupCompleted { group_id } if *group_id == g)
        ));
    }

    // 3. No extra UnprotectedPosition before DualFillAnomaly (#147 #3).
    {
        let mut orch = ContingentOrchestrator::with_config(OrchestratorConfig {
            id_prefix: String::from("c147-3"),
            next_group_id: Some(1),
            next_cancel_seq: Some(1),
            max_cancel_retries: 3,
        })
        .expect("orch");
        let e = client_send_and_ack(
            &mut reg,
            &limit_spec("E147-3", Side::Buy, 10, 10_000),
            "VE147-3",
            ts,
            ts + 1,
        );
        ts += 2;
        let g = orch
            .register_bracket(
                e,
                limit_spec("TP147-3", Side::Sell, 10, 10_500),
                limit_spec("SL147-3", Side::Sell, 10, 9_500),
                TriggerPolicy::OnFullFill,
                OcoCancelPolicy::OnFullFill,
            )
            .expect("register bracket");
        client_fill(&mut reg, e, "EX147-3-E", 10, 10_000, ts);
        let trig = step_client(&mut orch, &reg, e, ts);
        ts += 1;
        let tp_spec = match &trig.actions[0] {
            ContingentAction::SubmitOrder { spec, .. } => **spec,
            other => panic!("expected TP SubmitOrder, got {other:?}"),
        };
        let sl_spec = match &trig.actions[1] {
            ContingentAction::SubmitOrder { spec, .. } => **spec,
            other => panic!("expected SL SubmitOrder, got {other:?}"),
        };
        let tp = client_send_and_ack(&mut reg, &tp_spec, "VTP147-3", ts, ts + 1);
        ts += 2;
        let sl = client_send_and_ack(&mut reg, &sl_spec, "VSL147-3", ts, ts + 1);
        ts += 2;
        orch.bind_triggered_leg(g, LegRole::TakeProfit, tp)
            .expect("bind tp");
        orch.bind_triggered_leg(g, LegRole::StopLoss, sl)
            .expect("bind sl");

        // SL partially fills 2, then TP fills 10.
        client_fill(&mut reg, sl, "EX147-3-SL", 2, 9_500, ts);
        let _ = step_client(&mut orch, &reg, sl, ts);
        ts += 1;
        client_fill(&mut reg, tp, "EX147-3-TP", 10, 10_500, ts);
        let tp_done = step_client(&mut orch, &reg, tp, ts);
        ts += 1;
        assert!(
            !tp_done
                .events
                .iter()
                .any(|ev| matches!(ev, ContingentEvent::UnprotectedPosition { .. })),
            "must NOT emit UnprotectedPosition before DualFillAnomaly: {:?}",
            tp_done.events
        );
        let sl_cxl = match tp_done.actions[0] {
            ContingentAction::CancelOrder {
                role: LegRole::StopLoss,
                req_cl_ord_id,
                ..
            } => req_cl_ord_id,
            ref other => panic!("expected CancelOrder(StopLoss), got {other:?}"),
        };
        client_send_and_ack_cancel(&mut reg, sl, sl_cxl, ts, ts + 1);
        let end = step_client(&mut orch, &reg, sl, ts + 1);
        ts += 2;
        assert_eq!(
            orch.get_group(g).expect("g").status,
            GroupStatus::DualFillAnomaly
        );
        assert!(end.events.iter().any(
            |ev| matches!(ev, ContingentEvent::DualFillAnomaly { group_id, .. } if *group_id == g)
        ));
    }

    // 4. No ResizeOrder + CancelOrder for the same leg on on_cancel_rejected (#147 #4).
    {
        let mut orch = ContingentOrchestrator::with_config(OrchestratorConfig {
            id_prefix: String::from("c147-4"),
            next_group_id: Some(1),
            next_cancel_seq: Some(1),
            max_cancel_retries: 3,
        })
        .expect("orch");
        let e = client_send_and_ack(
            &mut reg,
            &limit_spec("E147-4", Side::Buy, 30, 10_000),
            "VE147-4",
            ts,
            ts + 1,
        );
        ts += 2;
        let g = orch
            .register_bracket(
                e,
                limit_spec("TP147-4", Side::Sell, 30, 10_500),
                limit_spec("SL147-4", Side::Sell, 30, 9_500),
                TriggerPolicy::OnFirstFill,
                OcoCancelPolicy::OnFirstFill,
            )
            .expect("register bracket");

        client_fill(&mut reg, e, "EX147-4-E1", 10, 10_000, ts);
        let trig = step_client(&mut orch, &reg, e, ts);
        ts += 1;
        let tp_spec = match &trig.actions[0] {
            ContingentAction::SubmitOrder { spec, .. } => **spec,
            other => panic!("expected TP SubmitOrder, got {other:?}"),
        };
        let sl_spec = match &trig.actions[1] {
            ContingentAction::SubmitOrder { spec, .. } => **spec,
            other => panic!("expected SL SubmitOrder, got {other:?}"),
        };
        let tp = client_send_and_ack(&mut reg, &tp_spec, "VTP147-4", ts, ts + 1);
        ts += 2;
        let sl = client_send_and_ack(&mut reg, &sl_spec, "VSL147-4", ts, ts + 1);
        ts += 2;
        orch.bind_triggered_leg(g, LegRole::TakeProfit, tp)
            .expect("bind tp");
        orch.bind_triggered_leg(g, LegRole::StopLoss, sl)
            .expect("bind sl");

        // TP fills 3 -> CancelOrder(StopLoss), status = CancelingSibling.
        client_fill(&mut reg, tp, "EX147-4-TP", 3, 10_500, ts);
        let tp_step = step_client(&mut orch, &reg, tp, ts);
        ts += 1;
        assert!(tp_step.actions.iter().any(|act| matches!(
            act,
            ContingentAction::CancelOrder {
                role: LegRole::StopLoss,
                ..
            }
        )));
        assert_eq!(
            orch.get_group(g).expect("g").status,
            GroupStatus::CancelingSibling
        );

        // Entry fills remaining 20 (total 30) -> ResizeOrder(TakeProfit, 30).
        client_fill(&mut reg, e, "EX147-4-E2", 20, 10_000, ts);
        let e2 = step_client(&mut orch, &reg, e, ts);
        ts += 1;
        assert!(e2.actions.iter().any(|act| matches!(
            act,
            ContingentAction::ResizeOrder {
                role: LegRole::TakeProfit,
                new_qty,
                ..
            } if *new_qty == nz_qty(30)
        )));

        // StopLoss cancel is rejected -> must ONLY re-emit CancelOrder(StopLoss),
        // NEVER ResizeOrder(StopLoss, 30).
        let rej = orch
            .on_cancel_rejected(sl, Timestamp(ts))
            .expect("cancel reject");
        ts += 1;
        assert!(
            !rej.actions.iter().any(|act| matches!(
                act,
                ContingentAction::ResizeOrder {
                    role: LegRole::StopLoss,
                    ..
                }
            )),
            "must NOT emit ResizeOrder for leg whose cancel is being retried: {:?}",
            rej.actions
        );
        assert!(rej.actions.iter().any(|act| matches!(
            act,
            ContingentAction::CancelOrder {
                role: LegRole::StopLoss,
                ..
            }
        )));
        let sl_leg = orch.get_group(g).expect("g").legs[2];
        assert!(sl_leg.cancel_requested);
        assert_eq!(sl_leg.resize_requested_qty, None);
    }

    // 5. Standard OnFullFill bracket reports GroupStatus::CancelingSibling across cancel
    //    in-flight, cancel reject, and CancelFailed (#147 #5).
    for (oco_policy, tag) in [
        (OcoCancelPolicy::OnFullFill, "5A"),
        (OcoCancelPolicy::OnFirstFill, "5B"),
    ] {
        let mut orch = ContingentOrchestrator::with_config(OrchestratorConfig {
            id_prefix: format!("c147-{tag}"),
            next_group_id: Some(1),
            next_cancel_seq: Some(1),
            max_cancel_retries: 1,
        })
        .expect("orch");
        let e = client_send_and_ack(
            &mut reg,
            &limit_spec(&format!("E147-{tag}"), Side::Buy, 10, 10_000),
            &format!("VE147-{tag}"),
            ts,
            ts + 1,
        );
        ts += 2;
        let g = orch
            .register_bracket(
                e,
                limit_spec(&format!("TP147-{tag}"), Side::Sell, 10, 10_500),
                limit_spec(&format!("SL147-{tag}"), Side::Sell, 10, 9_500),
                TriggerPolicy::OnFullFill,
                oco_policy,
            )
            .expect("register bracket");
        client_fill(&mut reg, e, &format!("EX147-{tag}-E"), 10, 10_000, ts);
        let trig = step_client(&mut orch, &reg, e, ts);
        ts += 1;
        let tp_spec = match &trig.actions[0] {
            ContingentAction::SubmitOrder { spec, .. } => **spec,
            other => panic!("expected TP SubmitOrder, got {other:?}"),
        };
        let sl_spec = match &trig.actions[1] {
            ContingentAction::SubmitOrder { spec, .. } => **spec,
            other => panic!("expected SL SubmitOrder, got {other:?}"),
        };
        let tp = client_send_and_ack(&mut reg, &tp_spec, &format!("VTP147-{tag}"), ts, ts + 1);
        ts += 2;
        let sl = client_send_and_ack(&mut reg, &sl_spec, &format!("VSL147-{tag}"), ts, ts + 1);
        ts += 2;
        orch.bind_triggered_leg(g, LegRole::TakeProfit, tp)
            .expect("bind tp");
        orch.bind_triggered_leg(g, LegRole::StopLoss, sl)
            .expect("bind sl");

        client_fill(&mut reg, tp, &format!("EX147-{tag}-TP"), 10, 10_500, ts);
        let tp_done = step_client(&mut orch, &reg, tp, ts);
        ts += 1;
        assert!(tp_done.actions.iter().any(|act| matches!(
            act,
            ContingentAction::CancelOrder {
                role: LegRole::StopLoss,
                ..
            }
        )));
        assert_eq!(
            orch.get_group(g).expect("g").status,
            GroupStatus::CancelingSibling,
            "case {tag}: must be CancelingSibling while SL cancel is in flight"
        );

        // First cancel reject -> retry, still CancelingSibling.
        let r1 = orch
            .on_cancel_rejected(sl, Timestamp(ts))
            .expect("reject 1");
        ts += 1;
        let sl_cxl = match r1.actions[0] {
            ContingentAction::CancelOrder {
                role: LegRole::StopLoss,
                req_cl_ord_id,
                ..
            } => req_cl_ord_id,
            ref other => panic!("expected retry CancelOrder(StopLoss), got {other:?}"),
        };
        assert_eq!(
            orch.get_group(g).expect("g").status,
            GroupStatus::CancelingSibling
        );

        // Second cancel reject -> CancelFailed, still CancelingSibling.
        let r2 = orch
            .on_cancel_rejected(sl, Timestamp(ts))
            .expect("reject 2");
        ts += 1;
        assert!(r2.events.iter().any(|ev| matches!(
            ev,
            ContingentEvent::CancelFailed {
                role: LegRole::StopLoss,
                ..
            }
        )));
        assert_eq!(
            orch.get_group(g).expect("g").status,
            GroupStatus::CancelingSibling
        );

        // Cancel ack -> Completed.
        client_send_and_ack_cancel(&mut reg, sl, sl_cxl, ts, ts + 1);
        let _ = step_client(&mut orch, &reg, sl, ts + 1);
        ts += 2;
        assert_eq!(orch.get_group(g).expect("g").status, GroupStatus::Completed);
    }
}

#[test]
fn issue_154_dual_fill_cancels_working_leg_and_over_execution_alerts() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(256, [0xB4; 16]))
        .expect("create registry");
    let mut ts = 1u64;

    // 154.1a: DualFillAnomaly under OnFirstFill while the first-filled exit is still open
    // must emit CancelOrder for the working exit leg in the same step.
    {
        let mut orch = ContingentOrchestrator::with_config(OrchestratorConfig {
            id_prefix: String::from("c154-1a"),
            next_group_id: Some(1),
            next_cancel_seq: Some(1),
            max_cancel_retries: 2,
        })
        .expect("orch");
        let e = client_send_and_ack(
            &mut reg,
            &limit_spec("E154-1A", Side::Buy, 30, 10_000),
            "VE154-1A",
            ts,
            ts + 1,
        );
        ts += 2;
        let g = orch
            .register_bracket(
                e,
                limit_spec("TP154-1A", Side::Sell, 30, 10_500),
                limit_spec("SL154-1A", Side::Sell, 27, 9_500),
                TriggerPolicy::OnFullFill,
                OcoCancelPolicy::OnFirstFill,
            )
            .expect("register bracket");
        client_fill(&mut reg, e, "EX154-1A-E", 30, 10_000, ts);
        let trig = step_client(&mut orch, &reg, e, ts);
        ts += 1;
        let tp_spec = match &trig.actions[0] {
            ContingentAction::SubmitOrder { spec, .. } => **spec,
            other => panic!("expected TP SubmitOrder, got {other:?}"),
        };
        let sl_spec = match &trig.actions[1] {
            ContingentAction::SubmitOrder { spec, .. } => **spec,
            other => panic!("expected SL SubmitOrder, got {other:?}"),
        };
        let tp = client_send_and_ack(&mut reg, &tp_spec, "VTP154-1A", ts, ts + 1);
        ts += 2;
        let sl = client_send_and_ack(&mut reg, &sl_spec, "VSL154-1A", ts, ts + 1);
        ts += 2;
        orch.bind_triggered_leg(g, LegRole::TakeProfit, tp)
            .expect("bind tp");
        orch.bind_triggered_leg(g, LegRole::StopLoss, sl)
            .expect("bind sl");

        // SL partially fills 2/27 -> CancelOrder(TakeProfit), SL remains working (25 open).
        client_fill(&mut reg, sl, "EX154-1A-SL", 2, 9_500, ts);
        let sl_step = step_client(&mut orch, &reg, sl, ts);
        ts += 1;
        assert!(sl_step.actions.iter().any(|act| matches!(
            act,
            ContingentAction::CancelOrder {
                role: LegRole::TakeProfit,
                ..
            }
        )));

        // TP fills 30/30 before its cancel takes effect -> DualFillAnomaly AND CancelOrder(SL).
        client_fill(&mut reg, tp, "EX154-1A-TP", 30, 10_500, ts);
        let tp_step = step_client(&mut orch, &reg, tp, ts);
        ts += 1;
        assert_eq!(
            orch.get_group(g).expect("g").status,
            GroupStatus::DualFillAnomaly
        );
        assert!(tp_step.events.iter().any(|ev| matches!(
            ev,
            ContingentEvent::DualFillAnomaly { group_id, .. } if *group_id == g
        )));
        assert!(
            tp_step.actions.iter().any(|act| matches!(
                act,
                ContingentAction::CancelOrder {
                    role: LegRole::StopLoss,
                    order_key,
                    ..
                } if *order_key == sl
            )),
            "must emit CancelOrder for still-working StopLoss on DualFillAnomaly: {:?}",
            tp_step.actions
        );
    }

    // 154.1b: Cancel was sent and observed PendingCancel, then venue partially fills TP and
    // rejects the cancel in the same update -> DualFillAnomaly cancels BOTH working exits.
    {
        let mut orch = ContingentOrchestrator::with_config(OrchestratorConfig {
            id_prefix: String::from("c154-1b"),
            next_group_id: Some(1),
            next_cancel_seq: Some(1),
            max_cancel_retries: 2,
        })
        .expect("orch");
        let e = client_send_and_ack(
            &mut reg,
            &limit_spec("E154-1B", Side::Buy, 30, 10_000),
            "VE154-1B",
            ts,
            ts + 1,
        );
        ts += 2;
        let g = orch
            .register_bracket(
                e,
                limit_spec("TP154-1B", Side::Sell, 30, 10_500),
                limit_spec("SL154-1B", Side::Sell, 27, 9_500),
                TriggerPolicy::OnFullFill,
                OcoCancelPolicy::OnFirstFill,
            )
            .expect("register bracket");
        client_fill(&mut reg, e, "EX154-1B-E", 30, 10_000, ts);
        let trig = step_client(&mut orch, &reg, e, ts);
        ts += 1;
        let tp_spec = match &trig.actions[0] {
            ContingentAction::SubmitOrder { spec, .. } => **spec,
            other => panic!("expected TP SubmitOrder, got {other:?}"),
        };
        let sl_spec = match &trig.actions[1] {
            ContingentAction::SubmitOrder { spec, .. } => **spec,
            other => panic!("expected SL SubmitOrder, got {other:?}"),
        };
        let tp = client_send_and_ack(&mut reg, &tp_spec, "VTP154-1B", ts, ts + 1);
        ts += 2;
        let sl = client_send_and_ack(&mut reg, &sl_spec, "VSL154-1B", ts, ts + 1);
        ts += 2;
        orch.bind_triggered_leg(g, LegRole::TakeProfit, tp)
            .expect("bind tp");
        orch.bind_triggered_leg(g, LegRole::StopLoss, sl)
            .expect("bind sl");

        client_fill(&mut reg, sl, "EX154-1B-SL", 2, 9_500, ts);
        let sl_step = step_client(&mut orch, &reg, sl, ts);
        ts += 1;
        let tp_cxl = match sl_step.actions[0] {
            ContingentAction::CancelOrder {
                role: LegRole::TakeProfit,
                req_cl_ord_id,
                ..
            } => req_cl_ord_id,
            ref other => panic!("expected CancelOrder(TakeProfit), got {other:?}"),
        };

        // Observe PendingCancel on TP.
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let _ = reg
            .apply(
                ClientInput::SendCancel {
                    req_cl_ord_id: tp_cxl,
                    target: OrderRef::Key(tp),
                    ts: Timestamp(ts),
                },
                &mut buf,
            )
            .expect("send cancel");
        let _ = step_client(&mut orch, &reg, tp, ts);
        ts += 1;

        // TP partially fills 10/30 AND cancel is rejected before orchestrator polls again.
        client_fill(&mut reg, tp, "EX154-1B-TP", 10, 10_500, ts);
        let _ = reg
            .apply(
                ClientInput::OnCancelReject {
                    target: OrderRef::Key(tp),
                    cl_ord_id: None,
                    venue_order_id: None,
                    obs_boundary: None,
                    req_cl_ord_id: tp_cxl,
                    response_to: CxlRejResponseTo::Cancel,
                    reason: CxlRejReason::TooLateToCancel,
                    venue_code: 0,
                    reported_status: None,
                    ts: Timestamp(ts + 1),
                },
                &mut buf,
            )
            .expect("cancel reject");
        let tp_step = step_client(&mut orch, &reg, tp, ts + 1);
        ts += 2;

        assert_eq!(
            orch.get_group(g).expect("g").status,
            GroupStatus::DualFillAnomaly
        );
        assert!(tp_step.events.iter().any(|ev| matches!(
            ev,
            ContingentEvent::DualFillAnomaly { group_id, .. } if *group_id == g
        )));
        assert!(
            tp_step.actions.iter().any(|act| matches!(
                act,
                ContingentAction::CancelOrder {
                    role: LegRole::TakeProfit,
                    order_key,
                    ..
                } if *order_key == tp
            )),
            "must cancel still-working TP after cancel-reject + dual fill: {:?}",
            tp_step.actions
        );
        assert!(
            tp_step.actions.iter().any(|act| matches!(
                act,
                ContingentAction::CancelOrder {
                    role: LegRole::StopLoss,
                    order_key,
                    ..
                } if *order_key == sl
            )),
            "must cancel still-working SL on DualFillAnomaly: {:?}",
            tp_step.actions
        );
    }

    // 154.2: Entry busted to zero while both exits hold partial fills must emit
    // UnprotectedPosition immediately (not suppress it for a DualFillAnomaly that does
    // not fire in this step).
    {
        let mut orch = ContingentOrchestrator::with_config(OrchestratorConfig {
            id_prefix: String::from("c154-2"),
            next_group_id: Some(1),
            next_cancel_seq: Some(1),
            max_cancel_retries: 2,
        })
        .expect("orch");
        let e = client_send_and_ack(
            &mut reg,
            &limit_spec("E154-2", Side::Buy, 30, 10_000),
            "VE154-2",
            ts,
            ts + 1,
        );
        ts += 2;
        let g = orch
            .register_bracket(
                e,
                limit_spec("TP154-2", Side::Sell, 30, 10_500),
                limit_spec("SL154-2", Side::Sell, 30, 9_500),
                TriggerPolicy::OnFullFill,
                OcoCancelPolicy::OnFullFill,
            )
            .expect("register bracket");
        client_fill(&mut reg, e, "EX154-2-E", 30, 10_000, ts);
        let trig = step_client(&mut orch, &reg, e, ts);
        ts += 1;
        let tp_spec = match &trig.actions[0] {
            ContingentAction::SubmitOrder { spec, .. } => **spec,
            other => panic!("expected TP SubmitOrder, got {other:?}"),
        };
        let sl_spec = match &trig.actions[1] {
            ContingentAction::SubmitOrder { spec, .. } => **spec,
            other => panic!("expected SL SubmitOrder, got {other:?}"),
        };
        let tp = client_send_and_ack(&mut reg, &tp_spec, "VTP154-2", ts, ts + 1);
        ts += 2;
        let sl = client_send_and_ack(&mut reg, &sl_spec, "VSL154-2", ts, ts + 1);
        ts += 2;
        orch.bind_triggered_leg(g, LegRole::TakeProfit, tp)
            .expect("bind tp");
        orch.bind_triggered_leg(g, LegRole::StopLoss, sl)
            .expect("bind sl");

        // Both exits accumulate partial fills (10 + 8 = 18).
        client_fill(&mut reg, tp, "EX154-2-TP", 10, 10_500, ts);
        let _ = step_client(&mut orch, &reg, tp, ts);
        ts += 1;
        client_fill(&mut reg, sl, "EX154-2-SL", 8, 9_500, ts);
        let _ = step_client(&mut orch, &reg, sl, ts);
        ts += 1;

        // Bust the entry fill to zero.
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let _ = reg
            .apply(
                ClientInput::OnTradeCancel {
                    target: OrderRef::Key(e),
                    cl_ord_id: None,
                    venue_order_id: None,
                    obs_boundary: None,
                    exec_id: exec("EX154-2-E-BUST"),
                    exec_ref_id: exec("EX154-2-E"),
                    rev_num: None,
                    reported_cum: None,
                    reported_leaves: None,
                    reported_status: None,
                    freshness_proven: false,
                    predecessor_proven: false,
                    ts: Timestamp(ts),
                },
                &mut buf,
            )
            .expect("entry bust");
        let bust_step = step_client(&mut orch, &reg, e, ts);
        ts += 1;
        assert!(
            bust_step.events.iter().any(|ev| matches!(
                ev,
                ContingentEvent::UnprotectedPosition {
                    group_id,
                    entry_key,
                    executed_qty,
                } if *group_id == g && *entry_key == e && executed_qty.mantissa() == 0
            )),
            "must emit UnprotectedPosition on entry bust to zero while exits hold fills: {:?}",
            bust_step.events
        );
        let tp_cxl = bust_step
            .actions
            .iter()
            .find_map(|act| match act {
                ContingentAction::CancelOrder {
                    role: LegRole::TakeProfit,
                    req_cl_ord_id,
                    ..
                } => Some(*req_cl_ord_id),
                _ => None,
            })
            .expect("CancelOrder(TakeProfit)");
        let sl_cxl = bust_step
            .actions
            .iter()
            .find_map(|act| match act {
                ContingentAction::CancelOrder {
                    role: LegRole::StopLoss,
                    req_cl_ord_id,
                    ..
                } => Some(*req_cl_ord_id),
                _ => None,
            })
            .expect("CancelOrder(StopLoss)");

        // Both exit cancels accepted -> cancels entry remainder; once entry cancels -> DualFillAnomaly.
        client_send_and_ack_cancel(&mut reg, tp, tp_cxl, ts, ts + 1);
        let _ = step_client(&mut orch, &reg, tp, ts + 1);
        ts += 2;
        client_send_and_ack_cancel(&mut reg, sl, sl_cxl, ts, ts + 1);
        let sl_done = step_client(&mut orch, &reg, sl, ts + 1);
        ts += 2;
        let entry_cxl = sl_done
            .actions
            .iter()
            .find_map(|act| match act {
                ContingentAction::CancelOrder {
                    role: LegRole::Entry,
                    req_cl_ord_id,
                    ..
                } => Some(*req_cl_ord_id),
                _ => None,
            })
            .expect("CancelOrder(Entry)");
        client_send_and_ack_cancel(&mut reg, e, entry_cxl, ts, ts + 1);
        let final_step = step_client(&mut orch, &reg, e, ts + 1);
        ts += 2;
        assert_eq!(
            orch.get_group(g).expect("g").status,
            GroupStatus::DualFillAnomaly
        );
        assert!(final_step.events.iter().any(|ev| matches!(
            ev,
            ContingentEvent::DualFillAnomaly { group_id, .. } if *group_id == g
        )));
    }

    // 154.3a: Over-execution under OnFullFill/OnFullFill where sibling cancel fails until
    // CancelFailed must emit UnprotectedPosition once CancelFailed breaks the pending
    // DualFillAnomaly path.
    {
        let mut orch = ContingentOrchestrator::with_config(OrchestratorConfig {
            id_prefix: String::from("c154-3a"),
            next_group_id: Some(1),
            next_cancel_seq: Some(1),
            max_cancel_retries: 1,
        })
        .expect("orch");
        let e = client_send_and_ack(
            &mut reg,
            &limit_spec("E154-3A", Side::Buy, 30, 10_000),
            "VE154-3A",
            ts,
            ts + 1,
        );
        ts += 2;
        let g = orch
            .register_bracket(
                e,
                limit_spec("TP154-3A", Side::Sell, 30, 10_500),
                limit_spec("SL154-3A", Side::Sell, 30, 9_500),
                TriggerPolicy::OnFullFill,
                OcoCancelPolicy::OnFullFill,
            )
            .expect("register bracket");
        client_fill(&mut reg, e, "EX154-3A-E", 30, 10_000, ts);
        let trig = step_client(&mut orch, &reg, e, ts);
        ts += 1;
        let tp_spec = match &trig.actions[0] {
            ContingentAction::SubmitOrder { spec, .. } => **spec,
            other => panic!("expected TP SubmitOrder, got {other:?}"),
        };
        let sl_spec = match &trig.actions[1] {
            ContingentAction::SubmitOrder { spec, .. } => **spec,
            other => panic!("expected SL SubmitOrder, got {other:?}"),
        };
        let tp = client_send_and_ack(&mut reg, &tp_spec, "VTP154-3A", ts, ts + 1);
        ts += 2;
        let sl = client_send_and_ack(&mut reg, &sl_spec, "VSL154-3A", ts, ts + 1);
        ts += 2;
        orch.bind_triggered_leg(g, LegRole::TakeProfit, tp)
            .expect("bind tp");
        orch.bind_triggered_leg(g, LegRole::StopLoss, sl)
            .expect("bind sl");

        // TP fills 15, SL fills 30 (total 45 > 30) -> CancelOrder(TP), CancelingSibling.
        client_fill(&mut reg, tp, "EX154-3A-TP", 15, 10_500, ts);
        let _ = step_client(&mut orch, &reg, tp, ts);
        ts += 1;
        client_fill(&mut reg, sl, "EX154-3A-SL", 30, 9_500, ts);
        let sl_done = step_client(&mut orch, &reg, sl, ts);
        ts += 1;
        assert_eq!(
            orch.get_group(g).expect("g").status,
            GroupStatus::CancelingSibling
        );
        assert!(sl_done.actions.iter().any(|act| matches!(
            act,
            ContingentAction::CancelOrder {
                role: LegRole::TakeProfit,
                ..
            }
        )));

        // First cancel reject -> retry.
        let r1 = orch
            .on_cancel_rejected(tp, Timestamp(ts))
            .expect("reject 1");
        ts += 1;
        assert!(r1.events.iter().any(|ev| matches!(
            ev,
            ContingentEvent::CancelRejected {
                role: LegRole::TakeProfit,
                ..
            }
        )));

        // Second cancel reject -> CancelFailed AND UnprotectedPosition!
        let r2 = orch
            .on_cancel_rejected(tp, Timestamp(ts))
            .expect("reject 2");
        ts += 1;
        assert!(r2.events.iter().any(|ev| matches!(
            ev,
            ContingentEvent::CancelFailed {
                role: LegRole::TakeProfit,
                ..
            }
        )));
        assert!(
            r2.events.iter().any(|ev| matches!(
                ev,
                ContingentEvent::UnprotectedPosition {
                    group_id,
                    entry_key,
                    executed_qty,
                } if *group_id == g && *entry_key == e && executed_qty.mantissa() == 30
            )),
            "must emit UnprotectedPosition when over-executed sibling cancel fails: {:?}",
            r2.events
        );
    }

    // 154.3b: Oversized exits (OnFullFill / OnFirstFill, entry 30, exits 60): SL fills 55
    // and closes while TP cancel fails -> must emit UnprotectedPosition.
    {
        let mut orch = ContingentOrchestrator::with_config(OrchestratorConfig {
            id_prefix: String::from("c154-3b"),
            next_group_id: Some(1),
            next_cancel_seq: Some(1),
            max_cancel_retries: 0,
        })
        .expect("orch");
        let e = client_send_and_ack(
            &mut reg,
            &limit_spec("E154-3B", Side::Buy, 30, 10_000),
            "VE154-3B",
            ts,
            ts + 1,
        );
        ts += 2;
        let g = orch
            .register_bracket(
                e,
                limit_spec("TP154-3B", Side::Sell, 60, 10_500),
                limit_spec("SL154-3B", Side::Sell, 60, 9_500),
                TriggerPolicy::OnFullFill,
                OcoCancelPolicy::OnFirstFill,
            )
            .expect("register bracket");
        client_fill(&mut reg, e, "EX154-3B-E", 30, 10_000, ts);
        let trig = step_client(&mut orch, &reg, e, ts);
        ts += 1;
        let tp_spec = match &trig.actions[0] {
            ContingentAction::SubmitOrder { spec, .. } => **spec,
            other => panic!("expected TP SubmitOrder, got {other:?}"),
        };
        let sl_spec = match &trig.actions[1] {
            ContingentAction::SubmitOrder { spec, .. } => **spec,
            other => panic!("expected SL SubmitOrder, got {other:?}"),
        };
        let tp = client_send_and_ack(&mut reg, &tp_spec, "VTP154-3B", ts, ts + 1);
        ts += 2;
        let sl = client_send_and_ack(&mut reg, &sl_spec, "VSL154-3B", ts, ts + 1);
        ts += 2;
        orch.bind_triggered_leg(g, LegRole::TakeProfit, tp)
            .expect("bind tp");
        orch.bind_triggered_leg(g, LegRole::StopLoss, sl)
            .expect("bind sl");

        // SL fills 55/60 -> CancelOrder(TP), CancelingSibling.
        client_fill(&mut reg, sl, "EX154-3B-SL", 55, 9_500, ts);
        let sl_fill = step_client(&mut orch, &reg, sl, ts);
        ts += 1;
        assert!(sl_fill.actions.iter().any(|act| matches!(
            act,
            ContingentAction::CancelOrder {
                role: LegRole::TakeProfit,
                ..
            }
        )));

        // SL closes at 55/60 (> entry 30, != blueprint 60) -> emits UnprotectedPosition.
        client_send_and_ack_cancel(&mut reg, sl, cl("CXL154-3B-SL"), ts, ts + 1);
        let sl_closed = step_client(&mut orch, &reg, sl, ts + 1);
        ts += 2;
        assert!(
            sl_closed.events.iter().any(|ev| matches!(
                ev,
                ContingentEvent::UnprotectedPosition {
                    group_id,
                    entry_key,
                    executed_qty,
                } if *group_id == g && *entry_key == e && executed_qty.mantissa() == 30
            )),
            "must emit UnprotectedPosition when oversized SL closes at 55 > 30: {:?}",
            sl_closed.events
        );

        // TP cancel fails -> emits CancelFailed without duplicating UnprotectedPosition.
        let r = orch
            .on_cancel_rejected(tp, Timestamp(ts))
            .expect("reject tp");
        assert!(r.events.iter().any(|ev| matches!(
            ev,
            ContingentEvent::CancelFailed {
                role: LegRole::TakeProfit,
                ..
            }
        )));
        assert!(
            !r.events
                .iter()
                .any(|ev| matches!(ev, ContingentEvent::UnprotectedPosition { .. })),
            "must not duplicate UnprotectedPosition: {:?}",
            r.events
        );
    }
}
