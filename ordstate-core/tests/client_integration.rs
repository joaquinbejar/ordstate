//! Integration tests for `ClientRegistry`: FIX 4.4 Appendix D fixtures, watermarks,
//! pre-anchor untrusted bases, cutover backfill, alias collisions, export/adopt, and bounds.

#![cfg(feature = "client")]

#[path = "fixtures/fix44_appendix_d.rs"]
mod fix44_appendix_d;

use fix44_appendix_d::{FIX44_APPENDIX_D_SCENARIOS, FixMsgKind};
use ordstate_core::prelude::*;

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
fn ob(epoch: u64, seq: u64) -> Option<ObsBoundary> {
    Some(ObsBoundary::try_new(epoch, seq).expect("ob"))
}

fn assert_bounds(buf: &[Option<ClientOutput>], written: usize) {
    assert!(written <= MAX_OUTPUTS_PER_CALL);
    let arena_total: usize = buf[..written]
        .iter()
        .flatten()
        .map(ClientOutput::arena_bytes)
        .sum();
    assert!(arena_total <= MAX_ARENA_BYTES_PER_CALL);
}

#[test]
fn test_client_executes_fix44_appendix_d_fixtures() {
    for scenario in FIX44_APPENDIX_D_SCENARIOS {
        let mut reg =
            ClientRegistry::try_new(RegistryConfig::for_orders(8, [0x33; 16])).expect("reg");
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let mut key: Option<OrderKey> = None;
        let mut req_counter = 1u32;
        let mut exec_counter = 1u32;
        let mut pending_cancel_id: Option<ClOrdId> = None;
        let mut pending_replace_id: Option<ClOrdId> = None;
        let is_stop = scenario.name.contains("stop");

        for (step_idx, step) in scenario.steps.iter().enumerate() {
            let ts = Timestamp((step_idx as u64 + 1) * 1000);
            let obs = ob(1, step_idx as u64 + 1);
            let res = match step.msg {
                FixMsgKind::NewOrderSingle => {
                    let r = reg
                        .apply(
                            ClientInput::SendNew {
                                cl_ord_id: id_cl("CL-0"),
                                instrument_id: id_inst("AAPL"),
                                side: Side::Buy,
                                ord_type: if is_stop {
                                    OrdType::Stop
                                } else {
                                    OrdType::Limit
                                },
                                tif: TimeInForce::Gtc,
                                term_price_scale: 2,
                                term_qty_scale: 0,
                                qty: NonZeroQty::try_new(step.order_qty as i64, 0).expect("qty"),
                                limit_px: if is_stop {
                                    None
                                } else {
                                    Some(Price::try_new(10_000, 2).expect("px"))
                                },
                                stop_px: if is_stop {
                                    Some(Price::try_new(9_900, 2).expect("spx"))
                                } else {
                                    None
                                },
                                expire_at: None,
                                exec_inst: ExecInstFlags::NONE,
                                display_qty: None,
                                min_qty: None,
                                price_spec: PriceSpec::None,
                                user_data: UserData(0),
                                ts,
                            },
                            &mut buf,
                        )
                        .expect("send new");
                    key = r.key;
                    r
                }
                FixMsgKind::OrderCancelRequest => {
                    let req = id_cl(&format!("CXL-{req_counter}"));
                    req_counter += 1;
                    pending_cancel_id = Some(req);
                    reg.apply(
                        ClientInput::SendCancel {
                            req_cl_ord_id: req,
                            target: OrderRef::Key(key.expect("k")),
                            ts,
                        },
                        &mut buf,
                    )
                    .expect("send cancel")
                }
                FixMsgKind::OrderCancelReplaceRequest => {
                    let req = id_cl(&format!("RPL-{req_counter}"));
                    req_counter += 1;
                    pending_replace_id = Some(req);
                    reg.apply(
                        ClientInput::SendReplace {
                            req_cl_ord_id: req,
                            target: OrderRef::Key(key.expect("k")),
                            new_qty: NonZeroQty::try_new(120, 0).expect("120"),
                            new_limit_px: FieldUpdate::Set(Price::try_new(10_100, 2).expect("px")),
                            new_stop_px: FieldUpdate::Keep,
                            new_expire_at: FieldUpdate::Keep,
                            new_display_qty: FieldUpdate::Keep,
                            new_min_qty: FieldUpdate::Keep,
                            new_price_spec: FieldUpdate::Keep,
                            ts,
                        },
                        &mut buf,
                    )
                    .expect("send replace")
                }
                FixMsgKind::OrderCancelReject => {
                    let req = pending_cancel_id.take().expect("pc");
                    reg.apply(
                        ClientInput::OnCancelReject {
                            target: OrderRef::Key(key.expect("k")),
                            cl_ord_id: None,
                            venue_order_id: None,
                            obs_boundary: obs,
                            req_cl_ord_id: req,
                            response_to: CxlRejResponseTo::Cancel,
                            reason: CxlRejReason::TooLateToCancel,
                            reported_status: None,
                            venue_code: 0,
                            ts,
                        },
                        &mut buf,
                    )
                    .expect("cxl rej")
                }
                FixMsgKind::ExecutionReport => {
                    let k = key.expect("k");
                    let eid = id_exec(&format!("E-{exec_counter}"));
                    exec_counter += 1;
                    match step.exec_type {
                        b'0' => reg
                            .apply(
                                ClientInput::OnAckNew {
                                    target: OrderRef::Key(k),
                                    cl_ord_id: None,
                                    venue_order_id: Some(id_ven("V-1")),
                                    obs_boundary: obs,
                                    ts,
                                },
                                &mut buf,
                            )
                            .expect("ack"),
                        b'F' => reg
                            .apply(
                                ClientInput::OnExecution {
                                    target: OrderRef::Key(k),
                                    cl_ord_id: None,
                                    venue_order_id: Some(id_ven("V-1")),
                                    obs_boundary: obs,
                                    exec_id: eid,
                                    last_qty: NonZeroQty::try_new(step.last_qty as i64, 0)
                                        .expect("qty"),
                                    last_px: Price::try_new(10_000, 2).expect("px"),
                                    reported_cum: Some(
                                        Qty::try_new(step.expected_cum_qty as i64, 0).expect("cum"),
                                    ),
                                    reported_leaves: Some(
                                        Qty::try_new(step.expected_leaves_qty as i64, 0)
                                            .expect("lvs"),
                                    ),
                                    reported_avg_px: None,
                                    reported_status: None,
                                    alias_segment: None,
                                    freshness_proven: false,
                                    ts,
                                },
                                &mut buf,
                            )
                            .expect("exec"),
                        b'4' => {
                            pending_cancel_id = None;
                            reg.apply(
                                ClientInput::OnCanceled {
                                    target: OrderRef::Key(k),
                                    cl_ord_id: None,
                                    venue_order_id: Some(id_ven("V-1")),
                                    obs_boundary: obs,
                                    reported_cum: Some(
                                        Qty::try_new(step.expected_cum_qty as i64, 0).expect("cum"),
                                    ),
                                    reported_leaves: Some(Qty::ZERO),
                                    reported_avg_px: None,
                                    ts,
                                },
                                &mut buf,
                            )
                            .expect("canceled")
                        }
                        b'5' => {
                            let req = pending_replace_id.take();
                            reg.apply(
                                ClientInput::OnReplaced {
                                    target: OrderRef::Key(k),
                                    cl_ord_id: None,
                                    venue_order_id: Some(id_ven("V-1")),
                                    obs_boundary: obs,
                                    req_cl_ord_id: req,
                                    unsolicited: false,
                                    new_venue_order_id: None,
                                    new_qty: NonZeroQty::try_new(step.order_qty as i64, 0)
                                        .expect("qty"),
                                    new_limit_px: FieldUpdate::Set(
                                        Price::try_new(10_100, 2).expect("px"),
                                    ),
                                    new_stop_px: FieldUpdate::Keep,
                                    new_expire_at: FieldUpdate::Keep,
                                    new_display_qty: FieldUpdate::Keep,
                                    new_min_qty: FieldUpdate::Keep,
                                    new_price_spec: FieldUpdate::Keep,
                                    resets_cum_baseline: false,
                                    ts,
                                },
                                &mut buf,
                            )
                            .expect("replaced")
                        }
                        b'8' => reg
                            .apply(
                                ClientInput::OnRejectNew {
                                    target: OrderRef::Key(k),
                                    cl_ord_id: None,
                                    venue_order_id: None,
                                    obs_boundary: obs,
                                    reason: OrdRejReason::Other,
                                    venue_code: 0,
                                    ts,
                                },
                                &mut buf,
                            )
                            .expect("reject"),
                        b'D' => reg
                            .apply(
                                ClientInput::OnRestated {
                                    target: OrderRef::Key(k),
                                    cl_ord_id: None,
                                    venue_order_id: Some(id_ven("V-1")),
                                    obs_boundary: obs,
                                    restatement_reason: ExecRestatementReason::Other,
                                    triggered: false,
                                    new_qty: None,
                                    new_limit_px: None,
                                    new_stop_px: None,
                                    new_display_qty: FieldUpdate::Keep,
                                    new_min_qty: FieldUpdate::Keep,
                                    new_price_spec: FieldUpdate::Keep,
                                    reported_status: None,
                                    ts,
                                },
                                &mut buf,
                            )
                            .expect("restated"),
                        b'C' => reg
                            .apply(
                                ClientInput::OnExpired {
                                    target: OrderRef::Key(k),
                                    cl_ord_id: None,
                                    venue_order_id: Some(id_ven("V-1")),
                                    obs_boundary: obs,
                                    reported_cum: Some(
                                        Qty::try_new(step.expected_cum_qty as i64, 0).expect("cum"),
                                    ),
                                    ts,
                                },
                                &mut buf,
                            )
                            .expect("expired"),
                        other => panic!("unexpected exec_type {other}"),
                    }
                }
            };

            assert_bounds(&buf, res.outputs_written);
            reg.check_invariants().expect("invariants");
            let v = reg.get_order(key.expect("k")).expect("view");
            assert_eq!(
                v.ord_status.to_fix_byte(),
                step.expected_ord_status,
                "scenario {} step {}",
                scenario.name,
                step_idx
            );
            assert_eq!(v.cum_accounted.mantissa() as u64, step.expected_cum_qty);
            assert_eq!(v.leaves_qty.mantissa() as u64, step.expected_leaves_qty);
        }
    }
}

