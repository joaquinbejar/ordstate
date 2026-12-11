//! Regression tests for issues #136 and #137 (`ClientRegistry::export_order`
//! causal handover certification and non-authoritative broker closure after
//! `LocalInference` rejection).

use ordstate_core::prelude::*;

fn obs(epoch: u64, seq: u64) -> ObsBoundary {
    ObsBoundary::new(epoch, SeqNum::try_new(seq).expect("non-zero seq"))
}

fn cl(s: &str) -> ClOrdId {
    ClOrdId::try_new(s.as_bytes()).expect("cl")
}

fn vid(s: &str) -> VenueOrderId {
    VenueOrderId::try_new(s.as_bytes()).expect("vid")
}

fn exec(s: &str) -> ExecId {
    ExecId::try_new(s.as_bytes()).expect("exec")
}

fn inst(s: &str) -> InstrumentId {
    InstrumentId::try_new(s.as_bytes()).expect("inst")
}

fn day_limit_send(reg: &mut ClientRegistry, id: &str, ts: u64) -> OrderKey {
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];
    let r = reg
        .apply(
            ClientInput::SendNew {
                cl_ord_id: cl(id),
                instrument_id: inst("AAPL"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Day,
                exec_inst: ExecInstFlags::NONE,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: NonZeroQty::try_new(100, 0).expect("qty"),
                limit_px: Some(Price::try_new(10_000, 2).expect("px")),
                stop_px: None,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                expire_at: Some(Timestamp(10_000)),
                user_data: UserData(0),
                ts: Timestamp(ts),
            },
            &mut buf,
        )
        .expect("send new");
    r.key.expect("key")
}

fn open_day_snapshot(cum: i64, boundary: Option<ObsBoundary>) -> OrderSnapshot {
    OrderSnapshot {
        side: Side::Buy,
        ord_type: OrdType::Limit,
        tif: TimeInForce::Day,
        is_triggered: false,
        exec_inst: ExecInstFlags::NONE,
        ack: AckState::Acknowledged,
        closure: ClosureState::Open,
        reported_status: None,
        order_qty: NonZeroQty::try_new(100, 0).expect("oq"),
        limit_px: Some(Price::try_new(10_000, 2).expect("px")),
        stop_px: None,
        display_qty: None,
        min_qty: None,
        price_spec: PriceSpec::None,
        expire_at: Some(Timestamp(10_000)),
        cum_qty: Qty::try_new(cum, 0).expect("cum"),
        leaves_qty: Some(Qty::try_new(100 - cum, 0).expect("leaves")),
        avg_px: None,
        obs_boundary: boundary,
    }
}

