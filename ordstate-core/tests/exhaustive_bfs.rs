//! Small-scope exhaustive BFS state-space exploration (`order_qty <= 3`)
//! verifying invariants and `OrdStatus` projection totality at every reachable
//! state for BOTH `VenueRegistry` and `ClientRegistry`.

#![cfg(all(feature = "venue", feature = "client"))]

#[path = "common/ref_client.rs"]
mod ref_client;
#[path = "common/ref_venue.rs"]
mod ref_venue;

use std::collections::VecDeque;

use ordstate_core::prelude::*;
use ordstate_core::state::order::project_ord_status;
use ordstate_core::types::fixed::RawQty;
use ref_client::RefClientModel;
use ref_venue::RefVenueModel;

fn id_cl(s: &str) -> ClOrdId {
    ClOrdId::try_new(s.as_bytes()).expect("cl")
}
fn id_exec(s: &str) -> ExecId {
    ExecId::try_new(s.as_bytes()).expect("exec")
}
fn id_ven(s: &str) -> VenueOrderId {
    VenueOrderId::try_new(s.as_bytes()).expect("ven")
}
fn id_inst(s: &str) -> InstrumentId {
    InstrumentId::try_new(s.as_bytes()).expect("inst")
}

#[test]
fn test_exhaustive_bfs_venue_qty_le_3_with_replace_bust_correct() {
    let mut base = VenueRegistry::try_new(RegistryConfig::for_orders(2, [0x01; 16])).expect("reg");
    let mut base_model = RefVenueModel::default();
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];
    let new_in = VenueInput::ClientNewOrder {
        cl_ord_id: id_cl("B0"),
        report_exec_id: id_exec("R0"),
        instrument_id: id_inst("AAPL"),
        side: Side::Buy,
        ord_type: OrdType::Limit,
        tif: TimeInForce::Gtc,
        term_price_scale: 2,
        term_qty_scale: 0,
        qty: Qty::try_new(3, 0).expect("qty <= 3"),
        limit_px: Some(Price::try_new(10_000, 2).expect("px")),
        stop_px: None,
        expire_at: None,
        exec_inst: ExecInstFlags::NONE,
        display_qty: None,
        min_qty: None,
        price_spec: PriceSpec::None,
        user_data: UserData(0),
        ts: Timestamp(1),
    };
    base_model.apply_step(&new_in, &mut base);
    let k = base.resolve_cl_ord_id(&id_cl("B0")).expect("k");

    type VenueBfsNode = (
        VenueRegistry,
        RefVenueModel,
        usize,
        u32,
        Option<ExecId>,
        Option<ClOrdId>,
    );
    let max_depth = 4usize;
    let mut queue: VecDeque<VenueBfsNode> = VecDeque::new();
    queue.push_back((base, base_model, 0, 1, None, None));

    let mut states_checked = 0usize;

    while let Some((reg, model, depth, seq, last_fill, pend_rpl)) = queue.pop_front() {
        reg.check_invariants().expect("venue invariants hold");
        model.assert_matches(&reg);
        let v = reg.get_order(k).expect("order exists");
        assert_eq!(
            v.ord_status,
            project_ord_status(
                v.ack,
                v.closure,
                v.has_pending_cancel,
                v.has_pending_replace,
                RawQty(v.cum_executed.mantissa()),
                RawQty(v.leaves_qty.mantissa()),
            )
        );
        states_checked += 1;
        if depth >= max_depth {
            continue;
        }

        let next_seq = seq + 1;
        let ts = Timestamp(u64::from(next_seq));
        let active_cl = reg.get_cl_ord_id(k).expect("cl");
        let fill_eid = id_exec(&format!("EF1-{next_seq}"));
        let rpl_cl = id_cl(&format!("RPL-{next_seq}"));

        let mut actions: Vec<(VenueInput, Option<ExecId>, Option<ClOrdId>)> = vec![
            (
                VenueInput::EngineAcceptNew {
                    key: k,
                    exec_id: id_exec(&format!("EA-{next_seq}")),
                    venue_order_id: id_ven(&format!("V-{next_seq}")),
                    ts,
                },
                last_fill,
                pend_rpl,
            ),
            (
                VenueInput::EngineFill {
                    key: k,
                    exec_id: fill_eid,
                    last_qty: NonZeroQty::try_new(1, 0).expect("1"),
                    last_px: Price::try_new(10_000, 2).expect("px"),
                    ts,
                },
                Some(fill_eid),
                pend_rpl,
            ),
            (
                VenueInput::EngineFill {
                    key: k,
                    exec_id: id_exec(&format!("EF2-{next_seq}")),
                    last_qty: NonZeroQty::try_new(2, 0).expect("2"),
                    last_px: Price::try_new(10_000, 2).expect("px"),
                    ts,
                },
                Some(id_exec(&format!("EF2-{next_seq}"))),
                pend_rpl,
            ),
            (
                VenueInput::ClientReplaceRequest {
                    cl_ord_id: rpl_cl,
                    orig_cl_ord_id: active_cl,
                    report_exec_id: id_exec(&format!("RR-{next_seq}")),
                    new_qty: Qty::try_new(2, 0).expect("2"),
                    new_limit_px: FieldUpdate::Set(Price::try_new(10_100, 2).expect("px")),
                    new_stop_px: FieldUpdate::Keep,
                    new_expire_at: FieldUpdate::Keep,
                    new_display_qty: FieldUpdate::Keep,
                    new_min_qty: FieldUpdate::Keep,
                    new_price_spec: FieldUpdate::Keep,
                    ts,
                },
                last_fill,
                Some(rpl_cl),
            ),
            (
                VenueInput::ClientCancelRequest {
                    cl_ord_id: id_cl(&format!("C-{next_seq}")),
                    orig_cl_ord_id: active_cl,
                    report_exec_id: id_exec(&format!("RC-{next_seq}")),
                    ts,
                },
                last_fill,
                pend_rpl,
            ),
            (
                VenueInput::EngineAcceptCancel {
                    key: k,
                    exec_id: id_exec(&format!("EC-{next_seq}")),
                    req_cl_ord_id: None,
                    ts,
                },
                last_fill,
                None,
            ),
            (
                VenueInput::EngineRejectNew {
                    key: k,
                    exec_id: id_exec(&format!("ER-{next_seq}")),
                    reason: OrdRejReason::Other,
                    venue_code: 0,
                    ts,
                },
                last_fill,
                None,
            ),
        ];

        if let Some(req) = pend_rpl {
            actions.push((
                VenueInput::EngineAcceptReplace {
                    key: k,
                    exec_id: id_exec(&format!("EAR-{next_seq}")),
                    req_cl_ord_id: req,
                    new_venue_order_id: Some(id_ven(&format!("VR-{next_seq}"))),
                    ts,
                },
                last_fill,
                None,
            ));
        }

        if let Some(feid) = last_fill {
            actions.push((
                VenueInput::EngineBust {
                    key: k,
                    exec_id: id_exec(&format!("EB-{next_seq}")),
                    exec_ref_id: feid,
                    reopen: true,
                    ts,
                },
                None,
                pend_rpl,
            ));
            actions.push((
                VenueInput::EngineCorrect {
                    key: k,
                    exec_id: id_exec(&format!("ECO-{next_seq}")),
                    exec_ref_id: feid,
                    new_qty: NonZeroQty::try_new(2, 0).expect("2"),
                    new_px: Price::try_new(10_050, 2).expect("px"),
                    reopen: true,
                    ts,
                },
                Some(feid),
                pend_rpl,
            ));
        }

        for (action, next_fill, next_rpl) in actions {
            let mut next = reg.clone();
            let mut next_model = model.clone();
            let mut probe = reg.clone();
            if probe.apply(action, &mut buf).is_ok() {
                next_model.apply_step(&action, &mut next);
                queue.push_back((next, next_model, depth + 1, next_seq, next_fill, next_rpl));
            } else {
                probe.check_invariants().expect("invariants on err");
            }
        }
    }

    assert!(
        states_checked > 100,
        "venue BFS must explore nontrivial state space (checked {states_checked})"
    );
}