#[test]
fn test_client_bust_after_snapshot_untrusted_base_and_pre_cutover_backfill() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(4, [0x44; 16])).expect("reg");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];

    let k = reg
        .apply(
            ClientInput::SendNew {
                cl_ord_id: id_cl("O1"),
                instrument_id: id_inst("AAPL"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: NonZeroQty::try_new(10, 0).expect("10"),
                limit_px: Some(Price::try_new(10_000, 2).expect("px")),
                stop_px: None,
                expire_at: None,
                exec_inst: ExecInstFlags::NONE,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                user_data: UserData(0),
                ts: Timestamp(1),
            },
            &mut buf,
        )
        .expect("new")
        .key
        .expect("k");

    // Fill E1 (qty 4) at seq 10.
    let _ = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(k),
                cl_ord_id: None,
                venue_order_id: Some(id_ven("V1")),
                obs_boundary: ob(1, 10),
                exec_id: id_exec("E1"),
                last_qty: NonZeroQty::try_new(4, 0).expect("4"),
                last_px: Price::try_new(10_000, 2).expect("px"),
                reported_cum: Some(Qty::try_new(4, 0).expect("4")),
                reported_leaves: Some(Qty::try_new(6, 0).expect("6")),
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(10),
            },
            &mut buf,
        )
        .expect("exec");

    // Zero-net authoritative snapshot at seq 20 (cum_qty == 4 -> delta == 0, still marks E1 untrusted!).
    let snap = OrderSnapshot {
        side: Side::Buy,
        ord_type: OrdType::Limit,
        tif: TimeInForce::Gtc,
        ack: AckState::Acknowledged,
        closure: ClosureState::Open,
        reported_status: Some(ReportedStatus::new(b'1')),
        order_qty: NonZeroQty::try_new(10, 0).expect("10"),
        limit_px: Some(Price::try_new(10_000, 2).expect("px")),
        stop_px: None,
        expire_at: None,
        is_triggered: false,
        exec_inst: ExecInstFlags::NONE,
        display_qty: None,
        min_qty: None,
        price_spec: PriceSpec::None,
        cum_qty: Qty::try_new(4, 0).expect("4"),
        leaves_qty: Some(Qty::try_new(6, 0).expect("6")),
        avg_px: Some(Price::try_new(10_000, 2).expect("px")),
        obs_boundary: ob(1, 20),
    };
    let r = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(k),
                cl_ord_id: None,
                venue_order_id: Some(id_ven("V1")),
                snapshot: snap,
                authoritative: true,
                cutover_proven: false,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(20),
            },
            &mut buf,
        )
        .expect("snap");
    assert_eq!(r.outcome, Outcome::Applied);
    assert!(reg.get_order(k).expect("v").history_incomplete);

    // Trace 1: Late correction already included in snapshot (seq 15 <= cutover 20) -> PreCutoverBackfill!
    let r_late = reg
        .apply(
            ClientInput::OnTradeCancel {
                target: OrderRef::Key(k),
                cl_ord_id: None,
                venue_order_id: Some(id_ven("V1")),
                obs_boundary: ob(1, 15),
                exec_id: id_exec("H-LATE"),
                exec_ref_id: id_exec("E1"),
                rev_num: None,
                reported_cum: None,
                reported_leaves: None,
                reported_status: None,
                freshness_proven: false,
                predecessor_proven: false,
                ts: Timestamp(25),
            },
            &mut buf,
        )
        .expect("late");
    assert_eq!(
        r_late.outcome,
        Outcome::Ignored(IgnoreReason::PreCutoverBackfill)
    );
    assert_eq!(reg.get_order(k).expect("v").cum_accounted.mantissa(), 4);

    // Trace 2: Post-snapshot correction (seq 25 > 20) without predecessor_proven -> UntrustedCorrectionBase!
    let r_untrusted = reg
        .apply(
            ClientInput::OnTradeCancel {
                target: OrderRef::Key(k),
                cl_ord_id: None,
                venue_order_id: Some(id_ven("V1")),
                obs_boundary: ob(1, 25),
                exec_id: id_exec("H-NEW"),
                exec_ref_id: id_exec("E1"),
                rev_num: None,
                reported_cum: None,
                reported_leaves: None,
                reported_status: None,
                freshness_proven: false,
                predecessor_proven: false,
                ts: Timestamp(30),
            },
            &mut buf,
        )
        .expect("untrusted");
    assert_eq!(
        r_untrusted.outcome,
        Outcome::Uncertain(UncertainReason::UntrustedCorrectionBase)
    );
    assert_eq!(reg.get_order(k).expect("v").cum_accounted.mantissa(), 4);
    assert!(reg.get_order(k).expect("v").needs_reconciliation);

    // Export -> AdoptOrder round-trip into a fresh registry.
    let exported = reg.export_order(k).expect("export");
    let mut reg2 =
        ClientRegistry::try_new(RegistryConfig::for_orders(4, [0x44; 16])).expect("reg2");
    let adopted = reg2
        .apply(
            ClientInput::AdoptOrder {
                cl_ord_id: Some(id_cl("O1")),
                venue_order_id: Some(id_ven("V1")),
                instrument_id: id_inst("AAPL"),
                snapshot: exported,
                user_data: UserData(9),
                ts: Timestamp(40),
            },
            &mut buf,
        )
        .expect("adopt");
    let k2 = adopted.key.expect("k2");
    assert_eq!(reg2.get_order(k2).expect("v2").cum_accounted.mantissa(), 4);
    assert!(reg2.get_order(k2).expect("v2").history_incomplete);
    reg2.check_invariants().expect("invariants");
}