#[test]
fn issue_136_contiguous_ordered_export_adopt_prevents_double_count_and_accepts_new_fill() {
    let mut src = ClientRegistry::try_new(RegistryConfig::for_orders(8, [0x36; 16])).expect("src");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];

    let k = day_limit_send(&mut src, "C136-1", 1);
    let _ = src
        .apply(
            ClientInput::OnAckNew {
                target: OrderRef::Key(k),
                cl_ord_id: Some(cl("C136-1")),
                venue_order_id: Some(vid("V136-1")),
                obs_boundary: None,
                ts: Timestamp(2),
            },
            &mut buf,
        )
        .expect("ack");

    // Authoritative bounded snapshot at (1, 100) with cum=0.
    let _ = src
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(k),
                cl_ord_id: None,
                venue_order_id: None,
                snapshot: open_day_snapshot(0, Some(obs(1, 100))),
                authoritative: true,
                cutover_proven: true,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(3),
            },
            &mut buf,
        )
        .expect("auth snap");

    // Contiguous execution at (1, 101) for 1 unit.
    let r_exec = src
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(k),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: Some(obs(1, 101)),
                exec_id: exec("E-101"),
                last_qty: NonZeroQty::try_new(1, 0).expect("q"),
                last_px: Price::try_new(10_000, 2).expect("px"),
                reported_cum: None,
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(4),
            },
            &mut buf,
        )
        .expect("exec 101");
    assert_eq!(r_exec.outcome, Outcome::Applied);

    // Exported snapshot certifies (1, 101) along with cum_qty=1.
    let exported = src.export_order(k).expect("export");
    assert_eq!(exported.cum_qty, Qty::try_new(1, 0).expect("q1"));
    assert_eq!(exported.obs_boundary, Some(obs(1, 101)));

    // Adopt in a fresh registry.
    let mut dst = ClientRegistry::try_new(RegistryConfig::for_orders(8, [0x36; 16])).expect("dst");
    let adopted = dst
        .apply(
            ClientInput::AdoptOrder {
                cl_ord_id: Some(cl("C136-1")),
                venue_order_id: Some(vid("V136-1")),
                instrument_id: inst("AAPL"),
                snapshot: exported,
                user_data: UserData(0),
                ts: Timestamp(5),
            },
            &mut buf,
        )
        .expect("adopt");
    let dk = adopted.key.expect("dk");

    // Re-delivering seq 101 must be ignored as Stale (no double count).
    let replay_101 = dst
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(dk),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: Some(obs(1, 101)),
                exec_id: exec("E-101"),
                last_qty: NonZeroQty::try_new(1, 0).expect("q"),
                last_px: Price::try_new(10_000, 2).expect("px"),
                reported_cum: None,
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(6),
            },
            &mut buf,
        )
        .expect("replay 101");
    assert_eq!(
        replay_101.outcome,
        Outcome::Ignored(IgnoreReason::PreCutoverBackfill)
    );
    assert_eq!(
        dst.get_order(dk).expect("v").cum_accounted,
        Qty::try_new(1, 0).expect("q1")
    );

    // Delivering genuinely new seq 102 applies cleanly and brings cum_accounted to 2.
    let new_102 = dst
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(dk),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: Some(obs(1, 102)),
                exec_id: exec("E-102"),
                last_qty: NonZeroQty::try_new(1, 0).expect("q"),
                last_px: Price::try_new(10_000, 2).expect("px"),
                reported_cum: None,
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(7),
            },
            &mut buf,
        )
        .expect("new 102");
    assert_eq!(new_102.outcome, Outcome::Applied);
    assert_eq!(
        dst.get_order(dk).expect("v").cum_accounted,
        Qty::try_new(2, 0).expect("q2")
    );
}

