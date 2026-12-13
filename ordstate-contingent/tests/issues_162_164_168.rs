//! Regression tests for GitHub issues #162, #163, #164, and #168.

use std::cmp::Ordering;
use std::collections::BTreeSet;

use ordstate_contingent::{
    ChildOrderSpec, ContingentAction, ContingentError, ContingentEvent, ContingentOrchestrator,
    GroupId, GroupStatus, LegRole, MAX_ORCHESTRATOR_PREFIX_LEN, MultiLegAction, MultiLegConfig,
    MultiLegError, MultiLegEvent, MultiLegId, MultiLegLegSpec, MultiLegLegState, MultiLegStatus,
    MultiLegTracker, OcoCancelPolicy, OrchestratorConfig, TriggerPolicy,
};
use ordstate_core::prelude::{
    ClOrdId, ClientInput, ClientRegistry, CxlRejReason, CxlRejResponseTo, ExecId, ExecInstFlags,
    FieldUpdate, InstrumentId, MAX_OUTPUTS_PER_CALL, NonZeroQty, OrdStatus, OrdType, OrderKey,
    OrderRef, OrderView, Price, PriceSpec, Qty, RegistryConfig, Side, TimeInForce, Timestamp,
    UserData, VenueOrderId,
};

fn cl(s: &str) -> ClOrdId {
    ClOrdId::try_new(s.as_bytes()).expect("valid ClOrdId")
}

fn inst(s: &str) -> InstrumentId {
    InstrumentId::try_new(s.as_bytes()).expect("valid InstrumentId")
}

fn ven(s: &str) -> VenueOrderId {
    VenueOrderId::try_new(s.as_bytes()).expect("valid VenueOrderId")
}

fn exec_id(s: &str) -> ExecId {
    ExecId::try_new(s.as_bytes()).expect("valid ExecId")
}

fn nz_qty(m: i64, s: u8) -> NonZeroQty {
    NonZeroQty::try_new(m, s).expect("valid NonZeroQty")
}

fn qty(m: i64, s: u8) -> Qty {
    Qty::try_new(m, s).expect("valid Qty")
}

fn px(m: i64) -> Price {
    Price::try_new(m, 2).expect("valid Price")
}

fn limit_spec(cl_id: &str, side: Side, q: i64, limit: i64) -> ChildOrderSpec {
    ChildOrderSpec {
        cl_ord_id: cl(cl_id),
        instrument_id: inst("AAPL"),
        side,
        ord_type: OrdType::Limit,
        tif: TimeInForce::Gtc,
        exec_inst: ExecInstFlags::NONE,
        term_price_scale: 2,
        term_qty_scale: 0,
        qty: nz_qty(q, 0),
        limit_px: Some(px(limit)),
        stop_px: None,
        display_qty: None,
        min_qty: None,
        price_spec: PriceSpec::None,
        expire_at: None,
        user_data: UserData(0),
    }
}

fn stop_spec(cl_id: &str, side: Side, q: i64, stop: i64) -> ChildOrderSpec {
    ChildOrderSpec {
        cl_ord_id: cl(cl_id),
        instrument_id: inst("AAPL"),
        side,
        ord_type: OrdType::Stop,
        tif: TimeInForce::Gtc,
        exec_inst: ExecInstFlags::NONE,
        term_price_scale: 2,
        term_qty_scale: 0,
        qty: nz_qty(q, 0),
        limit_px: None,
        stop_px: Some(px(stop)),
        display_qty: None,
        min_qty: None,
        price_spec: PriceSpec::None,
        expire_at: None,
        user_data: UserData(0),
    }
}

fn send_and_ack(
    reg: &mut ClientRegistry,
    spec: &ChildOrderSpec,
    vid: &str,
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
                exec_inst: spec.exec_inst,
                term_price_scale: spec.term_price_scale,
                term_qty_scale: spec.term_qty_scale,
                qty: spec.qty,
                limit_px: spec.limit_px,
                stop_px: spec.stop_px,
                display_qty: spec.display_qty,
                min_qty: spec.min_qty,
                price_spec: spec.price_spec,
                expire_at: spec.expire_at,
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
                venue_order_id: Some(ven(vid)),
                obs_boundary: None,
                ts: Timestamp(ts_ack),
            },
            &mut buf,
        )
        .expect("ack new");
    key
}

fn fill_scaled(
    reg: &mut ClientRegistry,
    key: OrderKey,
    eid: &str,
    last_qty: NonZeroQty,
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
                exec_id: exec_id(eid),
                last_qty,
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
        .expect("fill");
}

fn bust_fill(reg: &mut ClientRegistry, key: OrderKey, busted_eid: &str, ts: u64) {
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];
    let bust_id = format!("BUST-{busted_eid}");
    let _ = reg
        .apply(
            ClientInput::OnTradeCancel {
                target: OrderRef::Key(key),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                exec_id: exec_id(&bust_id),
                exec_ref_id: exec_id(busted_eid),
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
        .expect("trade cancel");
}

fn send_and_ack_cancel(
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
                target: OrderRef::Key(key),
                req_cl_ord_id,
                ts: Timestamp(ts_send),
            },
            &mut buf,
        )
        .expect("send cancel");
    let _ = reg
        .apply(
            ClientInput::OnCanceled {
                target: OrderRef::Key(key),
                cl_ord_id: Some(req_cl_ord_id),
                venue_order_id: None,
                obs_boundary: None,
                reported_cum: None,
                reported_leaves: None,
                reported_avg_px: None,
                ts: Timestamp(ts_ack),
            },
            &mut buf,
        )
        .expect("ack canceled");
}

// ---------------------------------------------------------------------------
// #162: Normalize quantity scales in multi-leg unit bounds
// ---------------------------------------------------------------------------

#[test]
fn issue_162_mixed_scale_unit_bounds_and_fractional_ratio_imbalance() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(16, [0x62; 16])).expect("reg");
    let mut tracker = MultiLegTracker::new();

    // Exact #162 reproduction: 1:1 legs with target 10 each; leg A executes 1.50 (150@2),
    // leg B executes 1 (1@0).
    let ka = send_and_ack(
        &mut reg,
        &limit_spec("M162-A", Side::Buy, 10, 10_000),
        "VA",
        1,
        2,
    );
    let kb = send_and_ack(
        &mut reg,
        &limit_spec("M162-B", Side::Sell, 10, 10_000),
        "VB",
        3,
        4,
    );
    let ml1 = tracker
        .register_multileg(&[
            MultiLegLegSpec {
                order_key: ka,
                instrument_id: inst("SYM-A"),
                side: Side::Buy,
                ratio: 1,
                target_qty: nz_qty(10, 0),
            },
            MultiLegLegSpec {
                order_key: kb,
                instrument_id: inst("SYM-B"),
                side: Side::Sell,
                ratio: 1,
                target_qty: nz_qty(10, 0),
            },
        ])
        .expect("register");

    fill_scaled(&mut reg, ka, "E162-A1", nz_qty(150, 2), 10_000, 10);
    let ev_a = tracker
        .on_order_update(ka, &reg.get_order(ka).expect("va"))
        .expect("update a");
    assert!(ev_a.contains(&MultiLegEvent::RatioImbalance {
        multi_leg_id: ml1,
        min_units: 0,
        max_units: 1,
    }));

    fill_scaled(&mut reg, kb, "E162-B1", nz_qty(1, 0), 10_000, 11);
    let ev_b = tracker
        .on_order_update(kb, &reg.get_order(kb).expect("vb"))
        .expect("update b");

    let order = tracker.get(ml1).expect("ml1");
    // Expected whole-unit bounds (1, 1), NOT (1, 150).
    assert_eq!(order.unit_bounds(), (1, 1));
    assert!(!order.is_ratio_balanced());
    assert!(ev_b.contains(&MultiLegEvent::RatioImbalance {
        multi_leg_id: ml1,
        min_units: 1,
        max_units: 1,
    }));

    // Non-unit ratio 1:2 with mixed scales: leg C fills 1.50 (150@2, ratio 1 -> 1 unit),
    // leg D fills 3.00 (300@2, ratio 2 -> 1 unit) -> balanced; then leg D fills +1 (4.00 -> 2 units).
    let kc = send_and_ack(
        &mut reg,
        &limit_spec("M162-C", Side::Buy, 10, 10_000),
        "VC",
        20,
        21,
    );
    let kd = send_and_ack(
        &mut reg,
        &limit_spec("M162-D", Side::Sell, 20, 10_000),
        "VD",
        22,
        23,
    );
    let ml2 = tracker
        .register_multileg(&[
            MultiLegLegSpec {
                order_key: kc,
                instrument_id: inst("SYM-C"),
                side: Side::Buy,
                ratio: 1,
                target_qty: nz_qty(10, 0),
            },
            MultiLegLegSpec {
                order_key: kd,
                instrument_id: inst("SYM-D"),
                side: Side::Sell,
                ratio: 2,
                target_qty: nz_qty(20, 0),
            },
        ])
        .expect("register 1:2");

    fill_scaled(&mut reg, kc, "E162-C1", nz_qty(150, 2), 10_000, 30);
    let _ = tracker
        .on_order_update(kc, &reg.get_order(kc).expect("vc"))
        .expect("uc");

    fill_scaled(&mut reg, kd, "E162-D1", nz_qty(3, 0), 10_000, 31);
    let ev_d1 = tracker
        .on_order_update(kd, &reg.get_order(kd).expect("vd"))
        .expect("ud1");
    assert!(
        !ev_d1
            .iter()
            .any(|e| matches!(e, MultiLegEvent::RatioImbalance { .. })),
        "1.50@ratio 1 and 3@ratio 2 must be exactly ratio-balanced"
    );
    assert_eq!(tracker.get(ml2).expect("ml2").unit_bounds(), (1, 1));
    assert!(tracker.get(ml2).expect("ml2").is_ratio_balanced());

    fill_scaled(&mut reg, kd, "E162-D2", nz_qty(1, 0), 10_000, 32);
    let ev_d2 = tracker
        .on_order_update(kd, &reg.get_order(kd).expect("vd"))
        .expect("ud2");
    assert!(ev_d2.contains(&MultiLegEvent::RatioImbalance {
        multi_leg_id: ml2,
        min_units: 1,
        max_units: 2,
    }));
    assert_eq!(tracker.get(ml2).expect("ml2").unit_bounds(), (1, 2));
}

// ---------------------------------------------------------------------------
// #163 & #168 item 3: Reject exhausted strategy/group/request ID counters
// ---------------------------------------------------------------------------