#[test]
fn test_client_alias_collision_and_timer_query_only() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(4, [0x66; 16])).expect("reg");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];

    let k1 = reg
        .apply(
            ClientInput::SendNew {
                cl_ord_id: id_cl("A1"),
                instrument_id: id_inst("AAPL"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Day,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: NonZeroQty::try_new(10, 0).expect("10"),
                limit_px: Some(Price::try_new(10_000, 2).expect("px")),
                stop_px: None,
                expire_at: Some(Timestamp(5000)),
                exec_inst: ExecInstFlags::NONE,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                user_data: UserData(0),
                ts: Timestamp(1),
            },
            &mut buf,
        )
        .expect("k1")
        .key
        .expect("k1");
    let k2 = reg
        .apply(
            ClientInput::SendNew {
                cl_ord_id: id_cl("A2"),
                instrument_id: id_inst("MSFT"),
                side: Side::Sell,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: NonZeroQty::try_new(10, 0).expect("10"),
                limit_px: Some(Price::try_new(20_000, 2).expect("px")),
                stop_px: None,
                expire_at: None,
                exec_inst: ExecInstFlags::NONE,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                user_data: UserData(0),
                ts: Timestamp(2),
            },
            &mut buf,
        )
        .expect("k2")
        .key
        .expect("k2");

    // Fact targeting k2 carrying k1's ClOrdId -> AliasCollision, zero cross-mutation!
    let r = reg
        .apply(
            ClientInput::OnAckNew {
                target: OrderRef::Key(k2),
                cl_ord_id: Some(id_cl("A1")),
                venue_order_id: Some(id_ven("V2")),
                obs_boundary: ob(1, 1),
                ts: Timestamp(3),
            },
            &mut buf,
        )
        .expect("collision");
    assert_eq!(
        r.outcome,
        Outcome::Uncertain(UncertainReason::AliasCollision)
    );
    assert_eq!(reg.get_order(k2).expect("v2").ack, AckState::Unacknowledged);

    // ClientTimer overdue emits QueryOrder(ExpiryOverdue) and NEVER sets Expired!
    let rt = reg
        .apply(
            ClientInput::ClientTimer {
                key: k1,
                deadline_rev: DeadlineRev::INITIAL,
                now: Timestamp(5000),
            },
            &mut buf,
        )
        .expect("timer");
    assert_eq!(rt.outcome, Outcome::Applied);
    assert!(matches!(
        buf[0],
        Some(ClientOutput::QueryOrder {
            reason: QueryReason::ExpiryOverdue,
            ..
        })
    ));
    assert_eq!(reg.get_order(k1).expect("v1").closure, ClosureState::Open);
}