#[test]
fn issue_136_gaps_incomparable_epochs_and_boundaryless_anchors_export_none_boundary() {
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];

    // 1. Sequence gap: cutover (1, 100), then execution at (1, 105) -> export obs_boundary=None
    //    so adoption neither double-counts (1, 105) nor hides missing (1, 102).
    let mut src1 =
        ClientRegistry::try_new(RegistryConfig::for_orders(8, [0x37; 16])).expect("src1");
    let k1 = day_limit_send(&mut src1, "C136-GAP", 1);
    let _ = src1
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(k1),
                cl_ord_id: None,
                venue_order_id: Some(vid("V-GAP")),
                snapshot: open_day_snapshot(0, Some(obs(1, 100))),
                authoritative: true,
                cutover_proven: true,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(2),
            },
            &mut buf,
        )
        .expect("snap");
    let _ = src1
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(k1),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: Some(obs(1, 105)),
                exec_id: exec("E-105"),
                last_qty: NonZeroQty::try_new(1, 0).expect("q"),
                last_px: Price::try_new(10_000, 2).expect("px"),
                reported_cum: None,
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(3),
            },
            &mut buf,
        )
        .expect("exec 105");
    let exp_gap = src1.export_order(k1).expect("export gap");
    assert_eq!(exp_gap.cum_qty, Qty::try_new(1, 0).expect("q1"));
    assert_eq!(exp_gap.obs_boundary, None);

    let mut dst1 =
        ClientRegistry::try_new(RegistryConfig::for_orders(8, [0x37; 16])).expect("dst1");
    let dk1 = dst1
        .apply(
            ClientInput::AdoptOrder {
                cl_ord_id: Some(cl("C136-GAP")),
                venue_order_id: Some(vid("V-GAP")),
                instrument_id: inst("AAPL"),
                snapshot: exp_gap,
                user_data: UserData(0),
                ts: Timestamp(4),
            },
            &mut buf,
        )
        .expect("adopt gap")
        .key
        .expect("dk1");
    // Unproven replay of 105 is Uncertain (no double count).
    let r105 = dst1
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(dk1),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: Some(obs(1, 105)),
                exec_id: exec("E-105"),
                last_qty: NonZeroQty::try_new(1, 0).expect("q"),
                last_px: Price::try_new(10_000, 2).expect("px"),
                reported_cum: None,
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(5),
            },
            &mut buf,
        )
        .expect("105");
    assert_eq!(
        r105.outcome,
        Outcome::Uncertain(UncertainReason::EvictedLedgerUnproven)
    );
    // Unproven delayed missing fill 102 is Uncertain (NOT silently hidden as Stale).
    let r102 = dst1
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(dk1),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: Some(obs(1, 102)),
                exec_id: exec("E-102"),
                last_qty: NonZeroQty::try_new(1, 0).expect("q"),
                last_px: Price::try_new(10_000, 2).expect("px"),
                reported_cum: None,
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(6),
            },
            &mut buf,
        )
        .expect("102");
    assert_eq!(
        r102.outcome,
        Outcome::Uncertain(UncertainReason::EvictedLedgerUnproven)
    );

    // 2. Incomparable epoch: cutover (1, 100), then proven exec in epoch (2, 5) -> obs_boundary=None.
    let mut src2 =
        ClientRegistry::try_new(RegistryConfig::for_orders(8, [0x38; 16])).expect("src2");
    let k2 = day_limit_send(&mut src2, "C136-EP", 1);
    let _ = src2
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(k2),
                cl_ord_id: None,
                venue_order_id: Some(vid("V-EP")),
                snapshot: open_day_snapshot(0, Some(obs(1, 100))),
                authoritative: true,
                cutover_proven: true,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(2),
            },
            &mut buf,
        )
        .expect("snap");
    let _ = src2
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(k2),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: Some(obs(2, 5)),
                exec_id: exec("E-2-5"),
                last_qty: NonZeroQty::try_new(1, 0).expect("q"),
                last_px: Price::try_new(10_000, 2).expect("px"),
                reported_cum: None,
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: true,
                ts: Timestamp(3),
            },
            &mut buf,
        )
        .expect("exec ep2");
    assert_eq!(
        src2.export_order(k2).expect("export ep2").obs_boundary,
        None
    );

    // 3. Boundaryless anchor followed by proven bounded fill -> obs_boundary=None.
    let mut src3 =
        ClientRegistry::try_new(RegistryConfig::for_orders(8, [0x39; 16])).expect("src3");
    let k3 = day_limit_send(&mut src3, "C136-BL", 1);
    let _ = src3
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(k3),
                cl_ord_id: None,
                venue_order_id: Some(vid("V-BL")),
                snapshot: open_day_snapshot(0, None),
                authoritative: true,
                cutover_proven: true,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(2),
            },
            &mut buf,
        )
        .expect("snap bl");
    let _ = src3
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(k3),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: Some(obs(1, 101)),
                exec_id: exec("E-BL-101"),
                last_qty: NonZeroQty::try_new(1, 0).expect("q"),
                last_px: Price::try_new(10_000, 2).expect("px"),
                reported_cum: None,
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: true,
                ts: Timestamp(3),
            },
            &mut buf,
        )
        .expect("exec bl");
    assert_eq!(src3.export_order(k3).expect("export bl").obs_boundary, None);
}