#[test]
fn test_exhaustive_bfs_client_qty_le_3_with_replace_bust_snapshot() {
    let mut base = ClientRegistry::try_new(RegistryConfig::for_orders(2, [0x02; 16])).expect("reg");
    let mut base_model = RefClientModel::default();
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];
    let new_in = ClientInput::SendNew {
        cl_ord_id: id_cl("CB0"),
        instrument_id: id_inst("AAPL"),
        side: Side::Buy,
        ord_type: OrdType::Limit,
        tif: TimeInForce::Gtc,
        term_price_scale: 2,
        term_qty_scale: 0,
        qty: NonZeroQty::try_new(3, 0).expect("qty <= 3"),
        limit_px: Some(Price::try_new(10_000, 2).expect("px")),
        stop_px: None,
        expire_at: None,
        exec_inst: ExecInstFlags::NONE,
        display_qty: None,
        min_qty: None,
        price_spec: PriceSpec::None,
        user_data: UserData(0),
        ts: Timestamp(1),
    };
    base_model.apply_step(&new_in, &mut base);
    let k = base.resolve_cl_ord_id(&id_cl("CB0")).expect("k");

    type ClientBfsNode = (ClientRegistry, RefClientModel, usize, u64, Option<ExecId>);
    let max_depth = 3usize;
    let mut queue: VecDeque<ClientBfsNode> = VecDeque::new();
    queue.push_back((base, base_model, 0, 1, None));

    let mut states_checked = 0usize;

    while let Some((reg, model, depth, seq, last_fill)) = queue.pop_front() {
        reg.check_invariants().expect("client invariants hold");
        model.assert_matches(&reg);
        let v = reg.get_order(k).expect("order exists");
        assert_eq!(
            v.ord_status,
            project_ord_status(
                v.ack,
                v.closure,
                v.has_pending_cancel,
                v.has_pending_replace,
                RawQty(v.cum_accounted.mantissa().max(v.cum_reported.mantissa())),
                RawQty(v.leaves_qty.mantissa()),
            )
        );
        states_checked += 1;
        if depth >= max_depth {
            continue;
        }

        let next_seq = seq + 1;
        let ts = Timestamp(next_seq);
        let ob = Some(ObsBoundary::try_new(1, next_seq).expect("ob"));
        let active_cl = reg.get_cl_ord_id(k).expect("cl");
        let fill_eid = id_exec(&format!("CEF-{next_seq}"));

        let mut actions: Vec<(ClientInput, Option<ExecId>)> = vec![
            (
                ClientInput::OnAckNew {
                    target: OrderRef::Key(k),
                    cl_ord_id: Some(active_cl),
                    venue_order_id: Some(id_ven(&format!("CV-{next_seq}"))),
                    obs_boundary: ob,
                    ts,
                },
                last_fill,
            ),
            (
                ClientInput::OnExecution {
                    target: OrderRef::Key(k),
                    cl_ord_id: Some(active_cl),
                    venue_order_id: None,
                    obs_boundary: ob,
                    exec_id: fill_eid,
                    last_qty: NonZeroQty::try_new(1, 0).expect("1"),
                    last_px: Price::try_new(10_000, 2).expect("px"),
                    reported_cum: Some(
                        Qty::try_new(v.cum_accounted.mantissa() + 1, 0).expect("rc"),
                    ),
                    reported_leaves: None,
                    reported_avg_px: None,
                    reported_status: None,
                    alias_segment: None,
                    freshness_proven: false,
                    ts,
                },
                Some(fill_eid),
            ),
            (
                ClientInput::SendReplace {
                    req_cl_ord_id: id_cl(&format!("CRPL-{next_seq}")),
                    target: OrderRef::Key(k),
                    new_qty: NonZeroQty::try_new(2, 0).expect("2"),
                    new_limit_px: FieldUpdate::Set(Price::try_new(10_100, 2).expect("px")),
                    new_stop_px: FieldUpdate::Keep,
                    new_expire_at: FieldUpdate::Keep,
                    new_display_qty: FieldUpdate::Keep,
                    new_min_qty: FieldUpdate::Keep,
                    new_price_spec: FieldUpdate::Keep,
                    ts,
                },
                last_fill,
            ),
            (
                ClientInput::OnReplaced {
                    target: OrderRef::Key(k),
                    cl_ord_id: Some(id_cl(&format!("CRPL-{next_seq}"))),
                    venue_order_id: None,
                    obs_boundary: ob,
                    req_cl_ord_id: Some(id_cl(&format!("CRPL-{next_seq}"))),
                    unsolicited: true,
                    new_venue_order_id: Some(id_ven(&format!("CVR-{next_seq}"))),
                    new_qty: NonZeroQty::try_new(2, 0).expect("2"),
                    new_limit_px: FieldUpdate::Set(Price::try_new(10_100, 2).expect("px")),
                    new_stop_px: FieldUpdate::Keep,
                    new_expire_at: FieldUpdate::Keep,
                    new_display_qty: FieldUpdate::Keep,
                    new_min_qty: FieldUpdate::Keep,
                    new_price_spec: FieldUpdate::Keep,
                    resets_cum_baseline: false,
                    ts,
                },
                last_fill,
            ),
            (
                ClientInput::OnCanceled {
                    target: OrderRef::Key(k),
                    cl_ord_id: Some(active_cl),
                    venue_order_id: None,
                    obs_boundary: ob,
                    reported_cum: None,
                    reported_leaves: Some(Qty::ZERO),
                    reported_avg_px: None,
                    ts,
                },
                last_fill,
            ),
            (
                ClientInput::OnOrderSnapshot {
                    target: OrderRef::Key(k),
                    cl_ord_id: Some(active_cl),
                    venue_order_id: None,
                    snapshot: OrderSnapshot {
                        side: Side::Buy,
                        ord_type: OrdType::Limit,
                        tif: TimeInForce::Gtc,
                        ack: AckState::Acknowledged,
                        closure: ClosureState::Open,
                        reported_status: None,
                        order_qty: NonZeroQty::try_new(3, 0).expect("3"),
                        limit_px: Some(Price::try_new(10_000, 2).expect("px")),
                        stop_px: None,
                        expire_at: None,
                        is_triggered: false,
                        exec_inst: ExecInstFlags::NONE,
                        display_qty: None,
                        min_qty: None,
                        price_spec: PriceSpec::None,
                        cum_qty: Qty::try_new(1, 0).expect("1"),
                        leaves_qty: Some(Qty::try_new(2, 0).expect("2")),
                        avg_px: None,
                        obs_boundary: ob,
                    },
                    authoritative: true,
                    cutover_proven: true,
                    resolved_cancel_req_id: None,
                    resolved_replace_req_id: None,
                    ts,
                },
                last_fill,
            ),
        ];

        if let Some(feid) = last_fill {
            actions.push((
                ClientInput::OnTradeCancel {
                    target: OrderRef::Key(k),
                    cl_ord_id: Some(active_cl),
                    venue_order_id: None,
                    obs_boundary: ob,
                    exec_id: id_exec(&format!("CEB-{next_seq}")),
                    exec_ref_id: feid,
                    rev_num: None,
                    reported_cum: None,
                    reported_leaves: None,
                    reported_status: None,
                    freshness_proven: false,
                    predecessor_proven: false,
                    ts,
                },
                None,
            ));
        }

        for (action, next_fill) in actions {
            let mut next = reg.clone();
            let mut next_model = model.clone();
            let mut probe = reg.clone();
            if probe.apply(action, &mut buf).is_ok() {
                next_model.apply_step(&action, &mut next);
                queue.push_back((next, next_model, depth + 1, next_seq, next_fill));
            } else {
                probe.check_invariants().expect("invariants on err");
            }
        }
    }

    assert!(
        states_checked > 100,
        "client BFS must explore nontrivial state space (checked {states_checked})"
    );
}