#[test]
fn test_client_bust_and_correct_without_reported_cum_adjust_cum_reported() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(8, [0x91; 16])).expect("reg");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];

    // Order 1: qty=10, fill=4 (with reported_cum=4), bust with reported_cum=None -> New, leaves=10.
    let k1 = reg
        .apply(
            ClientInput::SendNew {
                cl_ord_id: id_cl("BC-1"),
                instrument_id: id_inst("AAPL"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: NonZeroQty::try_new(10, 0).expect("10"),
                limit_px: Some(Price::try_new(10_000, 2).expect("px")),
                stop_px: None,
                expire_at: None,
                exec_inst: ExecInstFlags::NONE,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                user_data: UserData(0),
                ts: Timestamp(1),
            },
            &mut buf,
        )
        .expect("new")
        .key
        .expect("k1");
    let _ = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(k1),
                cl_ord_id: Some(id_cl("BC-1")),
                venue_order_id: Some(id_ven("BV-1")),
                obs_boundary: ob(1, 1),
                exec_id: id_exec("BE-1"),
                last_qty: NonZeroQty::try_new(4, 0).expect("4"),
                last_px: Price::try_new(10_000, 2).expect("px"),
                reported_cum: Some(Qty::try_new(4, 0).expect("4")),
                reported_leaves: Some(Qty::try_new(6, 0).expect("6")),
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(2),
            },
            &mut buf,
        )
        .expect("fill");
    let _ = reg
        .apply(
            ClientInput::OnTradeCancel {
                target: OrderRef::Key(k1),
                cl_ord_id: Some(id_cl("BC-1")),
                venue_order_id: Some(id_ven("BV-1")),
                obs_boundary: ob(1, 2),
                exec_id: id_exec("BE-BUST"),
                exec_ref_id: id_exec("BE-1"),
                rev_num: None,
                reported_cum: None,
                reported_leaves: None,
                reported_status: None,
                freshness_proven: false,
                predecessor_proven: false,
                ts: Timestamp(3),
            },
            &mut buf,
        )
        .expect("bust");
    let v1 = reg.get_order(k1).expect("v1");
    assert_eq!(v1.ord_status, OrdStatus::New);
    assert_eq!(v1.cum_accounted.mantissa(), 0);
    assert_eq!(v1.cum_reported.mantissa(), 0);
    assert_eq!(v1.leaves_qty.mantissa(), 10);

    // Order 2: qty=10, fill=4, correct to 2 (reported_cum=None) -> PartiallyFilled, leaves=8;
    // then correct to 10 (reported_cum=None) -> Filled, leaves=0.
    let k2 = reg
        .apply(
            ClientInput::SendNew {
                cl_ord_id: id_cl("BC-2"),
                instrument_id: id_inst("AAPL"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: NonZeroQty::try_new(10, 0).expect("10"),
                limit_px: Some(Price::try_new(10_000, 2).expect("px")),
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
        .expect("new2")
        .key
        .expect("k2");
    let _ = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(k2),
                cl_ord_id: Some(id_cl("BC-2")),
                venue_order_id: Some(id_ven("BV-2")),
                obs_boundary: ob(1, 10),
                exec_id: id_exec("BE-2"),
                last_qty: NonZeroQty::try_new(4, 0).expect("4"),
                last_px: Price::try_new(10_000, 2).expect("px"),
                reported_cum: Some(Qty::try_new(4, 0).expect("4")),
                reported_leaves: Some(Qty::try_new(6, 0).expect("6")),
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(11),
            },
            &mut buf,
        )
        .expect("fill2");
    let _ = reg
        .apply(
            ClientInput::OnTradeCorrect {
                target: OrderRef::Key(k2),
                cl_ord_id: Some(id_cl("BC-2")),
                venue_order_id: Some(id_ven("BV-2")),
                obs_boundary: ob(1, 11),
                exec_id: id_exec("BE-CORR1"),
                exec_ref_id: id_exec("BE-2"),
                rev_num: Some(1),
                new_qty: NonZeroQty::try_new(2, 0).expect("2"),
                new_px: Price::try_new(10_000, 2).expect("px"),
                reported_cum: None,
                reported_leaves: None,
                reported_status: None,
                freshness_proven: false,
                predecessor_proven: false,
                ts: Timestamp(12),
            },
            &mut buf,
        )
        .expect("corr1");
    let v2 = reg.get_order(k2).expect("v2");
    assert_eq!(v2.ord_status, OrdStatus::PartiallyFilled);
    assert_eq!(v2.cum_accounted.mantissa(), 2);
    assert_eq!(v2.cum_reported.mantissa(), 2);
    assert_eq!(v2.leaves_qty.mantissa(), 8);

    let _ = reg
        .apply(
            ClientInput::OnTradeCorrect {
                target: OrderRef::Key(k2),
                cl_ord_id: Some(id_cl("BC-2")),
                venue_order_id: Some(id_ven("BV-2")),
                obs_boundary: ob(1, 12),
                exec_id: id_exec("BE-CORR2"),
                exec_ref_id: id_exec("BE-CORR1"),
                rev_num: Some(2),
                new_qty: NonZeroQty::try_new(10, 0).expect("10"),
                new_px: Price::try_new(10_000, 2).expect("px"),
                reported_cum: None,
                reported_leaves: None,
                reported_status: None,
                freshness_proven: false,
                predecessor_proven: false,
                ts: Timestamp(13),
            },
            &mut buf,
        )
        .expect("corr2");
    let v2b = reg.get_order(k2).expect("v2b");
    assert_eq!(v2b.ord_status, OrdStatus::Filled);
    assert_eq!(v2b.cum_accounted.mantissa(), 10);
    assert_eq!(v2b.cum_reported.mantissa(), 10);
    assert_eq!(v2b.leaves_qty.mantissa(), 0);
}