#[test]
fn issue_163_multileg_counter_exhaustion_and_atomic_batch() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(16, [0x63; 16])).expect("reg");

    // Part 1: Strategy ID exhaustion at u64::MAX preserves first strategy and order bindings.
    let mut tracker = MultiLegTracker::with_config(MultiLegConfig {
        id_prefix: String::from("ML163"),
        next_id: Some(u64::MAX),
        next_cancel_seq: Some(1),
        max_cancel_retries: 3,
    })
    .expect("config");

    let k0 = send_and_ack(
        &mut reg,
        &limit_spec("ML163-0", Side::Buy, 10, 10_000),
        "V0",
        1,
        2,
    );
    let k1 = send_and_ack(
        &mut reg,
        &limit_spec("ML163-1", Side::Sell, 10, 10_000),
        "V1",
        3,
        4,
    );
    let k2 = send_and_ack(
        &mut reg,
        &limit_spec("ML163-2", Side::Buy, 10, 10_000),
        "V2",
        5,
        6,
    );
    let k3 = send_and_ack(
        &mut reg,
        &limit_spec("ML163-3", Side::Sell, 10, 10_000),
        "V3",
        7,
        8,
    );

    let ml1 = tracker
        .register_multileg(&[
            MultiLegLegSpec {
                order_key: k0,
                instrument_id: inst("A"),
                side: Side::Buy,
                ratio: 1,
                target_qty: nz_qty(10, 0),
            },
            MultiLegLegSpec {
                order_key: k1,
                instrument_id: inst("B"),
                side: Side::Sell,
                ratio: 1,
                target_qty: nz_qty(10, 0),
            },
        ])
        .expect("first registration at u64::MAX succeeds");
    assert_eq!(ml1, MultiLegId(u64::MAX));

    let err = tracker
        .register_multileg(&[
            MultiLegLegSpec {
                order_key: k2,
                instrument_id: inst("C"),
                side: Side::Buy,
                ratio: 1,
                target_qty: nz_qty(10, 0),
            },
            MultiLegLegSpec {
                order_key: k3,
                instrument_id: inst("D"),
                side: Side::Sell,
                ratio: 1,
                target_qty: nz_qty(10, 0),
            },
        ])
        .expect_err("second registration must fail with CounterExhausted");
    assert_eq!(
        err,
        MultiLegError::CounterExhausted {
            counter: "multi_leg_id"
        }
    );
    // Existing strategy and bindings are completely intact; rejected keys are unbound.
    assert_eq!(tracker.active_count(), 1);
    assert_eq!(tracker.multi_leg_for_order(k0), Some(ml1));
    assert_eq!(tracker.multi_leg_for_order(k1), Some(ml1));
    assert_eq!(tracker.multi_leg_for_order(k2), None);
    assert_eq!(tracker.multi_leg_for_order(k3), None);
    let preserved = tracker.get(ml1).expect("preserved");
    assert_eq!(preserved.legs[0].order_key, k0);
    assert_eq!(preserved.legs[1].order_key, k1);

    // Part 2: Cancel sequence batch exhaustion is atomic (no partial batch, no leg/counter mutation).
    let mut tracker2 = MultiLegTracker::with_config(MultiLegConfig {
        id_prefix: String::from("ML163B"),
        next_id: Some(1),
        next_cancel_seq: Some(u64::MAX),
        max_cancel_retries: 3,
    })
    .expect("config2");
    let ml2 = tracker2
        .register_multileg(&[
            MultiLegLegSpec {
                order_key: k0,
                instrument_id: inst("A"),
                side: Side::Buy,
                ratio: 1,
                target_qty: nz_qty(10, 0),
            },
            MultiLegLegSpec {
                order_key: k1,
                instrument_id: inst("B"),
                side: Side::Sell,
                ratio: 1,
                target_qty: nz_qty(10, 0),
            },
        ])
        .expect("register");
    let cxl_err = tracker2
        .cancel_remaining_legs(ml2, Timestamp(10))
        .expect_err("2-leg batch at u64::MAX must fail atomically");
    assert_eq!(
        cxl_err,
        MultiLegError::CounterExhausted {
            counter: "cancel_seq"
        }
    );
    assert_eq!(tracker2.config().next_cancel_seq, Some(u64::MAX));
    let order2 = tracker2.get(ml2).expect("ml2");
    assert!(!order2.legs[0].cancel_requested);
    assert!(!order2.legs[1].cancel_requested);

    // Part 3: At u64::MAX - 1, a 2-leg batch succeeds with unique IDs, and a subsequent retry fails.
    let mut tracker3 = MultiLegTracker::with_config(MultiLegConfig {
        id_prefix: String::from("ML163C"),
        next_id: Some(1),
        next_cancel_seq: Some(u64::MAX - 1),
        max_cancel_retries: 3,
    })
    .expect("config3");
    let ml3 = tracker3
        .register_multileg(&[
            MultiLegLegSpec {
                order_key: k0,
                instrument_id: inst("A"),
                side: Side::Buy,
                ratio: 1,
                target_qty: nz_qty(10, 0),
            },
            MultiLegLegSpec {
                order_key: k1,
                instrument_id: inst("B"),
                side: Side::Sell,
                ratio: 1,
                target_qty: nz_qty(10, 0),
            },
        ])
        .expect("register");
    let acts = tracker3
        .cancel_remaining_legs(ml3, Timestamp(20))
        .expect("2-leg batch at u64::MAX - 1 succeeds");
    assert_eq!(acts.len(), 2);
    let ids: BTreeSet<ClOrdId> = acts
        .iter()
        .map(|a| match a {
            MultiLegAction::CancelLeg { req_cl_ord_id, .. } => *req_cl_ord_id,
            _ => unreachable!(),
        })
        .collect();
    assert_eq!(ids.len(), 2, "all cancel ClOrdIds must be unique");

    assert!(tracker3.on_cancel_rejected(k0));
    let retry_err = tracker3
        .cancel_remaining_legs(ml3, Timestamp(21))
        .expect_err("retry after u64::MAX must fail with CounterExhausted");
    assert_eq!(
        retry_err,
        MultiLegError::CounterExhausted {
            counter: "cancel_seq"
        }
    );
    assert!(!tracker3.get(ml3).expect("ml3").legs[0].cancel_requested);
}

#[test]
fn issue_163_and_168_3_orchestrator_counter_exhaustion_and_atomic_batch() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(16, [0x68; 16])).expect("reg");

    // Part 1: Group ID exhaustion at u64::MAX preserves first group and bindings.
    let mut orch = ContingentOrchestrator::with_config(OrchestratorConfig {
        id_prefix: String::from("o163"),
        next_group_id: Some(u64::MAX),
        next_cancel_seq: Some(1),
        max_cancel_retries: 3,
    })
    .expect("config");

    let a = send_and_ack(
        &mut reg,
        &limit_spec("O163-A", Side::Sell, 10, 10_500),
        "VA",
        1,
        2,
    );
    let b = send_and_ack(
        &mut reg,
        &stop_spec("O163-B", Side::Sell, 10, 9_500),
        "VB",
        3,
        4,
    );
    let c = send_and_ack(
        &mut reg,
        &limit_spec("O163-C", Side::Sell, 10, 10_600),
        "VC",
        5,
        6,
    );
    let d = send_and_ack(
        &mut reg,
        &stop_spec("O163-D", Side::Sell, 10, 9_400),
        "VD",
        7,
        8,
    );

    let g1 = orch
        .register_oco(a, b, OcoCancelPolicy::OnFirstFill)
        .expect("first group at u64::MAX succeeds");
    assert_eq!(g1, GroupId(u64::MAX));

    assert_eq!(
        orch.register_oco(c, d, OcoCancelPolicy::OnFirstFill),
        Err(ContingentError::CounterExhausted {
            counter: "group_id"
        })
    );
    assert_eq!(
        orch.register_oto(
            c,
            limit_spec("CH", Side::Sell, 10, 10_500),
            TriggerPolicy::OnFullFill
        ),
        Err(ContingentError::CounterExhausted {
            counter: "group_id"
        })
    );
    assert_eq!(
        orch.register_bracket(
            c,
            limit_spec("TP", Side::Sell, 10, 10_500),
            stop_spec("SL", Side::Sell, 10, 9_500),
            TriggerPolicy::OnFullFill,
            OcoCancelPolicy::OnFirstFill,
        ),
        Err(ContingentError::CounterExhausted {
            counter: "group_id"
        })
    );
    // First group intact; rejected keys remain unbound.
    assert_eq!(orch.len(), 1);
    assert_eq!(orch.group_for_order(a), Some((g1, LegRole::OcoA)));
    assert_eq!(orch.group_for_order(b), Some((g1, LegRole::OcoB)));
    assert_eq!(orch.group_for_order(c), None);
    assert_eq!(orch.group_for_order(d), None);

    // Part 2: cancel_group batch exhaustion at u64::MAX is atomic.
    let mut orch2 = ContingentOrchestrator::with_config(OrchestratorConfig {
        id_prefix: String::from("o163b"),
        next_group_id: Some(1),
        next_cancel_seq: Some(u64::MAX),
        max_cancel_retries: 3,
    })
    .expect("config2");
    let g2 = orch2
        .register_oco(a, b, OcoCancelPolicy::OnFirstFill)
        .expect("oco");
    let err = orch2
        .cancel_group(g2, Timestamp(10))
        .expect_err("2-leg cancel_group at u64::MAX must fail atomically");
    assert_eq!(
        err,
        ContingentError::CounterExhausted {
            counter: "cancel_seq"
        }
    );
    assert_eq!(orch2.config().next_cancel_seq, Some(u64::MAX));
    let grp2 = orch2.get_group(g2).expect("g2");
    assert_eq!(grp2.status, GroupStatus::Active);
    assert!(!grp2.legs[0].cancel_requested);
    assert!(!grp2.legs[1].cancel_requested);

    // Part 3: Single cancel consumes u64::MAX; subsequent cancel-reject retry fails cleanly.
    fill_scaled(&mut reg, a, "E163-A", nz_qty(10, 0), 10_500, 11);
    let out = orch2
        .on_order_update(a, &reg.get_order(a).expect("va"), Timestamp(11))
        .expect("single cancel at u64::MAX succeeds");
    assert_eq!(out.actions.len(), 1);
    let retry_err = orch2
        .on_cancel_rejected(b, Timestamp(12))
        .expect_err("retry after u64::MAX must fail with CounterExhausted");
    assert_eq!(
        retry_err,
        ContingentError::CounterExhausted {
            counter: "cancel_seq"
        }
    );

    // Part 4: Bracket 2-exit resize batch exhaustion at u64::MAX is atomic.
    let mut orch3 = ContingentOrchestrator::with_config(OrchestratorConfig {
        id_prefix: String::from("o163c"),
        next_group_id: Some(1),
        next_cancel_seq: Some(u64::MAX),
        max_cancel_retries: 3,
    })
    .expect("config3");
    let entry = send_and_ack(
        &mut reg,
        &limit_spec("BR163-E", Side::Buy, 10, 10_000),
        "VE163",
        20,
        21,
    );
    let g3 = orch3
        .register_bracket(
            entry,
            limit_spec("BR163-TP", Side::Sell, 10, 10_500),
            stop_spec("BR163-SL", Side::Sell, 10, 9_500),
            TriggerPolicy::OnFirstFill,
            OcoCancelPolicy::OnFirstFill,
        )
        .expect("bracket");
    fill_scaled(&mut reg, entry, "E163-E1", nz_qty(2, 0), 10_000, 22);
    let trig = orch3
        .on_order_update(entry, &reg.get_order(entry).expect("ve"), Timestamp(22))
        .expect("trigger");
    for act in trig.actions {
        if let ContingentAction::SubmitOrder { role, spec, .. } = act {
            let vid = if role == LegRole::TakeProfit {
                "VTP163"
            } else {
                "VSL163"
            };
            let k = send_and_ack(&mut reg, &spec, vid, 23, 24);
            orch3.bind_triggered_leg(g3, role, k).expect("bind");
        }
    }
    fill_scaled(&mut reg, entry, "E163-E2", nz_qty(3, 0), 10_000, 25);
    let rsz_err = orch3
        .on_order_update(entry, &reg.get_order(entry).expect("ve"), Timestamp(25))
        .expect_err("2-leg resize batch at u64::MAX must fail atomically");
    assert_eq!(
        rsz_err,
        ContingentError::CounterExhausted {
            counter: "cancel_seq"
        }
    );
    assert_eq!(orch3.config().next_cancel_seq, Some(u64::MAX));
    let grp3 = orch3.get_group(g3).expect("g3");
    assert_eq!(grp3.legs[1].resize_requested_qty, None);
    assert_eq!(grp3.legs[2].resize_requested_qty, None);
}