#[test]
fn test_exhaustive_bfs_v02_trailing_stop_limit_restate_trigger_and_aon() {
    let mut base = VenueRegistry::try_new(RegistryConfig::for_orders(2, [0x03; 16])).expect("reg");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];
    let trail_spec = PriceSpec::Trail(TrailSpec {
        offset: TrailOffset::Bps(100),
        limit_offset: Some(Price::try_new(50, 2).expect("px")),
    });
    let r0 = base
        .apply(
            VenueInput::ClientNewOrder {
                cl_ord_id: id_cl("TSL0"),
                report_exec_id: id_exec("TSLR0"),
                instrument_id: id_inst("NVDA"),
                side: Side::Sell,
                ord_type: OrdType::TrailingStopLimit,
                tif: TimeInForce::Gtc,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: Qty::try_new(3, 0).expect("3"),
                limit_px: None,
                stop_px: None,
                expire_at: None,
                exec_inst: ExecInstFlags::from_bits(ExecInstFlags::ALL_OR_NONE),
                display_qty: None,
                min_qty: None,
                price_spec: trail_spec,
                user_data: UserData(0),
                ts: Timestamp(1),
            },
            &mut buf,
        )
        .expect("new");
    let k = r0.key.expect("k");

    let mut queue = VecDeque::new();
    queue.push_back((base, 0usize, 1u64, None::<ClOrdId>));
    let mut states_checked = 0usize;

    while let Some((reg, depth, seq, pend_rpl)) = queue.pop_front() {
        states_checked += 1;
        reg.check_invariants().expect("v02 bfs invariants");
        let v = reg.get_order(k).expect("view");
        if depth >= 4 || states_checked >= 250 {
            continue;
        }
        let next_seq = seq + 1;
        let ts = Timestamp(next_seq);

        let mut actions: Vec<(VenueInput, Option<ClOrdId>)> = vec![
            (
                VenueInput::EngineAcceptNew {
                    key: k,
                    exec_id: id_exec(&format!("TA-{next_seq}")),
                    venue_order_id: id_ven(&format!("TV-{next_seq}")),
                    ts,
                },
                pend_rpl,
            ),
            (
                VenueInput::EngineRestate {
                    key: k,
                    exec_id: id_exec(&format!("TRS-{next_seq}")),
                    reason: ExecRestatementReason::BrokerOption,
                    restate_rev: next_seq,
                    new_stop_px: Price::try_new(10_000 + (next_seq as i64) * 10, 2).expect("px"),
                    ts,
                },
                pend_rpl,
            ),
            (
                VenueInput::EngineRestate {
                    key: k,
                    exec_id: id_exec(&format!("TRSS-{next_seq}")),
                    reason: ExecRestatementReason::BrokerOption,
                    restate_rev: 1, // stale rev probe
                    new_stop_px: Price::try_new(9_900, 2).expect("px"),
                    ts,
                },
                pend_rpl,
            ),
            (
                VenueInput::EngineTriggerStop {
                    key: k,
                    exec_id: Some(id_exec(&format!("TTRG-{next_seq}"))),
                    triggered_stop_px: Some(Price::try_new(10_100, 2).expect("px")),
                    activated_limit_px: Some(Price::try_new(10_050, 2).expect("px")),
                    ts,
                },
                pend_rpl,
            ),
            (
                VenueInput::EngineFill {
                    key: k,
                    exec_id: id_exec(&format!("TF-{next_seq}")),
                    last_qty: NonZeroQty::try_new(1, 0).expect("1"),
                    last_px: Price::try_new(10_050, 2).expect("px"),
                    ts,
                },
                pend_rpl,
            ),
            (
                VenueInput::EngineAcceptCancel {
                    key: k,
                    exec_id: id_exec(&format!("TCX-{next_seq}")),
                    req_cl_ord_id: None,
                    ts,
                },
                pend_rpl,
            ),
            (
                VenueInput::ClientReplaceRequest {
                    cl_ord_id: id_cl(&format!("TRPL-{next_seq}")),
                    orig_cl_ord_id: reg.get_cl_ord_id(k).expect("cl"),
                    report_exec_id: id_exec(&format!("TRR-{next_seq}")),
                    new_qty: Qty::try_new(2, 0).expect("2"),
                    new_limit_px: FieldUpdate::Keep,
                    new_stop_px: FieldUpdate::Keep,
                    new_expire_at: FieldUpdate::Keep,
                    new_display_qty: FieldUpdate::Keep,
                    new_min_qty: FieldUpdate::Keep,
                    new_price_spec: FieldUpdate::Keep,
                    ts,
                },
                Some(id_cl(&format!("TRPL-{next_seq}"))),
            ),
        ];

        if let Some(req) = pend_rpl {
            actions.push((
                VenueInput::EngineAcceptReplace {
                    key: k,
                    exec_id: id_exec(&format!("TAR-{next_seq}")),
                    req_cl_ord_id: req,
                    new_venue_order_id: None,
                    ts,
                },
                None,
            ));
        }

        for (action, next_rpl) in actions {
            let mut next = reg.clone();
            match next.apply(action, &mut buf) {
                Ok(_) => {
                    next.check_invariants().expect("v02 bfs next invariants");
                    queue.push_back((next, depth + 1, next_seq, next_rpl));
                }
                Err(OrdstateError::Transition(TransitionError::AllOrNonePartialClosure)) => {
                    assert!(v.cum_executed.mantissa() > 0);
                    next.check_invariants().expect("aon err invariants");
                }
                Err(_) => {
                    next.check_invariants().expect("err invariants");
                }
            }
        }
    }

    assert!(
        states_checked > 50,
        "v02 BFS must explore nontrivial state space (checked {states_checked})"
    );
}