#[test]
fn test_client_j1_boundaryless_bust_with_reported_cum_and_j2_late_bust_after_newer_fill() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(8, [0x92; 16])).expect("reg");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];

    // J1 (S10): order 10, fill E1=4 @ seq 10, boundaryless bust (obs_boundary=None, reported_cum=Some(0))
    // -> New, cum_executed=0, cum_reported=0, leaves=10.
    let k1 = reg
        .apply(
            ClientInput::SendNew {
                cl_ord_id: id_cl("J1-1"),
                instrument_id: id_inst("AAPL"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: NonZeroQty::try_new(10, 0).expect("10"),
                limit_px: Some(Price::try_new(10_000, 2).expect("px")),
                stop_px: None,
                expire_at: None,
                exec_inst: ExecInstFlags::NONE,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                user_data: UserData(0),
                ts: Timestamp(1),
            },
            &mut buf,
        )
        .expect("new")
        .key
        .expect("k1");
    let _ = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(k1),
                cl_ord_id: Some(id_cl("J1-1")),
                venue_order_id: Some(id_ven("JV-1")),
                obs_boundary: ob(1, 10),
                exec_id: id_exec("JE-1"),
                last_qty: NonZeroQty::try_new(4, 0).expect("4"),
                last_px: Price::try_new(10_000, 2).expect("px"),
                reported_cum: Some(Qty::try_new(4, 0).expect("4")),
                reported_leaves: Some(Qty::try_new(6, 0).expect("6")),
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(10),
            },
            &mut buf,
        )
        .expect("fill");
    let _ = reg
        .apply(
            ClientInput::OnTradeCancel {
                target: OrderRef::Key(k1),
                cl_ord_id: Some(id_cl("J1-1")),
                venue_order_id: Some(id_ven("JV-1")),
                obs_boundary: None,
                exec_id: id_exec("JE-BUST"),
                exec_ref_id: id_exec("JE-1"),
                rev_num: None,
                reported_cum: Some(Qty::ZERO),
                reported_leaves: None,
                reported_status: None,
                freshness_proven: false,
                predecessor_proven: false,
                ts: Timestamp(20),
            },
            &mut buf,
        )
        .expect("boundaryless bust with reported_cum");
    let v1 = reg.get_order(k1).expect("v1");
    assert_eq!(v1.ord_status, OrdStatus::New);
    assert_eq!(v1.cum_executed.mantissa(), 0);
    assert_eq!(v1.cum_reported.mantissa(), 0);
    assert_eq!(v1.leaves_qty.mantissa(), 10);

    // J2 (S11/S12): order 10, fill E1=4 @ seq 10 (cum 4); fill E2=3 @ seq 30 reporting cum=3
    // (venue already busted E1); bust of E1 arrives late @ seq 20 -> cum_executed=3, cum_reported=3, leaves=7.
    let k2 = reg
        .apply(
            ClientInput::SendNew {
                cl_ord_id: id_cl("J2-1"),
                instrument_id: id_inst("AAPL"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: NonZeroQty::try_new(10, 0).expect("10"),
                limit_px: Some(Price::try_new(10_000, 2).expect("px")),
                stop_px: None,
                expire_at: None,
                exec_inst: ExecInstFlags::NONE,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                user_data: UserData(0),
                ts: Timestamp(100),
            },
            &mut buf,
        )
        .expect("new2")
        .key
        .expect("k2");
    let _ = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(k2),
                cl_ord_id: Some(id_cl("J2-1")),
                venue_order_id: Some(id_ven("JV-2")),
                obs_boundary: ob(1, 10),
                exec_id: id_exec("J2E-1"),
                last_qty: NonZeroQty::try_new(4, 0).expect("4"),
                last_px: Price::try_new(10_000, 2).expect("px"),
                reported_cum: Some(Qty::try_new(4, 0).expect("4")),
                reported_leaves: Some(Qty::try_new(6, 0).expect("6")),
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(110),
            },
            &mut buf,
        )
        .expect("e1");
    let _ = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(k2),
                cl_ord_id: Some(id_cl("J2-1")),
                venue_order_id: Some(id_ven("JV-2")),
                obs_boundary: ob(1, 30),
                exec_id: id_exec("J2E-2"),
                last_qty: NonZeroQty::try_new(3, 0).expect("3"),
                last_px: Price::try_new(10_000, 2).expect("px"),
                reported_cum: Some(Qty::try_new(3, 0).expect("3")),
                reported_leaves: Some(Qty::try_new(7, 0).expect("7")),
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(120),
            },
            &mut buf,
        )
        .expect("e2");
    let _ = reg
        .apply(
            ClientInput::OnTradeCancel {
                target: OrderRef::Key(k2),
                cl_ord_id: Some(id_cl("J2-1")),
                venue_order_id: Some(id_ven("JV-2")),
                obs_boundary: ob(1, 20),
                exec_id: id_exec("J2E-BUST"),
                exec_ref_id: id_exec("J2E-1"),
                rev_num: None,
                reported_cum: Some(Qty::ZERO),
                reported_leaves: None,
                reported_status: None,
                freshness_proven: false,
                predecessor_proven: false,
                ts: Timestamp(130),
            },
            &mut buf,
        )
        .expect("late bust");
    let v2 = reg.get_order(k2).expect("v2");
    assert_eq!(v2.ord_status, OrdStatus::PartiallyFilled);
    assert_eq!(v2.cum_executed.mantissa(), 3);
    assert_eq!(v2.cum_reported.mantissa(), 3);
    assert_eq!(v2.leaves_qty.mantissa(), 7);
}