// ---------------------------------------------------------------------------
// #164: Reference full-scan differential test for incremental MultiLegTracker
// ---------------------------------------------------------------------------

struct ReferenceMultiLeg {
    id: MultiLegId,
    status: MultiLegStatus,
    legs: Vec<MultiLegLegState>,
}

impl ReferenceMultiLeg {
    fn new(id: MultiLegId, specs: &[MultiLegLegSpec]) -> Self {
        let legs = specs
            .iter()
            .enumerate()
            .map(|(i, s)| MultiLegLegState {
                leg_id: ordstate_contingent::LegId(i as u16),
                order_key: s.order_key,
                instrument_id: s.instrument_id,
                side: s.side,
                ratio: s.ratio,
                target_qty: s.target_qty,
                cum_qty_raw: 0,
                avg_px: None,
                notional_raw: 0,
                last_status: OrdStatus::PendingNew,
                is_terminal: false,
                cancel_requested: false,
                cancel_pending_observed: false,
                cancel_retry_count: 0,
                cancel_failed: false,
            })
            .collect();
        Self {
            id,
            status: MultiLegStatus::Working,
            legs,
        }
    }

    fn cmp_progress(a: &MultiLegLegState, b: &MultiLegLegState) -> Ordering {
        let sa = a.target_qty.scale();
        let sb = b.target_qty.scale();
        let (ca, cb) = match sa.cmp(&sb) {
            Ordering::Equal => (i128::from(a.cum_qty_raw), i128::from(b.cum_qty_raw)),
            Ordering::Greater => (
                i128::from(a.cum_qty_raw),
                i128::from(b.cum_qty_raw) * 10_i128.pow(u32::from(sa - sb)),
            ),
            Ordering::Less => (
                i128::from(a.cum_qty_raw) * 10_i128.pow(u32::from(sb - sa)),
                i128::from(b.cum_qty_raw),
            ),
        };
        (ca * i128::from(b.ratio)).cmp(&(cb * i128::from(a.ratio)))
    }

    fn on_update(&mut self, leg_idx: usize, view: &OrderView) -> Vec<MultiLegEvent> {
        let prev_status = self.status;
        let leg = &mut self.legs[leg_idx];
        let expected_scale = leg.target_qty.scale();
        let found_scale = view.cum_executed.scale();
        let new_cum = match found_scale.cmp(&expected_scale) {
            Ordering::Equal => view.cum_executed.mantissa(),
            Ordering::Greater => {
                let f = 10_i64.pow(u32::from(found_scale - expected_scale));
                leg.target_qty =
                    NonZeroQty::try_new(leg.target_qty.mantissa() * f, found_scale).expect("widen");
                leg.cum_qty_raw *= f;
                view.cum_executed.mantissa()
            }
            Ordering::Less => {
                let f = 10_i64.pow(u32::from(expected_scale - found_scale));
                view.cum_executed.mantissa() * f
            }
        };
        let prev_cum = leg.cum_qty_raw;
        let prev_terminal = leg.is_terminal;
        let new_terminal = matches!(
            view.ord_status,
            OrdStatus::Filled | OrdStatus::Canceled | OrdStatus::Rejected | OrdStatus::Expired
        );
        leg.cum_qty_raw = new_cum;
        leg.last_status = view.ord_status;
        leg.is_terminal = new_terminal;

        let mut events = Vec::new();
        if new_cum == prev_cum && new_terminal == prev_terminal {
            return events;
        }
        if new_cum > prev_cum {
            events.push(MultiLegEvent::LegFillProgress {
                multi_leg_id: self.id,
                leg_id: leg.leg_id,
                order_key: leg.order_key,
                cum_qty_raw: new_cum,
                target_qty_raw: leg.target_qty.mantissa(),
            });
        }

        // Full O(N) reference scan over all legs.
        let mut all_filled = true;
        let mut all_terminal = true;
        let mut any_terminal = false;
        let mut filled_legs: u16 = 0;
        let mut min_units = i64::MAX;
        let mut max_units = i64::MIN;
        let mut max_idx = 0usize;
        for (i, l) in self.legs.iter().enumerate() {
            if !l.is_fully_filled() {
                all_filled = false;
            }
            if l.is_terminal {
                any_terminal = true;
            } else {
                all_terminal = false;
            }
            if l.cum_qty_raw > 0 {
                filled_legs += 1;
            }
            let u = l.completed_units();
            min_units = min_units.min(u);
            max_units = max_units.max(u);
            if Self::cmp_progress(l, &self.legs[max_idx]) == Ordering::Greater {
                max_idx = i;
            }
        }
        let any_fill = filled_legs > 0;
        if all_filled {
            self.status = MultiLegStatus::Filled;
            if prev_status != MultiLegStatus::Filled {
                events.push(MultiLegEvent::MultiLegFilled {
                    multi_leg_id: self.id,
                });
            }
            return events;
        }
        if all_terminal && !any_fill {
            self.status = MultiLegStatus::Canceled;
            if prev_status != MultiLegStatus::Canceled {
                events.push(MultiLegEvent::MultiLegCanceled {
                    multi_leg_id: self.id,
                });
            }
            return events;
        }
        if any_fill && any_terminal {
            let max_leg = self.legs[max_idx];
            let short_legs = self
                .legs
                .iter()
                .filter(|l| l.is_terminal && Self::cmp_progress(l, &max_leg) == Ordering::Less)
                .count() as u16;
            if short_legs > 0 {
                let was = prev_status == MultiLegStatus::LeggedOut;
                self.status = MultiLegStatus::LeggedOut;
                if !was {
                    events.push(MultiLegEvent::LeggedOut {
                        multi_leg_id: self.id,
                        filled_legs,
                        short_legs,
                    });
                }
                return events;
            }
        }
        if all_terminal && any_fill {
            self.status = MultiLegStatus::PartiallyFilledClosed;
            if prev_status != MultiLegStatus::PartiallyFilledClosed {
                events.push(MultiLegEvent::MultiLegPartiallyFilledClosed {
                    multi_leg_id: self.id,
                });
            }
            return events;
        }
        if any_fill {
            self.status = MultiLegStatus::PartiallyFilled;
            let balanced = self
                .legs
                .windows(2)
                .all(|w| Self::cmp_progress(&w[0], &w[1]) == Ordering::Equal);
            if !balanced {
                events.push(MultiLegEvent::RatioImbalance {
                    multi_leg_id: self.id,
                    min_units,
                    max_units,
                });
            }
        } else {
            self.status = MultiLegStatus::Working;
        }
        events
    }
}

#[test]
fn issue_164_multileg_differential_reference_scan() {
    run_issue_164_differential(&[1, 2, 1, 3, 2, 1, 1, 2], "S8");
    run_issue_164_differential(&[1, 2, 1, 3, 2, 1, 1, 2, 3, 1, 2, 1], "L12");
}

fn run_issue_164_differential(ratios: &[u32], tag: &str) {
    let n = ratios.len();
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(64, [0x64; 16])).expect("reg");
    let mut tracker = MultiLegTracker::new();

    let mut keys = Vec::with_capacity(n);
    let mut specs = Vec::with_capacity(n);
    for (i, &ratio) in ratios.iter().enumerate() {
        let target = i64::from(ratio) * 10;
        let k = send_and_ack(
            &mut reg,
            &limit_spec(
                &format!("ML164-{tag}-{i}"),
                if i % 2 == 0 { Side::Buy } else { Side::Sell },
                target,
                10_000,
            ),
            &format!("V164-{tag}-{i}"),
            (i as u64) * 2 + 1,
            (i as u64) * 2 + 2,
        );
        keys.push(k);
        specs.push(MultiLegLegSpec {
            order_key: k,
            instrument_id: inst(&format!("S{i}")),
            side: if i % 2 == 0 { Side::Buy } else { Side::Sell },
            ratio,
            target_qty: nz_qty(target, 0),
        });
    }

    let ml_id = tracker.register_multileg(&specs).expect("register");
    let mut reference = ReferenceMultiLeg::new(ml_id, &specs);

    let check = |tracker: &mut MultiLegTracker,
                 reference: &mut ReferenceMultiLeg,
                 reg: &ClientRegistry,
                 idx: usize| {
        let view = reg.get_order(keys[idx]).expect("view");
        let got = tracker.on_order_update(keys[idx], &view).expect("opt");
        let exp = reference.on_update(idx, &view);
        assert_eq!(got, exp, "event mismatch on leg {idx}");
        let order = tracker.get(ml_id).expect("order");
        assert_eq!(
            order.status, reference.status,
            "status mismatch on leg {idx}"
        );
    };

    // 1. Unchanged updates on all legs (no-op control).
    for i in 0..n {
        check(&mut tracker, &mut reference, &reg, i);
    }

    // 2. Fractional fill on leg 0 (widens scale 0 -> 2: 1.50 units).
    fill_scaled(&mut reg, keys[0], "E0-FRAC", nz_qty(150, 2), 10_000, 100);
    check(&mut tracker, &mut reference, &reg, 0);

    // 3. Partial fills across all remaining legs to reach 1 unit each (leg 0 is at 1.50).
    for i in 1..n {
        fill_scaled(
            &mut reg,
            keys[i],
            &format!("E{i}-U1"),
            nz_qty(i64::from(ratios[i]), 0),
            10_000,
            100 + i as u64,
        );
        check(&mut tracker, &mut reference, &reg, i);
    }

    // 4. Bust leg 0's fractional fill (regresses back to 0) then refill to 1 -> balanced!
    bust_fill(&mut reg, keys[0], "E0-FRAC", 120);
    check(&mut tracker, &mut reference, &reg, 0);
    fill_scaled(&mut reg, keys[0], "E0-U1", nz_qty(1, 0), 10_000, 121);
    check(&mut tracker, &mut reference, &reg, 0);
    assert!(tracker.get(ml_id).expect("ml").is_ratio_balanced());

    // 5. Fill all legs completely -> MultiLegFilled.
    for i in 0..n {
        fill_scaled(
            &mut reg,
            keys[i],
            &format!("E{i}-REST"),
            nz_qty(i64::from(ratios[i]) * 9, 0),
            10_000,
            200 + i as u64,
        );
        check(&mut tracker, &mut reference, &reg, i);
    }
    assert_eq!(
        tracker.get(ml_id).expect("ml").status,
        MultiLegStatus::Filled
    );

    // 6. Post-terminal trade bust on leg 3 -> regresses from Filled to PartiallyFilled + RatioImbalance.
    bust_fill(&mut reg, keys[3], "E3-REST", 250);
    check(&mut tracker, &mut reference, &reg, 3);
    assert_eq!(
        tracker.get(ml_id).expect("ml").status,
        MultiLegStatus::PartiallyFilled
    );

    // 7. Cancel leg 3 short -> LeggedOut with short_legs == 1.
    send_and_ack_cancel(&mut reg, keys[3], cl("CXL-3"), 260, 261);
    check(&mut tracker, &mut reference, &reg, 3);
    assert_eq!(
        tracker.get(ml_id).expect("ml").status,
        MultiLegStatus::LeggedOut
    );
}