#[test]
fn issue_137_non_auth_closed_snapshot_promotes_local_inference_and_prevents_reopen() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(8, [0x3A; 16])).expect("reg");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];

    // 1. Stage DAY limit order and fail locally before ack -> Rejected / LocalInference.
    let k = day_limit_send(&mut reg, "C137-1", 1);
    let r_fail = reg
        .apply(
            ClientInput::SendFailed {
                req_cl_ord_id: cl("C137-1"),
                reason: LocalRejectReason::TransportDisconnected,
                ts: Timestamp(2),
            },
            &mut buf,
        )
        .expect("send failed");
    assert_eq!(r_fail.outcome, Outcome::Applied);
    let v_fail = reg.get_order(k).expect("v fail");
    assert_eq!(v_fail.closure, ClosureState::Rejected);
    assert_eq!(v_fail.closure_source, Some(ClosureSource::LocalInference));

    // Non-authoritative OPEN snapshot is still rejected as Stale (monotonicity preserved).
    let r_open = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(k),
                cl_ord_id: None,
                venue_order_id: None,
                snapshot: open_day_snapshot(0, Some(obs(1, 90))),
                authoritative: false,
                cutover_proven: false,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(3),
            },
            &mut buf,
        )
        .expect("open snap");
    assert_eq!(r_open.outcome, Outcome::Ignored(IgnoreReason::Stale));

    // 2. Non-authoritative CLOSED snapshot at (1, 100) promotes LocalInference -> VenueFact(Canceled).
    let mut closed_snap = open_day_snapshot(0, Some(obs(1, 100)));
    closed_snap.closure = ClosureState::Canceled;
    let r_close = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(k),
                cl_ord_id: None,
                venue_order_id: None,
                snapshot: closed_snap,
                authoritative: false,
                cutover_proven: false,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(4),
            },
            &mut buf,
        )
        .expect("closed snap");
    assert_eq!(r_close.outcome, Outcome::Applied);
    let close_outs: Vec<_> = buf[..r_close.outputs_written]
        .iter()
        .flatten()
        .cloned()
        .collect();
    assert_eq!(
        close_outs,
        vec![ClientOutput::OrderClosed {
            order_key: k,
            closure: ClosureState::Canceled,
            closure_source: ClosureSource::VenueFact,
        }]
    );
    let v_closed = reg.get_order(k).expect("v closed");
    assert_eq!(v_closed.closure, ClosureState::Canceled);
    assert_eq!(v_closed.closure_source, Some(ClosureSource::VenueFact));
    assert_eq!(v_closed.ack, AckState::Acknowledged);

    // Repeating the identical bounded snapshot is rejected as Stale; a boundaryless repeat
    // returns Applied with 0 outputs (#132 dedup).
    let r_repeat = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(k),
                cl_ord_id: None,
                venue_order_id: None,
                snapshot: closed_snap,
                authoritative: false,
                cutover_proven: false,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(5),
            },
            &mut buf,
        )
        .expect("repeat snap");
    assert_eq!(r_repeat.outcome, Outcome::Ignored(IgnoreReason::Stale));
    assert_eq!(r_repeat.outputs_written, 0);

    let mut closed_snap_unbounded = closed_snap;
    closed_snap_unbounded.obs_boundary = None;
    let r_repeat_ub = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(k),
                cl_ord_id: None,
                venue_order_id: None,
                snapshot: closed_snap_unbounded,
                authoritative: false,
                cutover_proven: false,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(5),
            },
            &mut buf,
        )
        .expect("repeat unbounded snap");
    assert_eq!(r_repeat_ub.outcome, Outcome::Applied);
    assert_eq!(r_repeat_ub.outputs_written, 0);

    // 3. Subsequent execution at (1, 101) accounts for the fill WITHOUT reopening or rearming timer.
    let r_exec = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(k),
                cl_ord_id: None,
                venue_order_id: None,
                obs_boundary: Some(obs(1, 101)),
                exec_id: exec("E-137-101"),
                last_qty: NonZeroQty::try_new(1, 0).expect("q"),
                last_px: Price::try_new(10_000, 2).expect("px"),
                reported_cum: None,
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(6),
            },
            &mut buf,
        )
        .expect("late exec");
    assert_eq!(r_exec.outcome, Outcome::Applied);
    let exec_outs: Vec<_> = buf[..r_exec.outputs_written]
        .iter()
        .flatten()
        .cloned()
        .collect();
    assert!(
        !exec_outs
            .iter()
            .any(|o| matches!(o, ClientOutput::LocalClosureReversed { .. })),
        "must not emit LocalClosureReversed on venue-closed order: {exec_outs:?}"
    );
    assert!(
        !exec_outs
            .iter()
            .any(|o| matches!(o, ClientOutput::ScheduleTimer { .. })),
        "must not rearm deadline timer on venue-closed order: {exec_outs:?}"
    );
    let v_final = reg.get_order(k).expect("v final");
    assert_eq!(v_final.closure, ClosureState::Canceled);
    assert_eq!(v_final.closure_source, Some(ClosureSource::VenueFact));
    assert_eq!(v_final.cum_accounted, Qty::try_new(1, 0).expect("q1"));
}