#[test]
fn test_client_trade_correct_cum_reported_overflow_routes_to_numeric_overflow() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(4, [0x93; 16])).expect("reg");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];
    let k = reg
        .apply(
            ClientInput::SendNew {
                cl_ord_id: id_cl("OVF-1"),
                instrument_id: id_inst("AAPL"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                term_price_scale: 0,
                term_qty_scale: 0,
                qty: NonZeroQty::try_new(100, 0).expect("100"),
                limit_px: Some(Price::try_new(1, 0).expect("px")),
                stop_px: None,
                expire_at: None,
                exec_inst: ExecInstFlags::NONE,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                user_data: UserData(0),
                ts: Timestamp(1),
            },
            &mut buf,
        )
        .expect("new")
        .key
        .expect("k");
    let _ = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(k),
                cl_ord_id: Some(id_cl("OVF-1")),
                venue_order_id: Some(id_ven("OVF-V")),
                obs_boundary: ob(1, 1),
                exec_id: id_exec("OVF-E1"),
                last_qty: NonZeroQty::try_new(1, 0).expect("1"),
                last_px: Price::try_new(1, 0).expect("1"),
                reported_cum: Some(Qty::try_new(i64::MAX - 1, 0).expect("near max")),
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(2),
            },
            &mut buf,
        )
        .expect("fill");
    let r = reg
        .apply(
            ClientInput::OnTradeCorrect {
                target: OrderRef::Key(k),
                cl_ord_id: Some(id_cl("OVF-1")),
                venue_order_id: Some(id_ven("OVF-V")),
                obs_boundary: ob(1, 2),
                exec_id: id_exec("OVF-CORR"),
                exec_ref_id: id_exec("OVF-E1"),
                rev_num: Some(1),
                new_qty: NonZeroQty::try_new(10, 0).expect("10"),
                new_px: Price::try_new(1, 0).expect("1"),
                reported_cum: None,
                reported_leaves: None,
                reported_status: None,
                freshness_proven: false,
                predecessor_proven: false,
                ts: Timestamp(3),
            },
            &mut buf,
        )
        .expect("overflow handled");
    assert!(
        buf[..r.outputs_written]
            .iter()
            .flatten()
            .any(|o| matches!(o, ClientOutput::NumericOverflow { .. }))
    );
    let v = reg.get_order(k).expect("v");
    assert!(v.needs_reconciliation);
    // Correction was NOT partially applied!
    assert_eq!(v.cum_executed.mantissa(), 1);
    assert_eq!(v.cum_reported.mantissa(), i64::MAX - 1);
}