// ---------------------------------------------------------------------------
// #168 item 1: Post-terminal busts and late fills on Completed / Canceled groups
// ---------------------------------------------------------------------------

#[test]
fn issue_168_1_post_terminal_bust_and_late_fill_on_completed_and_canceled_groups() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(32, [0x16; 16])).expect("reg");
    let mut orch = ContingentOrchestrator::new();

    // Case A: Bracket Completed -> bust of TP fill -> UnprotectedPosition + purge blocked until TP closes.
    let entry_a = send_and_ack(
        &mut reg,
        &limit_spec("B168A-E", Side::Buy, 10, 10_000),
        "VEA",
        1,
        2,
    );
    let ga = orch
        .register_bracket(
            entry_a,
            limit_spec("B168A-TP", Side::Sell, 10, 10_500),
            stop_spec("B168A-SL", Side::Sell, 10, 9_500),
            TriggerPolicy::OnFullFill,
            OcoCancelPolicy::OnFirstFill,
        )
        .expect("bracket a");

    fill_scaled(&mut reg, entry_a, "EA-1", nz_qty(10, 0), 10_000, 3);
    let trig_a = orch
        .on_order_update(entry_a, &reg.get_order(entry_a).expect("vea"), Timestamp(3))
        .expect("trig");
    let (mut tp_a, mut sl_a) = (None, None);
    for act in trig_a.actions {
        if let ContingentAction::SubmitOrder { role, spec, .. } = act {
            let k = send_and_ack(
                &mut reg,
                &spec,
                if role == LegRole::TakeProfit {
                    "VTPA"
                } else {
                    "VSLA"
                },
                4,
                5,
            );
            orch.bind_triggered_leg(ga, role, k).expect("bind");
            if role == LegRole::TakeProfit {
                tp_a = Some(k);
            } else {
                sl_a = Some(k);
            }
        }
    }
    let tp_a = tp_a.expect("tp_a");
    let sl_a = sl_a.expect("sl_a");

    fill_scaled(&mut reg, tp_a, "ETPA-1", nz_qty(10, 0), 10_500, 6);
    let tp_out = orch
        .on_order_update(tp_a, &reg.get_order(tp_a).expect("vtpa"), Timestamp(6))
        .expect("tp fill");
    let sl_cxl = match tp_out.actions.first() {
        Some(ContingentAction::CancelOrder { req_cl_ord_id, .. }) => *req_cl_ord_id,
        other => panic!("expected CancelOrder for SL, got {other:?}"),
    };
    send_and_ack_cancel(&mut reg, sl_a, sl_cxl, 7, 8);
    let comp_out = orch
        .on_order_update(sl_a, &reg.get_order(sl_a).expect("vsla"), Timestamp(8))
        .expect("completed");
    assert_eq!(
        comp_out.events,
        vec![ContingentEvent::GroupCompleted { group_id: ga }]
    );
    assert_eq!(
        orch.get_group(ga).expect("ga").status,
        GroupStatus::Completed
    );

    // Duplicate no-op update while Completed does nothing.
    let dup = orch
        .on_order_update(tp_a, &reg.get_order(tp_a).expect("vtpa"), Timestamp(9))
        .expect("dup");
    assert!(dup.is_empty());

    // Trade bust on TP fill after Completed: TP reopens to New with cum 0!
    bust_fill(&mut reg, tp_a, "ETPA-1", 10);
    let bust_out = orch
        .on_order_update(tp_a, &reg.get_order(tp_a).expect("vtpa"), Timestamp(10))
        .expect("post-terminal bust");
    assert_eq!(
        orch.get_group(ga).expect("ga").status,
        GroupStatus::UnprotectedPosition
    );
    assert_eq!(
        bust_out.events,
        vec![ContingentEvent::UnprotectedPosition {
            group_id: ga,
            entry_key: entry_a,
            executed_qty: qty(10, 0),
        }]
    );
    // Purge must be blocked while reopened TP is still open!
    assert_eq!(
        orch.purge_terminal_group(ga),
        Err(ContingentError::GroupNotTerminal(ga))
    );
    // Once host cancels the reopened TP, purge succeeds.
    send_and_ack_cancel(&mut reg, tp_a, cl("HOST-CXL-TPA"), 11, 12);
    let close_out = orch
        .on_order_update(tp_a, &reg.get_order(tp_a).expect("vtpa"), Timestamp(12))
        .expect("tp closed");
    assert!(close_out.is_empty());
    assert_eq!(orch.purge_terminal_group(ga), Ok(()));

    // Case B: OTO Completed -> bust of Entry fill -> UnprotectedPosition (executed_qty: 0).
    let entry_b = send_and_ack(
        &mut reg,
        &limit_spec("O168B-E", Side::Buy, 10, 10_000),
        "VEB",
        20,
        21,
    );
    let gb = orch
        .register_oto(
            entry_b,
            limit_spec("O168B-CH", Side::Sell, 10, 10_500),
            TriggerPolicy::OnFullFill,
        )
        .expect("oto b");
    fill_scaled(&mut reg, entry_b, "EB-1", nz_qty(10, 0), 10_000, 22);
    let trig_b = orch
        .on_order_update(
            entry_b,
            &reg.get_order(entry_b).expect("veb"),
            Timestamp(22),
        )
        .expect("trig b");
    let child_b = match trig_b.actions.first() {
        Some(ContingentAction::SubmitOrder { spec, .. }) => {
            let k = send_and_ack(&mut reg, spec, "VCHB", 23, 24);
            orch.bind_triggered_leg(gb, LegRole::Child, k)
                .expect("bind");
            k
        }
        other => panic!("expected SubmitOrder, got {other:?}"),
    };
    fill_scaled(&mut reg, child_b, "ECHB-1", nz_qty(10, 0), 10_500, 25);
    let done_b = orch
        .on_order_update(
            child_b,
            &reg.get_order(child_b).expect("vchb"),
            Timestamp(25),
        )
        .expect("done b");
    assert_eq!(
        done_b.events,
        vec![ContingentEvent::GroupCompleted { group_id: gb }]
    );

    bust_fill(&mut reg, entry_b, "EB-1", 26);
    let bust_b = orch
        .on_order_update(
            entry_b,
            &reg.get_order(entry_b).expect("veb"),
            Timestamp(26),
        )
        .expect("bust entry b");
    assert_eq!(
        orch.get_group(gb).expect("gb").status,
        GroupStatus::UnprotectedPosition
    );
    assert_eq!(
        bust_b.events,
        vec![ContingentEvent::UnprotectedPosition {
            group_id: gb,
            entry_key: entry_b,
            executed_qty: qty(0, 0),
        }]
    );
    assert_eq!(
        orch.purge_terminal_group(gb),
        Err(ContingentError::GroupNotTerminal(gb))
    );

    // Case C: OCO Completed -> late fill on canceled sibling -> DualFillAnomaly.
    let oco_a = send_and_ack(
        &mut reg,
        &limit_spec("OCO168-A", Side::Sell, 10, 10_500),
        "VOA",
        30,
        31,
    );
    let oco_b = send_and_ack(
        &mut reg,
        &stop_spec("OCO168-B", Side::Sell, 10, 9_500),
        "VOB",
        32,
        33,
    );
    let gc = orch
        .register_oco(oco_a, oco_b, OcoCancelPolicy::OnFirstFill)
        .expect("oco c");
    fill_scaled(&mut reg, oco_a, "EOA-1", nz_qty(10, 0), 10_500, 34);
    let oco_out = orch
        .on_order_update(oco_a, &reg.get_order(oco_a).expect("voa"), Timestamp(34))
        .expect("oco a fill");
    let oco_b_cxl = match oco_out.actions.first() {
        Some(ContingentAction::CancelOrder { req_cl_ord_id, .. }) => *req_cl_ord_id,
        other => panic!("expected CancelOrder, got {other:?}"),
    };
    send_and_ack_cancel(&mut reg, oco_b, oco_b_cxl, 35, 36);
    let oco_done = orch
        .on_order_update(oco_b, &reg.get_order(oco_b).expect("vob"), Timestamp(36))
        .expect("oco done");
    assert_eq!(
        oco_done.events,
        vec![ContingentEvent::GroupCompleted { group_id: gc }]
    );

    // Late fill arrives on canceled OcoB before purge!
    fill_scaled(&mut reg, oco_b, "EOB-LATE", nz_qty(4, 0), 9_500, 37);
    let late_out = orch
        .on_order_update(oco_b, &reg.get_order(oco_b).expect("vob"), Timestamp(37))
        .expect("late fill on canceled sibling");
    assert_eq!(
        orch.get_group(gc).expect("gc").status,
        GroupStatus::DualFillAnomaly
    );
    assert_eq!(
        late_out.events,
        vec![ContingentEvent::DualFillAnomaly {
            group_id: gc,
            leg_a: oco_a,
            leg_b: oco_b,
        }]
    );

    // Case D: OTO Canceled (0 fills) -> late fill on canceled Entry -> UnprotectedPosition.
    let entry_d = send_and_ack(
        &mut reg,
        &limit_spec("O168D-E", Side::Buy, 10, 10_000),
        "VED",
        40,
        41,
    );
    let gd = orch
        .register_oto(
            entry_d,
            limit_spec("O168D-CH", Side::Sell, 10, 10_500),
            TriggerPolicy::OnFullFill,
        )
        .expect("oto d");
    send_and_ack_cancel(&mut reg, entry_d, cl("CXL-ED"), 42, 43);
    let cxl_d = orch
        .on_order_update(
            entry_d,
            &reg.get_order(entry_d).expect("ved"),
            Timestamp(43),
        )
        .expect("canceled d");
    assert_eq!(
        cxl_d.events,
        vec![ContingentEvent::GroupCanceled { group_id: gd }]
    );
    fill_scaled(&mut reg, entry_d, "ED-LATE", nz_qty(3, 0), 10_000, 44);
    let late_d = orch
        .on_order_update(
            entry_d,
            &reg.get_order(entry_d).expect("ved"),
            Timestamp(44),
        )
        .expect("late fill on canceled group");
    assert_eq!(
        orch.get_group(gd).expect("gd").status,
        GroupStatus::UnprotectedPosition
    );
    assert_eq!(
        late_d.events,
        vec![ContingentEvent::UnprotectedPosition {
            group_id: gd,
            entry_key: entry_d,
            executed_qty: qty(3, 0),
        }]
    );
}