#[test]
fn test_client_regressed_rev_num_not_overridden_by_newer_obs_boundary() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(8, [0x92; 16])).expect("reg");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];

    let k = reg
        .apply(
            ClientInput::SendNew {
                cl_ord_id: id_cl("REV-1"),
                instrument_id: id_inst("AAPL"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: NonZeroQty::try_new(100, 0).expect("100"),
                limit_px: Some(Price::try_new(10_000, 2).expect("px")),
                stop_px: None,
                expire_at: None,
                exec_inst: ExecInstFlags::NONE,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                user_data: UserData(0),
                ts: Timestamp(1),
            },
            &mut buf,
        )
        .expect("new")
        .key
        .expect("k");
    let _ = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(k),
                cl_ord_id: Some(id_cl("REV-1")),
                venue_order_id: Some(id_ven("REV-V")),
                obs_boundary: ob(1, 1),
                exec_id: id_exec("REV-E1"),
                last_qty: NonZeroQty::try_new(60, 0).expect("60"),
                last_px: Price::try_new(10_000, 2).expect("px"),
                reported_cum: Some(Qty::try_new(60, 0).expect("60")),
                reported_leaves: Some(Qty::try_new(40, 0).expect("40")),
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(2),
            },
            &mut buf,
        )
        .expect("fill");
    // Apply rev_num = 2 (qty 60 -> 45).
    let r2 = reg
        .apply(
            ClientInput::OnTradeCorrect {
                target: OrderRef::Key(k),
                cl_ord_id: Some(id_cl("REV-1")),
                venue_order_id: Some(id_ven("REV-V")),
                obs_boundary: ob(1, 2),
                exec_id: id_exec("REV-C2"),
                exec_ref_id: id_exec("REV-E1"),
                rev_num: Some(2),
                new_qty: NonZeroQty::try_new(45, 0).expect("45"),
                new_px: Price::try_new(9_900, 2).expect("px"),
                reported_cum: Some(Qty::try_new(45, 0).expect("45")),
                reported_leaves: Some(Qty::try_new(55, 0).expect("55")),
                reported_status: None,
                freshness_proven: false,
                predecessor_proven: false,
                ts: Timestamp(3),
            },
            &mut buf,
        )
        .expect("rev 2");
    assert_eq!(r2.outcome, Outcome::Applied);
    assert_eq!(reg.get_order(k).expect("v").cum_executed.mantissa(), 45);

    // Regressed OnTradeCorrect (rev_num = 1 <= 2) with NEWER obs_boundary (1, 3) must NOT override rev 2!
    let r_stale_corr = reg
        .apply(
            ClientInput::OnTradeCorrect {
                target: OrderRef::Key(k),
                cl_ord_id: Some(id_cl("REV-1")),
                venue_order_id: Some(id_ven("REV-V")),
                obs_boundary: ob(1, 3),
                exec_id: id_exec("REV-C1-LATE"),
                exec_ref_id: id_exec("REV-E1"),
                rev_num: Some(1),
                new_qty: NonZeroQty::try_new(55, 0).expect("55"),
                new_px: Price::try_new(9_950, 2).expect("px"),
                reported_cum: Some(Qty::try_new(55, 0).expect("55")),
                reported_leaves: Some(Qty::try_new(45, 0).expect("45")),
                reported_status: None,
                freshness_proven: false,
                predecessor_proven: false,
                ts: Timestamp(4),
            },
            &mut buf,
        )
        .expect("stale corr");
    assert_eq!(
        r_stale_corr.outcome,
        Outcome::Uncertain(UncertainReason::ConflictingCorrection)
    );
    assert_eq!(reg.get_order(k).expect("v").cum_executed.mantissa(), 45);

    // Regressed OnTradeCancel (rev_num = 2 <= 2) with NEWER obs_boundary (1, 4) must ALSO be ConflictingCorrection!
    let r_stale_bust = reg
        .apply(
            ClientInput::OnTradeCancel {
                target: OrderRef::Key(k),
                cl_ord_id: Some(id_cl("REV-1")),
                venue_order_id: Some(id_ven("REV-V")),
                obs_boundary: ob(1, 4),
                exec_id: id_exec("REV-B2-LATE"),
                exec_ref_id: id_exec("REV-E1"),
                rev_num: Some(2),
                reported_cum: Some(Qty::try_new(0, 0).expect("0")),
                reported_leaves: Some(Qty::try_new(100, 0).expect("100")),
                reported_status: None,
                freshness_proven: false,
                predecessor_proven: false,
                ts: Timestamp(5),
            },
            &mut buf,
        )
        .expect("stale bust");
    assert_eq!(
        r_stale_bust.outcome,
        Outcome::Uncertain(UncertainReason::ConflictingCorrection)
    );
    assert_eq!(reg.get_order(k).expect("v").cum_executed.mantissa(), 45);
}