// ---------------------------------------------------------------------------
// #168 item 2: ResizeOrder.new_qty matches child's term_qty_scale
// ---------------------------------------------------------------------------

#[test]
fn issue_168_2_resize_order_respects_child_term_qty_scale() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(16, [0x69; 16])).expect("reg");
    let mut orch = ContingentOrchestrator::new();
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];

    // Exact #168 item 2 reproduction (OTO OnFirstFill, entry buy 10 at scale 0, child at scale 0).
    let entry = send_and_ack(
        &mut reg,
        &limit_spec("R168-E", Side::Buy, 10, 10_000),
        "VR-E",
        1,
        2,
    );
    let g = orch
        .register_oto(
            entry,
            limit_spec("R168-CH", Side::Sell, 10, 10_500),
            TriggerPolicy::OnFirstFill,
        )
        .expect("oto");

    // 1. Fill 2 -> child submitted with qty 2@0, term_qty_scale 0.
    fill_scaled(&mut reg, entry, "ER-1", nz_qty(2, 0), 10_000, 3);
    let trig = orch
        .on_order_update(entry, &reg.get_order(entry).expect("ve"), Timestamp(3))
        .expect("trig");
    let child = match trig.actions.first() {
        Some(ContingentAction::SubmitOrder { spec, .. }) => {
            assert_eq!(spec.qty, nz_qty(2, 0));
            assert_eq!(spec.term_qty_scale, 0);
            let k = send_and_ack(&mut reg, spec, "VR-CH", 4, 5);
            orch.bind_triggered_leg(g, LegRole::Child, k).expect("bind");
            k
        }
        other => panic!("expected SubmitOrder, got {other:?}"),
    };

    // 2. Fill 0.5 (entry cum = 2.5, 25@1): rounds down to 2@0 == synced_qty -> no ResizeOrder, no ScaleMismatch!
    fill_scaled(&mut reg, entry, "ER-2", nz_qty(5, 1), 10_000, 6);
    let step2 = orch
        .on_order_update(entry, &reg.get_order(entry).expect("ve"), Timestamp(6))
        .expect("step 2.5");
    assert!(
        step2.actions.is_empty(),
        "2.5 on scale-0 child at qty 2 must not emit impossible 25@1 resize"
    );
    assert!(step2.events.is_empty());

    // 3. Fill 0.5 (entry cum = 3.0, 30@1): normalized to 3@0 -> SendReplace succeeds!
    fill_scaled(&mut reg, entry, "ER-3", nz_qty(5, 1), 10_000, 7);
    let step3 = orch
        .on_order_update(entry, &reg.get_order(entry).expect("ve"), Timestamp(7))
        .expect("step 3.0");
    let (req_id, new_qty, new_disp, new_min) = match step3.actions.first() {
        Some(ContingentAction::ResizeOrder {
            req_cl_ord_id,
            new_qty,
            new_display_qty,
            new_min_qty,
            ..
        }) => (*req_cl_ord_id, *new_qty, *new_display_qty, *new_min_qty),
        other => panic!("expected ResizeOrder, got {other:?}"),
    };
    assert_eq!(new_qty, nz_qty(3, 0));
    assert_eq!(new_qty.scale(), 0);

    // Apply SendReplace directly to ClientRegistry — must succeed without ScaleMismatch!
    let _ = reg
        .apply(
            ClientInput::SendReplace {
                target: OrderRef::Key(child),
                req_cl_ord_id: req_id,
                new_qty,
                new_limit_px: FieldUpdate::Keep,
                new_stop_px: FieldUpdate::Keep,
                new_display_qty: new_disp,
                new_min_qty: new_min,
                new_price_spec: FieldUpdate::Keep,
                new_expire_at: FieldUpdate::Keep,
                ts: Timestamp(8),
            },
            &mut buf,
        )
        .expect("SendReplace at child's term_qty_scale=0 must succeed");
    let _ = reg
        .apply(
            ClientInput::OnReplaced {
                target: OrderRef::Key(child),
                cl_ord_id: Some(req_id),
                venue_order_id: None,
                obs_boundary: None,
                req_cl_ord_id: Some(req_id),
                unsolicited: false,
                new_venue_order_id: None,
                resets_cum_baseline: false,
                new_qty,
                new_limit_px: FieldUpdate::Keep,
                new_stop_px: FieldUpdate::Keep,
                new_display_qty: FieldUpdate::Keep,
                new_min_qty: FieldUpdate::Keep,
                new_price_spec: FieldUpdate::Keep,
                new_expire_at: FieldUpdate::Keep,
                ts: Timestamp(9),
            },
            &mut buf,
        )
        .expect("ack replaced");
    let _ = orch
        .on_order_update(child, &reg.get_order(child).expect("vch"), Timestamp(9))
        .expect("confirm resize");
    assert_eq!(reg.get_order(child).expect("vch").order_qty, qty(3, 0));

    // Bracket path with the same fractional entry fills (2 -> 2.5 -> 3.0).
    let b_entry = send_and_ack(
        &mut reg,
        &limit_spec("BR168-E", Side::Buy, 10, 10_000),
        "VBR-E",
        20,
        21,
    );
    let bg = orch
        .register_bracket(
            b_entry,
            limit_spec("BR168-TP", Side::Sell, 10, 10_500),
            stop_spec("BR168-SL", Side::Sell, 10, 9_500),
            TriggerPolicy::OnFirstFill,
            OcoCancelPolicy::OnFirstFill,
        )
        .expect("bracket");
    fill_scaled(&mut reg, b_entry, "EBR-1", nz_qty(2, 0), 10_000, 22);
    let btrig = orch
        .on_order_update(
            b_entry,
            &reg.get_order(b_entry).expect("vbe"),
            Timestamp(22),
        )
        .expect("btrig");
    for act in btrig.actions {
        if let ContingentAction::SubmitOrder { role, spec, .. } = act {
            let k = send_and_ack(
                &mut reg,
                &spec,
                if role == LegRole::TakeProfit {
                    "VBR-TP"
                } else {
                    "VBR-SL"
                },
                23,
                24,
            );
            orch.bind_triggered_leg(bg, role, k).expect("bind");
        }
    }
    fill_scaled(&mut reg, b_entry, "EBR-2", nz_qty(5, 1), 10_000, 25);
    let bstep2 = orch
        .on_order_update(
            b_entry,
            &reg.get_order(b_entry).expect("vbe"),
            Timestamp(25),
        )
        .expect("bstep 2.5");
    assert!(bstep2.actions.is_empty());

    fill_scaled(&mut reg, b_entry, "EBR-3", nz_qty(5, 1), 10_000, 26);
    let bstep3 = orch
        .on_order_update(
            b_entry,
            &reg.get_order(b_entry).expect("vbe"),
            Timestamp(26),
        )
        .expect("bstep 3.0");
    assert_eq!(bstep3.actions.len(), 2);
    for act in bstep3.actions {
        match act {
            ContingentAction::ResizeOrder {
                order_key,
                req_cl_ord_id,
                new_qty,
                new_display_qty,
                new_min_qty,
                ..
            } => {
                assert_eq!(new_qty, nz_qty(3, 0));
                assert_eq!(new_qty.scale(), 0);
                let _ = reg
                    .apply(
                        ClientInput::SendReplace {
                            target: OrderRef::Key(order_key),
                            req_cl_ord_id,
                            new_qty,
                            new_limit_px: FieldUpdate::Keep,
                            new_stop_px: FieldUpdate::Keep,
                            new_display_qty,
                            new_min_qty,
                            new_price_spec: FieldUpdate::Keep,
                            new_expire_at: FieldUpdate::Keep,
                            ts: Timestamp(27),
                        },
                        &mut buf,
                    )
                    .expect("bracket exit SendReplace at scale 0 must succeed");
            }
            other => panic!("expected ResizeOrder, got {other:?}"),
        }
    }
}

// ---------------------------------------------------------------------------
// #168 item 4: Disjoint cancel and replace ClOrdId formats across id_prefixes
// ---------------------------------------------------------------------------