#[test]
fn test_client_bust_and_correct_cannot_drive_cum_accounted_negative() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(8, [0x93; 16])).expect("reg");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];

    let k = reg
        .apply(
            ClientInput::SendNew {
                cl_ord_id: id_cl("NEG-1"),
                instrument_id: id_inst("AAPL"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: NonZeroQty::try_new(100, 0).expect("100"),
                limit_px: Some(Price::try_new(10_000, 2).expect("px")),
                stop_px: None,
                expire_at: None,
                exec_inst: ExecInstFlags::NONE,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                user_data: UserData(0),
                ts: Timestamp(1),
            },
            &mut buf,
        )
        .expect("new")
        .key
        .expect("k");
    let _ = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(k),
                cl_ord_id: Some(id_cl("NEG-1")),
                venue_order_id: Some(id_ven("NEG-V")),
                obs_boundary: ob(1, 1),
                exec_id: id_exec("NEG-E1"),
                last_qty: NonZeroQty::try_new(10, 0).expect("10"),
                last_px: Price::try_new(10_000, 2).expect("px"),
                reported_cum: Some(Qty::try_new(10, 0).expect("10")),
                reported_leaves: Some(Qty::try_new(90, 0).expect("90")),
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(2),
            },
            &mut buf,
        )
        .expect("fill");
    // Authoritative snapshot with cutover_proven = true lowers cum_accounted to 5 (cum_adjustments = -5).
    let _ = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(k),
                cl_ord_id: Some(id_cl("NEG-1")),
                venue_order_id: Some(id_ven("NEG-V")),
                snapshot: OrderSnapshot {
                    obs_boundary: ob(2, 1),
                    side: Side::Buy,
                    ord_type: OrdType::Limit,
                    tif: TimeInForce::Gtc,
                    ack: AckState::Acknowledged,
                    closure: ClosureState::Open,
                    reported_status: None,
                    order_qty: NonZeroQty::try_new(100, 0).expect("100"),
                    limit_px: Some(Price::try_new(10_000, 2).expect("px")),
                    stop_px: None,
                    expire_at: None,
                    is_triggered: false,
                    exec_inst: ExecInstFlags::NONE,
                    display_qty: None,
                    min_qty: None,
                    price_spec: PriceSpec::None,
                    cum_qty: Qty::try_new(5, 0).expect("5"),
                    leaves_qty: Some(Qty::try_new(95, 0).expect("95")),
                    avg_px: None,
                },
                authoritative: true,
                cutover_proven: true,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(3),
            },
            &mut buf,
        )
        .expect("snap");
    // Busting pre-anchor fill of 10 would drive cum_accounted to 5 - 10 = -5 -> must return UntrustedCorrectionBase!
    let r_bust = reg
        .apply(
            ClientInput::OnTradeCancel {
                target: OrderRef::Key(k),
                cl_ord_id: Some(id_cl("NEG-1")),
                venue_order_id: Some(id_ven("NEG-V")),
                obs_boundary: ob(2, 2),
                exec_id: id_exec("NEG-BUST"),
                exec_ref_id: id_exec("NEG-E1"),
                rev_num: None,
                reported_cum: None,
                reported_leaves: None,
                reported_status: None,
                freshness_proven: true,
                predecessor_proven: true,
                ts: Timestamp(4),
            },
            &mut buf,
        )
        .expect("bust guarded");
    assert_eq!(
        r_bust.outcome,
        Outcome::Uncertain(UncertainReason::UntrustedCorrectionBase)
    );
    assert_eq!(reg.get_order(k).expect("v").cum_accounted.mantissa(), 5);
    reg.check_invariants().expect("invariants must hold");
}