#[test]
fn issue_168_4_disjoint_cancel_and_replace_cl_ord_ids_across_prefixes() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(16, [0x6A; 16])).expect("reg");

    // Prefix "a" emits ResizeOrder ("a-rpl-g1-1"); prefix "a-rpl" emits CancelOrder ("a-rpl-cxl-g1-1").
    let mut orch_a = ContingentOrchestrator::with_id_prefix("a").expect("orch a");
    let mut orch_a_rpl = ContingentOrchestrator::with_id_prefix("a-rpl").expect("orch a-rpl");

    // Trigger a ResizeOrder on orch_a (group 1, seq 1).
    let entry = send_and_ack(
        &mut reg,
        &limit_spec("P168-E", Side::Buy, 10, 10_000),
        "VPE",
        1,
        2,
    );
    let g_a = orch_a
        .register_oto(
            entry,
            limit_spec("P168-CH", Side::Sell, 10, 10_500),
            TriggerPolicy::OnFirstFill,
        )
        .expect("oto");
    fill_scaled(&mut reg, entry, "EP1", nz_qty(2, 0), 10_000, 3);
    let trig = orch_a
        .on_order_update(entry, &reg.get_order(entry).expect("vpe"), Timestamp(3))
        .expect("trig");
    if let Some(ContingentAction::SubmitOrder { spec, .. }) = trig.actions.first() {
        let ch = send_and_ack(&mut reg, spec, "VPCH", 4, 5);
        orch_a
            .bind_triggered_leg(g_a, LegRole::Child, ch)
            .expect("bind");
    }
    fill_scaled(&mut reg, entry, "EP2", nz_qty(3, 0), 10_000, 6);
    let rpl_out = orch_a
        .on_order_update(entry, &reg.get_order(entry).expect("vpe"), Timestamp(6))
        .expect("resize");
    let rpl_id = match rpl_out.actions.first() {
        Some(ContingentAction::ResizeOrder { req_cl_ord_id, .. }) => *req_cl_ord_id,
        other => panic!("expected ResizeOrder, got {other:?}"),
    };

    // Trigger a CancelOrder on orch_a_rpl (group 1, seq 1).
    let oco_1 = send_and_ack(
        &mut reg,
        &limit_spec("P168-O1", Side::Sell, 10, 10_500),
        "VPO1",
        10,
        11,
    );
    let oco_2 = send_and_ack(
        &mut reg,
        &stop_spec("P168-O2", Side::Sell, 10, 9_500),
        "VPO2",
        12,
        13,
    );
    let _g_b = orch_a_rpl
        .register_oco(oco_1, oco_2, OcoCancelPolicy::OnFirstFill)
        .expect("oco");
    fill_scaled(&mut reg, oco_1, "EPO1", nz_qty(10, 0), 10_500, 14);
    let cxl_out = orch_a_rpl
        .on_order_update(oco_1, &reg.get_order(oco_1).expect("vpo1"), Timestamp(14))
        .expect("cancel");
    let cxl_id = match cxl_out.actions.first() {
        Some(ContingentAction::CancelOrder { req_cl_ord_id, .. }) => *req_cl_ord_id,
        other => panic!("expected CancelOrder, got {other:?}"),
    };

    assert_ne!(
        rpl_id, cxl_id,
        "different valid prefixes ('a' vs 'a-rpl') must never produce colliding ClOrdIds"
    );

    // Also verify max-length prefix (17 bytes) with u64::MAX counters fits 64-byte ClOrdId
    // for both CancelOrder (-cxl-g{u64}-{u64}) and ResizeOrder (-rpl-g{u64}-{u64}).
    let mut orch_max = ContingentOrchestrator::with_config(OrchestratorConfig {
        id_prefix: "p".repeat(MAX_ORCHESTRATOR_PREFIX_LEN),
        next_group_id: Some(u64::MAX),
        next_cancel_seq: Some(u64::MAX - 1),
        max_cancel_retries: 3,
    })
    .expect("max prefix config");
    let e_max = send_and_ack(
        &mut reg,
        &limit_spec("MAX-E", Side::Buy, 10, 10_000),
        "VME",
        20,
        21,
    );
    let g_max = orch_max
        .register_oto(
            e_max,
            limit_spec("MAX-CH", Side::Sell, 10, 10_500),
            TriggerPolicy::OnFirstFill,
        )
        .expect("oto max");
    fill_scaled(&mut reg, e_max, "EM1", nz_qty(2, 0), 10_000, 22);
    let t_max = orch_max
        .on_order_update(e_max, &reg.get_order(e_max).expect("vme"), Timestamp(22))
        .expect("trig max");
    let ch_max = match t_max.actions.first() {
        Some(ContingentAction::SubmitOrder { spec, .. }) => {
            let k = send_and_ack(&mut reg, spec, "VMCH", 23, 24);
            orch_max
                .bind_triggered_leg(g_max, LegRole::Child, k)
                .expect("bind");
            k
        }
        other => panic!("expected SubmitOrder, got {other:?}"),
    };
    // Resize uses u64::MAX - 1 (20 digits).
    fill_scaled(&mut reg, e_max, "EM2", nz_qty(3, 0), 10_000, 25);
    let r_max = orch_max
        .on_order_update(e_max, &reg.get_order(e_max).expect("vme"), Timestamp(25))
        .expect("resize max");
    assert_eq!(r_max.actions.len(), 1);
    // Cancel uses u64::MAX (20 digits): simulate bust to 0 to trigger child cancel.
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];
    let r_req = match r_max.actions.first() {
        Some(ContingentAction::ResizeOrder { req_cl_ord_id, .. }) => *req_cl_ord_id,
        _ => unreachable!(),
    };
    let _ = reg.apply(
        ClientInput::OnCancelReject {
            target: OrderRef::Key(ch_max),
            cl_ord_id: Some(r_req),
            venue_order_id: None,
            obs_boundary: None,
            req_cl_ord_id: r_req,
            response_to: CxlRejResponseTo::CancelReplace,
            reason: CxlRejReason::Other,
            venue_code: 0,
            reported_status: None,
            ts: Timestamp(26),
        },
        &mut buf,
    );
    bust_fill(&mut reg, e_max, "EM1", 27);
    bust_fill(&mut reg, e_max, "EM2", 28);
    let c_max = orch_max
        .on_order_update(e_max, &reg.get_order(e_max).expect("vme"), Timestamp(28))
        .expect("cancel max fits 64 bytes");
    assert_eq!(c_max.actions.len(), 1);
}

// ---------------------------------------------------------------------------
// PR #171 review regression tests
// ---------------------------------------------------------------------------

#[test]
fn pr171_config_roundtrip_preserves_unused_max_vs_exhausted() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(32, [0x71; 16])).expect("reg");

    // --- MultiLegTracker ---
    let ml_cfg_unused = MultiLegConfig {
        id_prefix: String::from("MLRT"),
        next_id: Some(u64::MAX),
        next_cancel_seq: Some(u64::MAX),
        max_cancel_retries: 2,
    };
    let ml_a = MultiLegTracker::with_config(ml_cfg_unused.clone()).expect("ml unused");
    assert_eq!(ml_a.config(), ml_cfg_unused);
    let mut ml_restored = MultiLegTracker::with_config(ml_a.config()).expect("ml restored");
    let k1 = send_and_ack(
        &mut reg,
        &limit_spec("MLRT-1", Side::Buy, 10, 10_000),
        "VMR1",
        1,
        2,
    );
    let k2 = send_and_ack(
        &mut reg,
        &limit_spec("MLRT-2", Side::Sell, 10, 10_000),
        "VMR2",
        3,
        4,
    );
    let ml_specs = [
        MultiLegLegSpec {
            order_key: k1,
            instrument_id: inst("A"),
            side: Side::Buy,
            ratio: 1,
            target_qty: nz_qty(10, 0),
        },
        MultiLegLegSpec {
            order_key: k2,
            instrument_id: inst("B"),
            side: Side::Sell,
            ratio: 1,
            target_qty: nz_qty(10, 0),
        },
    ];
    // Unused u64::MAX still allocates MultiLegId(u64::MAX).
    let ml_id = ml_restored.register_multileg(&ml_specs).expect("alloc max");
    assert_eq!(ml_id, ordstate_contingent::MultiLegId(u64::MAX));
    assert_eq!(ml_restored.config().next_id, None);
    // Round-trip exhausted next_id -> still exhausted after restore.
    let mut ml_exhausted =
        MultiLegTracker::with_config(ml_restored.config()).expect("ml exhausted");
    assert_eq!(
        ml_exhausted.register_multileg(&ml_specs),
        Err(MultiLegError::CounterExhausted {
            counter: "multi_leg_id"
        })
    );
    // Consume the last cancel_seq (fill k1 so only k2 is open -> 1 cancel).
    fill_scaled(&mut reg, k1, "EMR1", nz_qty(10, 0), 10_000, 5);
    ml_restored
        .on_order_update(k1, &reg.get_order(k1).expect("vmr1"))
        .expect("fill k1");
    let cxls = ml_restored
        .cancel_remaining_legs(ml_id, Timestamp(6))
        .expect("alloc cancel max");
    assert_eq!(cxls.len(), 1);
    assert_eq!(ml_restored.config().next_cancel_seq, None);
    let mut ml_cxl_exhausted = MultiLegTracker::with_config(MultiLegConfig {
        next_id: Some(1),
        ..ml_restored.config()
    })
    .expect("ml cxl exhausted");
    let ml_id2 = ml_cxl_exhausted.register_multileg(&ml_specs).expect("reg2");
    assert_eq!(
        ml_cxl_exhausted.cancel_remaining_legs(ml_id2, Timestamp(7)),
        Err(MultiLegError::CounterExhausted {
            counter: "cancel_seq"
        })
    );

    // --- ContingentOrchestrator ---
    let orch_cfg_unused = OrchestratorConfig {
        id_prefix: String::from("ort"),
        next_group_id: Some(u64::MAX),
        next_cancel_seq: Some(u64::MAX),
        max_cancel_retries: 2,
    };
    let orch_a = ContingentOrchestrator::with_config(orch_cfg_unused.clone()).expect("orch unused");
    assert_eq!(orch_a.config(), orch_cfg_unused);
    let mut orch_restored =
        ContingentOrchestrator::with_config(orch_a.config()).expect("orch restored");
    let oa = send_and_ack(
        &mut reg,
        &limit_spec("ORT-A", Side::Sell, 10, 10_500),
        "VOA",
        10,
        11,
    );
    let ob = send_and_ack(
        &mut reg,
        &stop_spec("ORT-B", Side::Sell, 10, 9_500),
        "VOB",
        12,
        13,
    );
    // Unused u64::MAX still allocates GroupId(u64::MAX).
    let gid = orch_restored
        .register_oco(oa, ob, OcoCancelPolicy::OnFirstFill)
        .expect("alloc group max");
    assert_eq!(gid, GroupId(u64::MAX));
    assert_eq!(orch_restored.config().next_group_id, None);
    // Round-trip exhausted next_group_id -> still exhausted after restore.
    let mut orch_exhausted =
        ContingentOrchestrator::with_config(orch_restored.config()).expect("orch exhausted");
    assert_eq!(
        orch_exhausted.register_oco(oa, ob, OcoCancelPolicy::OnFirstFill),
        Err(ContingentError::CounterExhausted {
            counter: "group_id"
        })
    );
    // Consume the last cancel_seq (fill oa -> cancels ob).
    fill_scaled(&mut reg, oa, "EOA1", nz_qty(10, 0), 10_500, 14);
    let cxl_out = orch_restored
        .on_order_update(oa, &reg.get_order(oa).expect("voa"), Timestamp(14))
        .expect("alloc cancel max");
    assert_eq!(cxl_out.actions.len(), 1);
    assert_eq!(orch_restored.config().next_cancel_seq, None);
    let mut orch_cxl_exhausted = ContingentOrchestrator::with_config(OrchestratorConfig {
        next_group_id: Some(1),
        ..orch_restored.config()
    })
    .expect("orch cxl exhausted");
    let gid2 = orch_cxl_exhausted
        .register_oco(oa, ob, OcoCancelPolicy::OnFirstFill)
        .expect("reg2");
    assert_eq!(
        orch_cxl_exhausted.cancel_group(gid2, Timestamp(15)),
        Err(ContingentError::CounterExhausted {
            counter: "cancel_seq"
        })
    );
}

#[test]
fn pr171_unquantizable_resize_cancels_child_and_reports_unprotected_oto_and_bracket() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(32, [0x72; 16])).expect("reg");
    let mut orch = ContingentOrchestrator::new();

    // Case 1: OTO entry fills 2.0 (scale 1), scale-0 child submitted at 2@0; entry corrected to 0.5 -> None.
    let e1 = send_and_ack(
        &mut reg,
        &limit_spec("UQ-OTO1-E", Side::Buy, 10, 10_000),
        "VUQ1E",
        1,
        2,
    );
    let g1 = orch
        .register_oto(
            e1,
            limit_spec("UQ-OTO1-CH", Side::Sell, 10, 10_500),
            TriggerPolicy::OnFirstFill,
        )
        .expect("oto1");
    fill_scaled(&mut reg, e1, "UQ1-1", nz_qty(20, 1), 10_000, 3);
    let t1 = orch
        .on_order_update(e1, &reg.get_order(e1).expect("ve1"), Timestamp(3))
        .expect("trig1");
    let ch1 = match t1.actions.first() {
        Some(ContingentAction::SubmitOrder { spec, .. }) => {
            assert_eq!(spec.qty, nz_qty(2, 0));
            let k = send_and_ack(&mut reg, spec, "VUQ1C", 4, 5);
            orch.bind_triggered_leg(g1, LegRole::Child, k)
                .expect("bind");
            k
        }
        other => panic!("expected SubmitOrder, got {other:?}"),
    };
    // Correct entry from 2.0 to 0.5 (scale 1): quantize_resize_qty(0.5, 0) == None.
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];
    let _ = reg
        .apply(
            ClientInput::OnTradeCorrect {
                target: OrderRef::Key(e1),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                exec_id: exec_id("UQ1-1-CORR"),
                exec_ref_id: exec_id("UQ1-1"),
                rev_num: Some(1),
                new_qty: nz_qty(5, 1),
                new_px: px(10_000),
                reported_cum: Some(qty(5, 1)),
                reported_leaves: Some(qty(95, 1)),
                reported_status: None,
                predecessor_proven: false,
                freshness_proven: false,
                ts: Timestamp(6),
            },
            &mut buf,
        )
        .expect("trade correct");
    let out1 = orch
        .on_order_update(e1, &reg.get_order(e1).expect("ve1"), Timestamp(6))
        .expect("unquantizable oto");
    assert!(
        matches!(
            out1.actions.as_slice(),
            [ContingentAction::CancelOrder { order_key, .. }] if *order_key == ch1
        ),
        "expected CancelOrder for oversized child, got {:?}",
        out1.actions
    );
    assert_eq!(
        out1.events,
        vec![ContingentEvent::UnprotectedPosition {
            group_id: g1,
            entry_key: e1,
            executed_qty: qty(5, 1),
        }]
    );

    // Case 2: OTO quantized target <= child.cum_executed (entry corrected 3.0 -> 1.5 while child filled 1).
    let e2 = send_and_ack(
        &mut reg,
        &limit_spec("UQ-OTO2-E", Side::Buy, 10, 10_000),
        "VUQ2E",
        10,
        11,
    );
    let g2 = orch
        .register_oto(
            e2,
            limit_spec("UQ-OTO2-CH", Side::Sell, 10, 10_500),
            TriggerPolicy::OnFirstFill,
        )
        .expect("oto2");
    fill_scaled(&mut reg, e2, "UQ2-1", nz_qty(30, 1), 10_000, 12);
    let t2 = orch
        .on_order_update(e2, &reg.get_order(e2).expect("ve2"), Timestamp(12))
        .expect("trig2");
    let ch2 = match t2.actions.first() {
        Some(ContingentAction::SubmitOrder { spec, .. }) => {
            let k = send_and_ack(&mut reg, spec, "VUQ2C", 13, 14);
            orch.bind_triggered_leg(g2, LegRole::Child, k)
                .expect("bind");
            k
        }
        other => panic!("expected SubmitOrder, got {other:?}"),
    };
    fill_scaled(&mut reg, ch2, "UQ2-C1", nz_qty(1, 0), 10_500, 15);
    orch.on_order_update(ch2, &reg.get_order(ch2).expect("vc2"), Timestamp(15))
        .expect("child partial");
    let _ = reg
        .apply(
            ClientInput::OnTradeCorrect {
                target: OrderRef::Key(e2),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                exec_id: exec_id("UQ2-1-CORR"),
                exec_ref_id: exec_id("UQ2-1"),
                rev_num: Some(1),
                new_qty: nz_qty(15, 1),
                new_px: px(10_000),
                reported_cum: Some(qty(15, 1)),
                reported_leaves: Some(qty(85, 1)),
                reported_status: None,
                predecessor_proven: false,
                freshness_proven: false,
                ts: Timestamp(16),
            },
            &mut buf,
        )
        .expect("trade correct 2");
    let out2 = orch
        .on_order_update(e2, &reg.get_order(e2).expect("ve2"), Timestamp(16))
        .expect("quantized <= cum");
    assert!(
        matches!(
            out2.actions.as_slice(),
            [ContingentAction::CancelOrder { order_key, .. }] if *order_key == ch2
        ),
        "expected CancelOrder when quantized target <= child cum, got {:?}",
        out2.actions
    );
    assert_eq!(
        out2.events,
        vec![ContingentEvent::UnprotectedPosition {
            group_id: g2,
            entry_key: e2,
            executed_qty: qty(15, 1),
        }]
    );

    // Case 3: Bracket entry corrected from 2.0 to 0.5 on scale-0 TP and SL.
    let e3 = send_and_ack(
        &mut reg,
        &limit_spec("UQ-BR-E", Side::Buy, 10, 10_000),
        "VUQ3E",
        20,
        21,
    );
    let g3 = orch
        .register_bracket(
            e3,
            limit_spec("UQ-BR-TP", Side::Sell, 10, 10_500),
            stop_spec("UQ-BR-SL", Side::Sell, 10, 9_500),
            TriggerPolicy::OnFirstFill,
            OcoCancelPolicy::OnFirstFill,
        )
        .expect("br");
    fill_scaled(&mut reg, e3, "UQ3-1", nz_qty(20, 1), 10_000, 22);
    let t3 = orch
        .on_order_update(e3, &reg.get_order(e3).expect("ve3"), Timestamp(22))
        .expect("trig3");
    let (mut tp3, mut sl3) = (None, None);
    for act in t3.actions {
        if let ContingentAction::SubmitOrder { role, spec, .. } = act {
            let k = send_and_ack(
                &mut reg,
                &spec,
                if role == LegRole::TakeProfit {
                    "VUQ3TP"
                } else {
                    "VUQ3SL"
                },
                23,
                24,
            );
            orch.bind_triggered_leg(g3, role, k).expect("bind");
            if role == LegRole::TakeProfit {
                tp3 = Some(k);
            } else {
                sl3 = Some(k);
            }
        }
    }
    let tp3 = tp3.expect("tp3");
    let sl3 = sl3.expect("sl3");
    let _ = reg
        .apply(
            ClientInput::OnTradeCorrect {
                target: OrderRef::Key(e3),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: None,
                exec_id: exec_id("UQ3-1-CORR"),
                exec_ref_id: exec_id("UQ3-1"),
                rev_num: Some(1),
                new_qty: nz_qty(5, 1),
                new_px: px(10_000),
                reported_cum: Some(qty(5, 1)),
                reported_leaves: Some(qty(95, 1)),
                reported_status: None,
                predecessor_proven: false,
                freshness_proven: false,
                ts: Timestamp(25),
            },
            &mut buf,
        )
        .expect("trade correct 3");
    let out3 = orch
        .on_order_update(e3, &reg.get_order(e3).expect("ve3"), Timestamp(25))
        .expect("unquantizable bracket");
    assert_eq!(out3.actions.len(), 2, "both TP and SL must be canceled");
    assert!(out3.actions.iter().any(|a| matches!(
        a,
        ContingentAction::CancelOrder { order_key, .. } if *order_key == tp3
    )));
    assert!(out3.actions.iter().any(|a| matches!(
        a,
        ContingentAction::CancelOrder { order_key, .. } if *order_key == sl3
    )));
    assert_eq!(
        out3.events,
        vec![ContingentEvent::UnprotectedPosition {
            group_id: g3,
            entry_key: e3,
            executed_qty: qty(5, 1),
        }]
    );
}

#[test]
fn pr171_advance_bracket_atomic_rollback_on_counter_exhausted() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(16, [0x73; 16])).expect("reg");
    let mut orch = ContingentOrchestrator::with_config(OrchestratorConfig {
        id_prefix: String::from("atom"),
        next_group_id: Some(1),
        next_cancel_seq: Some(u64::MAX),
        max_cancel_retries: 3,
    })
    .expect("orch");

    let entry = send_and_ack(
        &mut reg,
        &limit_spec("AT-E", Side::Buy, 10, 10_000),
        "VATE",
        1,
        2,
    );
    let g = orch
        .register_bracket(
            entry,
            limit_spec("AT-TP", Side::Sell, 10, 10_500),
            stop_spec("AT-SL", Side::Sell, 10, 9_500),
            TriggerPolicy::OnFirstFill,
            OcoCancelPolicy::OnFirstFill,
        )
        .expect("bracket");

    // Entry fills 5 -> TP and SL submitted at 5 (consumes 0 cancel_seq).
    fill_scaled(&mut reg, entry, "ATE-1", nz_qty(5, 0), 10_000, 3);
    let trig = orch
        .on_order_update(entry, &reg.get_order(entry).expect("ve"), Timestamp(3))
        .expect("trig");
    let (mut tp, mut sl) = (None, None);
    for act in trig.actions {
        if let ContingentAction::SubmitOrder { role, spec, .. } = act {
            let k = send_and_ack(
                &mut reg,
                &spec,
                if role == LegRole::TakeProfit {
                    "VATTP"
                } else {
                    "VATSL"
                },
                4,
                5,
            );
            orch.bind_triggered_leg(g, role, k).expect("bind");
            if role == LegRole::TakeProfit {
                tp = Some(k);
            } else {
                sl = Some(k);
            }
        }
    }
    let tp = tp.expect("tp");
    let _sl = sl.expect("sl");

    // Entry fills 3 more (total 8): resizing both TP and SL needs 2 sequences, only 1 left -> Err.
    // Entry's cum_executed is now 8 while TP & SL remain synced at 5 and next_cancel_seq == Some(u64::MAX).
    fill_scaled(&mut reg, entry, "ATE-2", nz_qty(3, 0), 10_000, 6);
    assert_eq!(
        orch.on_order_update(entry, &reg.get_order(entry).expect("ve"), Timestamp(6)),
        Err(ContingentError::CounterExhausted {
            counter: "cancel_seq"
        })
    );
    assert_eq!(orch.config().next_cancel_seq, Some(u64::MAX));

    // Now TP partially fills 2: advance_oco() wants to cancel SL (consuming u64::MAX) AND
    // the resize block wants to resize TP from 5 -> 8 (failing with CounterExhausted).
    // The entire advance_bracket step must roll back atomically!
    fill_scaled(&mut reg, tp, "ATTP-1", nz_qty(2, 0), 10_500, 7);
    assert_eq!(
        orch.on_order_update(tp, &reg.get_order(tp).expect("vtp"), Timestamp(7)),
        Err(ContingentError::CounterExhausted {
            counter: "cancel_seq"
        })
    );
    assert_eq!(orch.config().next_cancel_seq, Some(u64::MAX));
    let grp = orch.get_group(g).expect("grp");
    assert_eq!(grp.status, GroupStatus::Active);
    assert!(
        !grp.legs[2].cancel_requested,
        "SL cancel latch must be rolled back on CounterExhausted"
    );
}

#[test]
fn pr171_post_terminal_on_full_fill_bust_not_dual_fill_anomaly() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(32, [0x74; 16])).expect("reg");
    let mut orch = ContingentOrchestrator::new();

    // Case 1: OCO OnFullFill — Leg A partial fill 5, Leg B full fill 10 -> Leg A canceled -> Completed.
    // Post-terminal bust on Leg B (10 -> 6): both legs still have has_fill == true, but neither is
    // Filled and neither executed after cancel -> must be UnprotectedPosition, NOT DualFillAnomaly.
    let oa = send_and_ack(
        &mut reg,
        &limit_spec("P8-OA", Side::Sell, 10, 10_500),
        "VP8A",
        1,
        2,
    );
    let ob = send_and_ack(
        &mut reg,
        &stop_spec("P8-OB", Side::Sell, 10, 9_500),
        "VP8B",
        3,
        4,
    );
    let g_oco = orch
        .register_oco(oa, ob, OcoCancelPolicy::OnFullFill)
        .expect("oco");
    fill_scaled(&mut reg, oa, "EP8A-1", nz_qty(5, 0), 10_500, 5);
    let _ = orch
        .on_order_update(oa, &reg.get_order(oa).expect("va"), Timestamp(5))
        .expect("partial a");
    fill_scaled(&mut reg, ob, "EP8B-1", nz_qty(6, 0), 9_500, 6);
    fill_scaled(&mut reg, ob, "EP8B-2", nz_qty(4, 0), 9_500, 7);
    let cxl_a = orch
        .on_order_update(ob, &reg.get_order(ob).expect("vb"), Timestamp(7))
        .expect("full b");
    let a_cxl_id = match cxl_a.actions.first() {
        Some(ContingentAction::CancelOrder { req_cl_ord_id, .. }) => *req_cl_ord_id,
        other => panic!("expected CancelOrder for A, got {other:?}"),
    };
    send_and_ack_cancel(&mut reg, oa, a_cxl_id, 8, 9);
    let done = orch
        .on_order_update(oa, &reg.get_order(oa).expect("va"), Timestamp(9))
        .expect("completed");
    assert_eq!(
        done.events,
        vec![ContingentEvent::GroupCompleted { group_id: g_oco }]
    );

    // Bust Leg B's 4-lot fill (cum 10 -> 6, reopened PartiallyFilled).
    bust_fill(&mut reg, ob, "EP8B-2", 10);
    let bust_out = orch
        .on_order_update(ob, &reg.get_order(ob).expect("vb"), Timestamp(10))
        .expect("bust b");
    assert_eq!(
        orch.get_group(g_oco).expect("g_oco").status,
        GroupStatus::UnprotectedPosition
    );
    assert_eq!(
        bust_out.events,
        vec![ContingentEvent::UnprotectedPosition {
            group_id: g_oco,
            entry_key: ob,
            executed_qty: qty(6, 0),
        }]
    );

    // Case 2: Bracket OnFullFill — Entry 10, TP partial 4 (canceled), SL partial 6 (canceled) -> Completed.
    // Post-terminal bust on SL (6 -> 3) -> UnprotectedPosition, NOT DualFillAnomaly.
    let be = send_and_ack(
        &mut reg,
        &limit_spec("P8-BE", Side::Buy, 10, 10_000),
        "VP8BE",
        20,
        21,
    );
    let g_br = orch
        .register_bracket(
            be,
            limit_spec("P8-BTP", Side::Sell, 10, 10_500),
            stop_spec("P8-BSL", Side::Sell, 10, 9_500),
            TriggerPolicy::OnFullFill,
            OcoCancelPolicy::OnFullFill,
        )
        .expect("bracket");
    fill_scaled(&mut reg, be, "EP8BE-1", nz_qty(10, 0), 10_000, 22);
    let trig = orch
        .on_order_update(be, &reg.get_order(be).expect("vbe"), Timestamp(22))
        .expect("trig");
    let (mut btp, mut bsl) = (None, None);
    for act in trig.actions {
        if let ContingentAction::SubmitOrder { role, spec, .. } = act {
            let k = send_and_ack(
                &mut reg,
                &spec,
                if role == LegRole::TakeProfit {
                    "VP8BTP"
                } else {
                    "VP8BSL"
                },
                23,
                24,
            );
            orch.bind_triggered_leg(g_br, role, k).expect("bind");
            if role == LegRole::TakeProfit {
                btp = Some(k);
            } else {
                bsl = Some(k);
            }
        }
    }
    let btp = btp.expect("btp");
    let bsl = bsl.expect("bsl");
    fill_scaled(&mut reg, btp, "EP8TP-1", nz_qty(4, 0), 10_500, 25);
    orch.on_order_update(btp, &reg.get_order(btp).expect("vtp"), Timestamp(25))
        .expect("tp 4");
    send_and_ack_cancel(&mut reg, btp, cl("CXL-P8TP"), 26, 27);
    orch.on_order_update(btp, &reg.get_order(btp).expect("vtp"), Timestamp(27))
        .expect("tp cxl");
    fill_scaled(&mut reg, bsl, "EP8SL-1", nz_qty(3, 0), 9_500, 28);
    fill_scaled(&mut reg, bsl, "EP8SL-2", nz_qty(3, 0), 9_500, 29);
    orch.on_order_update(bsl, &reg.get_order(bsl).expect("vsl"), Timestamp(29))
        .expect("sl 6");
    send_and_ack_cancel(&mut reg, bsl, cl("CXL-P8SL"), 30, 31);
    let br_done = orch
        .on_order_update(bsl, &reg.get_order(bsl).expect("vsl"), Timestamp(31))
        .expect("br completed");
    assert_eq!(
        br_done.events,
        vec![ContingentEvent::GroupCompleted { group_id: g_br }]
    );

    // Bust SL's second 3-lot fill (cum 6 -> 3): total exits 7 <= 10 -> UnprotectedPosition, not DualFillAnomaly.
    bust_fill(&mut reg, bsl, "EP8SL-2", 32);
    let br_bust = orch
        .on_order_update(bsl, &reg.get_order(bsl).expect("vsl"), Timestamp(32))
        .expect("br bust");
    assert_eq!(
        orch.get_group(g_br).expect("g_br").status,
        GroupStatus::UnprotectedPosition
    );
    assert_eq!(
        br_bust.events,
        vec![ContingentEvent::UnprotectedPosition {
            group_id: g_br,
            entry_key: be,
            executed_qty: qty(10, 0),
        }]
    );
}

#[test]
fn pr171_post_terminal_coverage_restoration_transitions_to_completed() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(32, [0x75; 16])).expect("reg");
    let mut orch = ContingentOrchestrator::new();

    // OTO Completed -> child busted -> UnprotectedPosition -> child refilled -> Completed (no duplicate alert).
    let entry = send_and_ack(
        &mut reg,
        &limit_spec("P17-E", Side::Buy, 10, 10_000),
        "VP17E",
        1,
        2,
    );
    let g = orch
        .register_oto(
            entry,
            limit_spec("P17-CH", Side::Sell, 10, 10_500),
            TriggerPolicy::OnFullFill,
        )
        .expect("oto");
    fill_scaled(&mut reg, entry, "EP17-E1", nz_qty(10, 0), 10_000, 3);
    let trig = orch
        .on_order_update(entry, &reg.get_order(entry).expect("ve"), Timestamp(3))
        .expect("trig");
    let child = match trig.actions.first() {
        Some(ContingentAction::SubmitOrder { spec, .. }) => {
            let k = send_and_ack(&mut reg, spec, "VP17C", 4, 5);
            orch.bind_triggered_leg(g, LegRole::Child, k).expect("bind");
            k
        }
        other => panic!("expected SubmitOrder, got {other:?}"),
    };
    fill_scaled(&mut reg, child, "EP17-C1", nz_qty(10, 0), 10_500, 6);
    let comp = orch
        .on_order_update(child, &reg.get_order(child).expect("vc"), Timestamp(6))
        .expect("completed");
    assert_eq!(
        comp.events,
        vec![ContingentEvent::GroupCompleted { group_id: g }]
    );

    // Bust child fill -> UnprotectedPosition.
    bust_fill(&mut reg, child, "EP17-C1", 7);
    let bust = orch
        .on_order_update(child, &reg.get_order(child).expect("vc"), Timestamp(7))
        .expect("bust");
    assert_eq!(
        orch.get_group(g).expect("g").status,
        GroupStatus::UnprotectedPosition
    );
    assert_eq!(
        bust.events,
        vec![ContingentEvent::UnprotectedPosition {
            group_id: g,
            entry_key: entry,
            executed_qty: qty(10, 0),
        }]
    );

    // Child refills back to 10 (Filled) -> coverage restored -> Completed, no UnprotectedPosition!
    fill_scaled(&mut reg, child, "EP17-C2", nz_qty(10, 0), 10_500, 8);
    let restored = orch
        .on_order_update(child, &reg.get_order(child).expect("vc"), Timestamp(8))
        .expect("restored");
    assert_eq!(orch.get_group(g).expect("g").status, GroupStatus::Completed);
    assert_eq!(
        restored.events,
        vec![ContingentEvent::GroupCompleted { group_id: g }]
    );
    assert_eq!(orch.purge_terminal_group(g), Ok(()));
}
