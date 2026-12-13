//! Regression tests for GitHub issues #166 (`ClientRegistry`) and #167 (`VenueRegistry`).

#![cfg(all(feature = "client", feature = "venue"))]

use ordstate_core::prelude::*;
use ordstate_core::state::order::PendingReplace;
use ordstate_core::types::fixed::RawQty;

fn cid(s: &str) -> ClOrdId {
    ClOrdId::try_new(s.as_bytes()).expect("valid cl_ord_id")
}
fn vid(s: &str) -> VenueOrderId {
    VenueOrderId::try_new(s.as_bytes()).expect("valid venue_order_id")
}
fn eid(s: &str) -> ExecId {
    ExecId::try_new(s.as_bytes()).expect("valid exec_id")
}
fn inst(s: &str) -> InstrumentId {
    InstrumentId::try_new(s.as_bytes()).expect("valid instrument_id")
}
fn qty(m: i64, s: u8) -> Qty {
    Qty::try_new(m, s).expect("valid qty")
}
fn nzq(m: i64, s: u8) -> NonZeroQty {
    NonZeroQty::try_new(m, s).expect("valid non-zero qty")
}
fn px(m: i64, s: u8) -> Price {
    Price::try_new(m, s).expect("valid price")
}

fn collect_client_outs(buf: &[Option<ClientOutput>], n: usize) -> Vec<ClientOutput> {
    buf.iter().take(n).flatten().copied().collect()
}

fn collect_venue_outs(buf: &[Option<VenueOutput>], n: usize) -> Vec<VenueOutput> {
    buf.iter().take(n).flatten().copied().collect()
}

fn send_and_ack_client_limit(
    reg: &mut ClientRegistry,
    cl: &str,
    v: &str,
    order_qty: i64,
    limit_px: i64,
    tif: TimeInForce,
    expire_at: Option<Timestamp>,
) -> OrderKey {
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];
    let key = reg
        .apply(
            ClientInput::SendNew {
                cl_ord_id: cid(cl),
                instrument_id: inst("AAPL"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif,
                exec_inst: ExecInstFlags::NONE,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: nzq(order_qty, 0),
                limit_px: Some(px(limit_px, 2)),
                stop_px: None,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                expire_at,
                user_data: UserData(0),
                ts: Timestamp(1),
            },
            &mut buf,
        )
        .expect("SendNew")
        .key
        .expect("key");
    let _ = reg
        .apply(
            ClientInput::OnAckNew {
                target: OrderRef::Key(key),
                cl_ord_id: None,
                venue_order_id: Some(vid(v)),
                obs_boundary: None,
                ts: Timestamp(2),
            },
            &mut buf,
        )
        .expect("OnAckNew");
    key
}

// =========================================================================
// Issue #166 Item 1a: Authoritative OnOrderSnapshot with zero leaves < qty
// =========================================================================

#[test]
fn issue_166_1a_auth_snapshot_open_zero_leaves_below_qty_reconciles_and_blocks_purge() {
    for (label, cum, reported_status) in [
        ("partial_none_status", 4, None),
        ("partial_part_status", 4, Some(ReportedStatus::new(b'1'))),
        ("zero_cum_none_status", 0, None),
    ] {
        let mut reg =
            ClientRegistry::try_new(RegistryConfig::for_orders(4, [0x66; 16])).expect("reg");
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let key =
            send_and_ack_client_limit(&mut reg, "C1", "V1", 10, 10_000, TimeInForce::Gtc, None);

        if cum > 0 {
            let _ = reg
                .apply(
                    ClientInput::OnExecution {
                        target: OrderRef::Key(key),
                        exec_id: eid("E1"),
                        cl_ord_id: None,
                        venue_order_id: None,
                        last_qty: nzq(cum, 0),
                        last_px: px(10_000, 2),
                        reported_cum: Some(qty(cum, 0)),
                        reported_leaves: Some(qty(10 - cum, 0)),
                        reported_avg_px: Some(px(10_000, 2)),
                        reported_status: Some(ReportedStatus::new(b'1')),
                        alias_segment: None,
                        obs_boundary: None,
                        freshness_proven: false,
                        ts: Timestamp(3),
                    },
                    &mut buf,
                )
                .expect("exec");
        }

        let snap = OrderSnapshot {
            side: Side::Buy,
            ord_type: OrdType::Limit,
            tif: TimeInForce::Gtc,
            is_triggered: false,
            exec_inst: ExecInstFlags::NONE,
            ack: AckState::Acknowledged,
            closure: ClosureState::Open,
            reported_status,
            order_qty: nzq(10, 0),
            limit_px: Some(px(10_000, 2)),
            stop_px: None,
            display_qty: None,
            min_qty: None,
            price_spec: PriceSpec::None,
            expire_at: None,
            cum_qty: qty(cum, 0),
            leaves_qty: Some(qty(0, 0)),
            avg_px: if cum > 0 { Some(px(10_000, 2)) } else { None },
            obs_boundary: None,
        };
        let res = reg
            .apply(
                ClientInput::OnOrderSnapshot {
                    target: OrderRef::Key(key),
                    cl_ord_id: None,
                    venue_order_id: None,
                    snapshot: snap,
                    authoritative: true,
                    cutover_proven: true,
                    resolved_cancel_req_id: None,
                    resolved_replace_req_id: None,
                    ts: Timestamp(10),
                },
                &mut buf,
            )
            .expect("snapshot");
        assert_eq!(res.outcome, Outcome::Applied, "{label}");
        let outs = collect_client_outs(&buf, res.outputs_written);
        assert!(
            outs.contains(&ClientOutput::ReconciliationRequired {
                order_key: key,
                reason: ReconcileReason::ConflictingCorrection,
            }),
            "{label}: expected ReconciliationRequired(ConflictingCorrection), got {outs:?}"
        );

        let view = reg.get_order(key).expect("view");
        assert_eq!(
            view.ord_status,
            if cum > 0 {
                OrdStatus::PartiallyFilled
            } else {
                OrdStatus::New
            },
            "{label}"
        );
        assert_eq!(view.leaves_qty, qty(10 - cum, 0), "{label}");
        assert!(view.needs_reconciliation, "{label}");

        let purge = reg.apply(
            ClientInput::ClientPurge {
                key,
                confirm_discard_history: true,
                ts: Timestamp(11),
            },
            &mut buf,
        );
        assert_eq!(
            purge,
            Err(TransitionError::OrderNotTerminal.into()),
            "{label}: open contradictory order must not be purgeable"
        );
        reg.check_invariants().expect("invariants");
    }
}

#[test]
fn issue_166_1a_adopt_open_zero_leaves_below_qty_reconciles_and_blocks_purge() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(4, [0x67; 16])).expect("reg");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];
    let snap = OrderSnapshot {
        side: Side::Buy,
        ord_type: OrdType::Limit,
        tif: TimeInForce::Gtc,
        is_triggered: false,
        exec_inst: ExecInstFlags::NONE,
        ack: AckState::Acknowledged,
        closure: ClosureState::Open,
        reported_status: None,
        order_qty: nzq(10, 0),
        limit_px: Some(px(10_000, 2)),
        stop_px: None,
        display_qty: None,
        min_qty: None,
        price_spec: PriceSpec::None,
        expire_at: None,
        cum_qty: qty(4, 0),
        leaves_qty: Some(qty(0, 0)),
        avg_px: Some(px(10_000, 2)),
        obs_boundary: None,
    };
    let res = reg
        .apply(
            ClientInput::AdoptOrder {
                cl_ord_id: Some(cid("ADOPT-1")),
                venue_order_id: Some(vid("VA-1")),
                instrument_id: inst("AAPL"),
                snapshot: snap,
                user_data: UserData(0),
                ts: Timestamp(1),
            },
            &mut buf,
        )
        .expect("adopt");
    let key = res.key.expect("key");
    let outs = collect_client_outs(&buf, res.outputs_written);
    assert!(outs.contains(&ClientOutput::OrderAdopted { order_key: key }));
    assert!(outs.contains(&ClientOutput::ReconciliationRequired {
        order_key: key,
        reason: ReconcileReason::ConflictingCorrection,
    }));
    let view = reg.get_order(key).expect("view");
    assert_eq!(view.ord_status, OrdStatus::PartiallyFilled);
    assert_eq!(view.leaves_qty, qty(6, 0));
    assert!(view.needs_reconciliation);
    assert_eq!(
        reg.apply(
            ClientInput::ClientPurge {
                key,
                confirm_discard_history: true,
                ts: Timestamp(2),
            },
            &mut buf,
        ),
        Err(TransitionError::OrderNotTerminal.into())
    );
    reg.check_invariants().expect("invariants");
}

// =========================================================================
// Issue #166 Item 1b: OnExecution with no reported_status & zero leaves
// =========================================================================

#[test]
fn issue_166_1b_execution_without_status_and_zero_leaves_reconciles_and_blocks_purge() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(4, [0x68; 16])).expect("reg");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];
    let key = send_and_ack_client_limit(&mut reg, "C1", "V1", 100, 10_000, TimeInForce::Gtc, None);

    let res = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(key),
                exec_id: eid("E1"),
                cl_ord_id: None,
                venue_order_id: None,
                last_qty: nzq(40, 0),
                last_px: px(10_000, 2),
                reported_cum: Some(qty(40, 0)),
                reported_leaves: Some(qty(0, 0)),
                reported_avg_px: Some(px(10_000, 2)),
                reported_status: None,
                alias_segment: None,
                obs_boundary: None,
                freshness_proven: false,
                ts: Timestamp(3),
            },
            &mut buf,
        )
        .expect("exec");
    let outs = collect_client_outs(&buf, res.outputs_written);
    assert!(
        outs.contains(&ClientOutput::QueryOrder {
            order_key: key,
            reason: QueryReason::ReconciliationRequired,
        }),
        "expected QueryOrder(ReconciliationRequired), got {outs:?}"
    );
    let view = reg.get_order(key).expect("view");
    assert_eq!(view.ord_status, OrdStatus::PartiallyFilled);
    assert_eq!(view.leaves_qty, qty(60, 0));
    assert!(view.needs_reconciliation);

    assert_eq!(
        reg.apply(
            ClientInput::ClientPurge {
                key,
                confirm_discard_history: true,
                ts: Timestamp(4),
            },
            &mut buf,
        ),
        Err(TransitionError::OrderNotTerminal.into())
    );
    reg.check_invariants().expect("invariants");
}

// =========================================================================
// Issue #166 Item 2: Authoritative snapshot expire_at timer transitions
// =========================================================================

#[test]
fn issue_166_2_auth_snapshot_expire_at_changes_and_reopen_manage_timers() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(8, [0x69; 16])).expect("reg");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];

    // 1. Day order with expire 1000 -> snapshot updates expire to 2000.
    let k_day = send_and_ack_client_limit(
        &mut reg,
        "DAY-1",
        "VDAY-1",
        10,
        10_000,
        TimeInForce::Day,
        Some(Timestamp(1_000)),
    );
    let mut snap = reg.export_order(k_day).expect("export");
    snap.expire_at = Some(Timestamp(2_000));
    let res = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(k_day),
                cl_ord_id: None,
                venue_order_id: None,
                snapshot: snap,
                authoritative: true,
                cutover_proven: true,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(10),
            },
            &mut buf,
        )
        .expect("snap day");
    let outs = collect_client_outs(&buf, res.outputs_written);
    assert!(outs.contains(&ClientOutput::CancelTimer {
        order_key: k_day,
        deadline_rev: DeadlineRev::INITIAL,
    }));
    assert!(outs.contains(&ClientOutput::ScheduleTimer {
        order_key: k_day,
        deadline_rev: DeadlineRev::INITIAL.checked_next().expect("rev2"),
        expire_at: Timestamp(2_000),
    }));
    assert!(outs.iter().any(|o| matches!(
        o,
        ClientOutput::TermsConverged {
            expire_at: Some(Timestamp(2_000)),
            ..
        }
    )));

    // 2. GTC order with no expiry -> snapshot sets 1500 -> snapshot clears to None.
    let k_gtc = send_and_ack_client_limit(
        &mut reg,
        "GTC-1",
        "VGTC-1",
        10,
        10_000,
        TimeInForce::Gtc,
        None,
    );
    let mut gtc_snap = reg.export_order(k_gtc).expect("export gtc");
    gtc_snap.expire_at = Some(Timestamp(1_500));
    let res_set = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(k_gtc),
                cl_ord_id: None,
                venue_order_id: None,
                snapshot: gtc_snap,
                authoritative: true,
                cutover_proven: true,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(11),
            },
            &mut buf,
        )
        .expect("snap gtc set");
    let outs_set = collect_client_outs(&buf, res_set.outputs_written);
    assert!(
        !outs_set
            .iter()
            .any(|o| matches!(o, ClientOutput::CancelTimer { .. }))
    );
    let rev2 = DeadlineRev::INITIAL.checked_next().expect("rev2");
    assert!(outs_set.contains(&ClientOutput::ScheduleTimer {
        order_key: k_gtc,
        deadline_rev: rev2,
        expire_at: Timestamp(1_500),
    }));

    gtc_snap.expire_at = None;
    let res_clr = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(k_gtc),
                cl_ord_id: None,
                venue_order_id: None,
                snapshot: gtc_snap,
                authoritative: true,
                cutover_proven: true,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(12),
            },
            &mut buf,
        )
        .expect("snap gtc clear");
    let outs_clr = collect_client_outs(&buf, res_clr.outputs_written);
    assert!(outs_clr.contains(&ClientOutput::CancelTimer {
        order_key: k_gtc,
        deadline_rev: rev2,
    }));
    assert!(
        !outs_clr
            .iter()
            .any(|o| matches!(o, ClientOutput::ScheduleTimer { .. }))
    );

    // 3. Day order closed by authoritative snapshot, then reopened -> re-arms timer.
    let mut close_snap = reg.export_order(k_day).expect("export day");
    close_snap.closure = ClosureState::Canceled;
    close_snap.leaves_qty = Some(qty(0, 0));
    let res_close = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(k_day),
                cl_ord_id: None,
                venue_order_id: None,
                snapshot: close_snap,
                authoritative: true,
                cutover_proven: true,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(20),
            },
            &mut buf,
        )
        .expect("close day");
    assert!(
        collect_client_outs(&buf, res_close.outputs_written).contains(&ClientOutput::CancelTimer {
            order_key: k_day,
            deadline_rev: rev2,
        })
    );

    let mut reopen_snap = close_snap;
    reopen_snap.closure = ClosureState::Open;
    reopen_snap.leaves_qty = Some(qty(10, 0));
    let res_reopen = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(k_day),
                cl_ord_id: None,
                venue_order_id: None,
                snapshot: reopen_snap,
                authoritative: true,
                cutover_proven: true,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(21),
            },
            &mut buf,
        )
        .expect("reopen day");
    let outs_reopen = collect_client_outs(&buf, res_reopen.outputs_written);
    let rev3 = rev2.checked_next().expect("rev3");
    assert!(outs_reopen.contains(&ClientOutput::ReconciliationRequired {
        order_key: k_day,
        reason: ReconcileReason::UnexpectedFactOnClosed,
    }));
    assert!(outs_reopen.contains(&ClientOutput::ScheduleTimer {
        order_key: k_day,
        deadline_rev: rev3,
        expire_at: Timestamp(2_000),
    }));
    reg.check_invariants().expect("invariants");
}

// =========================================================================
// Issue #166 Item 4: Overfill on authoritative snapshot and AdoptOrder
// =========================================================================

#[test]
fn issue_166_4_overfill_emitted_on_auth_snapshot_and_adopt_order() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(8, [0x6A; 16])).expect("reg");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];

    // Open authoritative snapshot with cum 9 > order_qty 6.
    let k1 = send_and_ack_client_limit(
        &mut reg,
        "OVF-1",
        "VOVF-1",
        6,
        10_000,
        TimeInForce::Gtc,
        None,
    );
    let mut snap_open = reg.export_order(k1).expect("export");
    snap_open.cum_qty = qty(9, 0);
    snap_open.leaves_qty = Some(qty(0, 0));
    snap_open.reported_status = Some(ReportedStatus::new(b'2'));
    let res = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(k1),
                cl_ord_id: None,
                venue_order_id: None,
                snapshot: snap_open,
                authoritative: true,
                cutover_proven: true,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(10),
            },
            &mut buf,
        )
        .expect("snap open overfill");
    let outs = collect_client_outs(&buf, res.outputs_written);
    assert!(outs.contains(&ClientOutput::Overfill {
        order_key: k1,
        cum_qty: qty(9, 0),
        order_qty: qty(6, 0),
    }));

    // Identical repeated snapshot must not spam duplicate Overfill.
    let res_dup = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(k1),
                cl_ord_id: None,
                venue_order_id: None,
                snapshot: snap_open,
                authoritative: true,
                cutover_proven: true,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(11),
            },
            &mut buf,
        )
        .expect("snap dup");
    assert!(
        !collect_client_outs(&buf, res_dup.outputs_written)
            .iter()
            .any(|o| matches!(o, ClientOutput::Overfill { .. }))
    );

    // Closed authoritative snapshot with cum 9 > order_qty 6.
    let k2 = send_and_ack_client_limit(
        &mut reg,
        "OVF-2",
        "VOVF-2",
        6,
        10_000,
        TimeInForce::Gtc,
        None,
    );
    let mut snap_closed = snap_open;
    snap_closed.closure = ClosureState::Canceled;
    snap_closed.reported_status = Some(ReportedStatus::new(b'4'));
    let res2 = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(k2),
                cl_ord_id: None,
                venue_order_id: None,
                snapshot: snap_closed,
                authoritative: true,
                cutover_proven: true,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(12),
            },
            &mut buf,
        )
        .expect("snap closed overfill");
    let outs2 = collect_client_outs(&buf, res2.outputs_written);
    assert!(outs2.contains(&ClientOutput::Overfill {
        order_key: k2,
        cum_qty: qty(9, 0),
        order_qty: qty(6, 0),
    }));

    // AdoptOrder with cum 9 > order_qty 6.
    let res3 = reg
        .apply(
            ClientInput::AdoptOrder {
                cl_ord_id: Some(cid("OVF-3")),
                venue_order_id: Some(vid("VOVF-3")),
                instrument_id: inst("AAPL"),
                snapshot: snap_open,
                user_data: UserData(0),
                ts: Timestamp(13),
            },
            &mut buf,
        )
        .expect("adopt overfill");
    let k3 = res3.key.expect("k3");
    let outs3 = collect_client_outs(&buf, res3.outputs_written);
    assert!(outs3.contains(&ClientOutput::OrderAdopted { order_key: k3 }));
    assert!(outs3.contains(&ClientOutput::Overfill {
        order_key: k3,
        cum_qty: qty(9, 0),
        order_qty: qty(6, 0),
    }));
    reg.check_invariants().expect("invariants");
}

// =========================================================================
// Issue #166 Item 5: Authoritative snapshot terms change emits TermsConverged
// =========================================================================

#[test]
fn issue_166_5_auth_snapshot_terms_change_emits_terms_converged() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(4, [0x6B; 16])).expect("reg");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];
    let key = send_and_ack_client_limit(&mut reg, "T1", "VT1", 10, 10_000, TimeInForce::Gtc, None);

    let mut snap = reg.export_order(key).expect("export");
    snap.order_qty = nzq(6, 0);
    snap.limit_px = Some(px(10_100, 2));
    snap.leaves_qty = Some(qty(6, 0));

    let res = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(key),
                cl_ord_id: None,
                venue_order_id: None,
                snapshot: snap,
                authoritative: true,
                cutover_proven: true,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(10),
            },
            &mut buf,
        )
        .expect("snap terms");
    let outs = collect_client_outs(&buf, res.outputs_written);
    assert!(outs.contains(&ClientOutput::TermsConverged {
        order_key: key,
        order_qty: qty(6, 0),
        limit_px: Some(px(10_100, 2)),
        stop_px: None,
        expire_at: None,
    }));

    // Same snapshot again -> no TermsConverged.
    let res2 = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(key),
                cl_ord_id: None,
                venue_order_id: None,
                snapshot: snap,
                authoritative: true,
                cutover_proven: true,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(11),
            },
            &mut buf,
        )
        .expect("snap same terms");
    assert!(
        !collect_client_outs(&buf, res2.outputs_written)
            .iter()
            .any(|o| matches!(o, ClientOutput::TermsConverged { .. }))
    );
    reg.check_invariants().expect("invariants");
}

// =========================================================================
// Issue #166 Item 6: Authoritative snapshot changing or reopening closure
// =========================================================================

#[test]
fn issue_166_6_auth_snapshot_closure_change_and_reopen_emit_outputs() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(4, [0x6C; 16])).expect("reg");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];
    let key =
        send_and_ack_client_limit(&mut reg, "CL1", "VCL1", 10, 10_000, TimeInForce::Gtc, None);

    let _ = reg
        .apply(
            ClientInput::OnCanceled {
                target: OrderRef::Key(key),
                cl_ord_id: None,
                venue_order_id: None,
                reported_cum: Some(qty(0, 0)),
                reported_leaves: Some(qty(0, 0)),
                reported_avg_px: None,
                obs_boundary: None,
                ts: Timestamp(5),
            },
            &mut buf,
        )
        .expect("cancel");

    // Authoritative snapshot moves venue-closed Canceled -> Expired.
    let mut snap_exp = reg.export_order(key).expect("export");
    snap_exp.closure = ClosureState::Expired;
    let res_exp = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(key),
                cl_ord_id: None,
                venue_order_id: None,
                snapshot: snap_exp,
                authoritative: true,
                cutover_proven: true,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(10),
            },
            &mut buf,
        )
        .expect("snap expired");
    let outs_exp = collect_client_outs(&buf, res_exp.outputs_written);
    assert!(outs_exp.contains(&ClientOutput::OrderClosed {
        order_key: key,
        closure: ClosureState::Expired,
        closure_source: ClosureSource::VenueFact,
    }));

    // Authoritative snapshot reopens venue-closed Expired -> Open.
    let mut snap_open = snap_exp;
    snap_open.closure = ClosureState::Open;
    snap_open.leaves_qty = Some(qty(10, 0));
    let res_open = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(key),
                cl_ord_id: None,
                venue_order_id: None,
                snapshot: snap_open,
                authoritative: true,
                cutover_proven: true,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(11),
            },
            &mut buf,
        )
        .expect("snap reopen");
    let outs_open = collect_client_outs(&buf, res_open.outputs_written);
    assert!(outs_open.contains(&ClientOutput::ReconciliationRequired {
        order_key: key,
        reason: ReconcileReason::UnexpectedFactOnClosed,
    }));
    let view = reg.get_order(key).expect("view");
    assert_eq!(view.closure, ClosureState::Open);
    assert!(view.needs_reconciliation);
    reg.check_invariants().expect("invariants");
}

// =========================================================================
// Issue #167 Item 1: for_orders(n) sustains replace churn + cancels for n/n
// =========================================================================

#[test]
fn issue_167_1_for_orders_holds_full_order_capacity_under_replace_churn_and_cancel() {
    for n in [8u32, 64u32] {
        let mut reg =
            VenueRegistry::try_new(RegistryConfig::for_orders(n, [0x71; 16])).expect("reg");
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let mut keys = Vec::with_capacity(n as usize);
        let mut active_cl = Vec::with_capacity(n as usize);

        for i in 0..n {
            let cl_s = format!("O{i}-0");
            let key = reg
                .apply(
                    VenueInput::ClientNewOrder {
                        cl_ord_id: cid(&cl_s),
                        report_exec_id: eid(&format!("RN-{i}")),
                        instrument_id: inst("AAPL"),
                        side: Side::Buy,
                        ord_type: OrdType::Limit,
                        tif: TimeInForce::Gtc,
                        term_price_scale: 2,
                        term_qty_scale: 0,
                        qty: qty(10, 0),
                        limit_px: Some(px(10_000, 2)),
                        stop_px: None,
                        expire_at: None,
                        exec_inst: ExecInstFlags::NONE,
                        display_qty: None,
                        min_qty: None,
                        price_spec: PriceSpec::None,
                        user_data: UserData(u64::from(i)),
                        ts: Timestamp(1),
                    },
                    &mut buf,
                )
                .expect("new")
                .key
                .expect("key");
            let _ = reg
                .apply(
                    VenueInput::EngineAcceptNew {
                        key,
                        exec_id: eid(&format!("AN-{i}")),
                        venue_order_id: vid(&format!("V-{i}")),
                        ts: Timestamp(2),
                    },
                    &mut buf,
                )
                .expect("ack");
            keys.push(key);
            active_cl.push(cl_s);
        }

        // 8 rounds of replace churn on every single live order.
        for round in 1..=8u32 {
            for i in 0..n as usize {
                let new_cl = format!("O{i}-R{round}");
                let res = reg
                    .apply(
                        VenueInput::ClientReplaceRequest {
                            cl_ord_id: cid(&new_cl),
                            orig_cl_ord_id: cid(&active_cl[i]),
                            report_exec_id: eid(&format!("RR-{i}-{round}")),
                            new_qty: qty(10 + i64::from(round), 0),
                            new_limit_px: FieldUpdate::Keep,
                            new_stop_px: FieldUpdate::Keep,
                            new_expire_at: FieldUpdate::Keep,
                            new_display_qty: FieldUpdate::Keep,
                            new_min_qty: FieldUpdate::Keep,
                            new_price_spec: FieldUpdate::Keep,
                            ts: Timestamp(10 + u64::from(round)),
                        },
                        &mut buf,
                    )
                    .expect("replace request must not hit cl_ord_id_index capacity");
                assert_eq!(res.outcome, Outcome::Applied);
                let _ = reg
                    .apply(
                        VenueInput::EngineAcceptReplace {
                            key: keys[i],
                            exec_id: eid(&format!("AR-{i}-{round}")),
                            req_cl_ord_id: cid(&new_cl),
                            new_venue_order_id: None,
                            ts: Timestamp(20 + u64::from(round)),
                        },
                        &mut buf,
                    )
                    .expect("accept replace");
                active_cl[i] = new_cl;
            }
        }

        // Now every single live order must still accept ClientCancelRequest.
        for (i, cur_cl) in active_cl.iter().enumerate() {
            let cxl_cl = format!("O{i}-CXL");
            let res = reg
                .apply(
                    VenueInput::ClientCancelRequest {
                        cl_ord_id: cid(&cxl_cl),
                        orig_cl_ord_id: cid(cur_cl),
                        report_exec_id: eid(&format!("RC-{i}")),
                        ts: Timestamp(100),
                    },
                    &mut buf,
                )
                .expect("cancel request must not hit cl_ord_id_index capacity");
            assert_eq!(res.outcome, Outcome::Applied);
        }
        reg.check_invariants().expect("invariants");
    }
}

// =========================================================================
// Issue #167 Item 2: Unsolicited EngineExpire emits CancelTimer
// =========================================================================

#[test]
fn issue_167_2_unsolicited_engine_expire_emits_cancel_timer_but_timer_driven_does_not() {
    let mut reg = VenueRegistry::try_new(RegistryConfig::for_orders(4, [0x72; 16])).expect("reg");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];

    // 1. Unsolicited expire (expected_deadline_rev: None) on armed GTD order emits CancelTimer.
    let k1 = reg
        .apply(
            VenueInput::ClientNewOrder {
                cl_ord_id: cid("GTD-1"),
                report_exec_id: eid("RG1"),
                instrument_id: inst("AAPL"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtd,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: qty(10, 0),
                limit_px: Some(px(10_000, 2)),
                stop_px: None,
                expire_at: Some(Timestamp(10_000)),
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
            VenueInput::EngineAcceptNew {
                key: k1,
                exec_id: eid("AG1"),
                venue_order_id: vid("VG1"),
                ts: Timestamp(2),
            },
            &mut buf,
        )
        .expect("ack");

    let res_unsol = reg
        .apply(
            VenueInput::EngineExpire {
                key: k1,
                exec_id: eid("EG1"),
                expected_deadline_rev: None,
                ts: Timestamp(100),
            },
            &mut buf,
        )
        .expect("unsolicited expire");
    let outs_unsol = collect_venue_outs(&buf, res_unsol.outputs_written);
    assert!(outs_unsol.contains(&VenueOutput::CancelTimer {
        order_key: k1,
        deadline_rev: DeadlineRev::INITIAL,
    }));
    assert!(outs_unsol.iter().any(|o| matches!(
        o,
        VenueOutput::EmitExecReport {
            exec_type: ExecType::Expired,
            ..
        }
    )));

    // 2. Timer-driven expire (expected_deadline_rev: Some(INITIAL)) does NOT emit CancelTimer.
    let k2 = reg
        .apply(
            VenueInput::ClientNewOrder {
                cl_ord_id: cid("GTD-2"),
                report_exec_id: eid("RG2"),
                instrument_id: inst("AAPL"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtd,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: qty(10, 0),
                limit_px: Some(px(10_000, 2)),
                stop_px: None,
                expire_at: Some(Timestamp(10_000)),
                exec_inst: ExecInstFlags::NONE,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                user_data: UserData(0),
                ts: Timestamp(1),
            },
            &mut buf,
        )
        .expect("new2")
        .key
        .expect("k2");
    let _ = reg
        .apply(
            VenueInput::EngineAcceptNew {
                key: k2,
                exec_id: eid("AG2"),
                venue_order_id: vid("VG2"),
                ts: Timestamp(2),
            },
            &mut buf,
        )
        .expect("ack2");

    let res_timer = reg
        .apply(
            VenueInput::EngineExpire {
                key: k2,
                exec_id: eid("EG2"),
                expected_deadline_rev: Some(DeadlineRev::INITIAL),
                ts: Timestamp(10_000),
            },
            &mut buf,
        )
        .expect("timer expire");
    let outs_timer = collect_venue_outs(&buf, res_timer.outputs_written);
    assert!(
        !outs_timer
            .iter()
            .any(|o| matches!(o, VenueOutput::CancelTimer { .. }))
    );
    reg.check_invariants().expect("invariants");
}

// =========================================================================
// Issue #167 Item 3: FOK/AON reopen refused when partially filled
// =========================================================================

#[test]
fn issue_167_3_fok_and_aon_refuse_partial_reopen_on_bust_and_correct() {
    let mut reg = VenueRegistry::try_new(RegistryConfig::for_orders(8, [0x73; 16])).expect("reg");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];

    // 1. FOK 10: fills 6 + 4 -> bust 4 with reopen: true refused (FokPartialClosure).
    let k_fok = reg
        .apply(
            VenueInput::ClientNewOrder {
                cl_ord_id: cid("FOK-1"),
                report_exec_id: eid("RF1"),
                instrument_id: inst("AAPL"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Fok,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: qty(10, 0),
                limit_px: Some(px(10_000, 2)),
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
        .expect("fok new")
        .key
        .expect("k_fok");
    let _ = reg
        .apply(
            VenueInput::EngineAcceptNew {
                key: k_fok,
                exec_id: eid("AF1"),
                venue_order_id: vid("VF1"),
                ts: Timestamp(2),
            },
            &mut buf,
        )
        .expect("fok ack");
    let _ = reg
        .apply(
            VenueInput::EngineFill {
                key: k_fok,
                exec_id: eid("FF1"),
                last_qty: nzq(6, 0),
                last_px: px(10_000, 2),
                ts: Timestamp(3),
            },
            &mut buf,
        )
        .expect("fill 6");
    let _ = reg
        .apply(
            VenueInput::EngineFill {
                key: k_fok,
                exec_id: eid("FF2"),
                last_qty: nzq(4, 0),
                last_px: px(10_000, 2),
                ts: Timestamp(4),
            },
            &mut buf,
        )
        .expect("fill 4");

    assert_eq!(
        reg.apply(
            VenueInput::EngineBust {
                key: k_fok,
                exec_id: eid("BF1"),
                exec_ref_id: eid("FF2"),
                reopen: true,
                ts: Timestamp(5),
            },
            &mut buf,
        ),
        Err(TransitionError::FokPartialClosure.into())
    );
    // Correcting FF2 from 4 -> 2 with reopen: true is also refused.
    assert_eq!(
        reg.apply(
            VenueInput::EngineCorrect {
                key: k_fok,
                exec_id: eid("CF1"),
                exec_ref_id: eid("FF2"),
                new_qty: nzq(2, 0),
                new_px: px(10_000, 2),
                reopen: true,
                ts: Timestamp(6),
            },
            &mut buf,
        ),
        Err(TransitionError::FokPartialClosure.into())
    );
    // With reopen: false it closes Canceled and purges cleanly.
    let _ = reg
        .apply(
            VenueInput::EngineBust {
                key: k_fok,
                exec_id: eid("BF2"),
                exec_ref_id: eid("FF2"),
                reopen: false,
                ts: Timestamp(7),
            },
            &mut buf,
        )
        .expect("bust reopen false");
    let _ = reg
        .apply(
            VenueInput::VenuePurge {
                key: k_fok,
                confirm_discard_history: true,
                ts: Timestamp(8),
            },
            &mut buf,
        )
        .expect("purge fok");

    // 2. AON 10: fills 6 + 4 -> bust 4 / correct with reopen: true refused (AllOrNonePartialClosure).
    let k_aon = reg
        .apply(
            VenueInput::ClientNewOrder {
                cl_ord_id: cid("AON-1"),
                report_exec_id: eid("RA1"),
                instrument_id: inst("AAPL"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: qty(10, 0),
                limit_px: Some(px(10_000, 2)),
                stop_px: None,
                expire_at: None,
                exec_inst: ExecInstFlags::from_bits(ExecInstFlags::ALL_OR_NONE),
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                user_data: UserData(0),
                ts: Timestamp(10),
            },
            &mut buf,
        )
        .expect("aon new")
        .key
        .expect("k_aon");
    let _ = reg
        .apply(
            VenueInput::EngineAcceptNew {
                key: k_aon,
                exec_id: eid("AA1"),
                venue_order_id: vid("VA1"),
                ts: Timestamp(11),
            },
            &mut buf,
        )
        .expect("aon ack");
    let _ = reg
        .apply(
            VenueInput::EngineFill {
                key: k_aon,
                exec_id: eid("FA1"),
                last_qty: nzq(10, 0),
                last_px: px(10_000, 2),
                ts: Timestamp(12),
            },
            &mut buf,
        )
        .expect("fill 10");

    assert_eq!(
        reg.apply(
            VenueInput::EngineCorrect {
                key: k_aon,
                exec_id: eid("CA1"),
                exec_ref_id: eid("FA1"),
                new_qty: nzq(6, 0),
                new_px: px(10_000, 2),
                reopen: true,
                ts: Timestamp(13),
            },
            &mut buf,
        ),
        Err(TransitionError::AllOrNonePartialClosure.into())
    );
    // Full bust back to 0 with reopen: true IS allowed and can subsequently be canceled.
    let _ = reg
        .apply(
            VenueInput::EngineBust {
                key: k_aon,
                exec_id: eid("BA1"),
                exec_ref_id: eid("FA1"),
                reopen: true,
                ts: Timestamp(14),
            },
            &mut buf,
        )
        .expect("full bust reopen to 0");
    let _ = reg
        .apply(
            VenueInput::EngineAcceptCancel {
                key: k_aon,
                exec_id: eid("XA1"),
                req_cl_ord_id: None,
                ts: Timestamp(15),
            },
            &mut buf,
        )
        .expect("cancel at cum 0");
    reg.check_invariants().expect("invariants");
}

// =========================================================================
// Issue #167 Item 5: VenueImportOrder validates pending_replace
// =========================================================================

#[test]
fn issue_167_5_venue_import_rejects_invalid_pending_replace() {
    let mut src = VenueRegistry::try_new(RegistryConfig::for_orders(4, [0x75; 16])).expect("src");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];
    let key = src
        .apply(
            VenueInput::ClientNewOrder {
                cl_ord_id: cid("IMP-1"),
                report_exec_id: eid("RI1"),
                instrument_id: inst("AAPL"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: qty(10, 0),
                limit_px: Some(px(10_000, 2)),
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
        .expect("key");
    let _ = src
        .apply(
            VenueInput::EngineAcceptNew {
                key,
                exec_id: eid("AI1"),
                venue_order_id: vid("VI1"),
                ts: Timestamp(2),
            },
            &mut buf,
        )
        .expect("ack");
    let _ = src
        .apply(
            VenueInput::ClientReplaceRequest {
                cl_ord_id: cid("IMP-R1"),
                orig_cl_ord_id: cid("IMP-1"),
                report_exec_id: eid("RIR1"),
                new_qty: qty(8, 0),
                new_limit_px: FieldUpdate::Keep,
                new_stop_px: FieldUpdate::Keep,
                new_expire_at: FieldUpdate::Keep,
                new_display_qty: FieldUpdate::Keep,
                new_min_qty: FieldUpdate::Keep,
                new_price_spec: FieldUpdate::Keep,
                ts: Timestamp(3),
            },
            &mut buf,
        )
        .expect("replace req");

    let valid_snap = src.export_order(key).expect("export");

    // Patch pending_replace.new_qty to 0 and -5, and new_limit_px to Clear (invalid for Limit).
    for bad_pr in [
        PendingReplace {
            new_qty: RawQty(0),
            ..valid_snap.pending_replace.expect("pr")
        },
        PendingReplace {
            new_qty: RawQty(-5),
            ..valid_snap.pending_replace.expect("pr")
        },
        PendingReplace {
            new_limit_px: FieldUpdate::Clear,
            ..valid_snap.pending_replace.expect("pr")
        },
    ] {
        let mut dst =
            VenueRegistry::try_new(RegistryConfig::for_orders(4, [0x75; 16])).expect("dst");
        let mut bad_snap = valid_snap;
        bad_snap.pending_replace = Some(bad_pr);
        let res = dst.apply(
            VenueInput::VenueImportOrder {
                snapshot: bad_snap,
                ts: Timestamp(4),
            },
            &mut buf,
        );
        assert!(
            matches!(res, Err(OrdstateError::Validation(_))),
            "expected Validation error on bad pending_replace, got {res:?}"
        );
    }

    // Valid snapshot still imports cleanly.
    let mut dst = VenueRegistry::try_new(RegistryConfig::for_orders(4, [0x75; 16])).expect("dst");
    let res = dst
        .apply(
            VenueInput::VenueImportOrder {
                snapshot: valid_snap,
                ts: Timestamp(4),
            },
            &mut buf,
        )
        .expect("valid import");
    assert_eq!(res.outcome, Outcome::Applied);
    dst.check_invariants().expect("invariants");
}

// =========================================================================
// Issue #167 Item 6: Venue OrderView.cum_reported consistent native/imported
// =========================================================================

#[test]
fn issue_167_6_venue_view_cum_reported_consistent_between_native_and_imported() {
    let mut src = VenueRegistry::try_new(RegistryConfig::for_orders(4, [0x76; 16])).expect("src");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];
    let key = src
        .apply(
            VenueInput::ClientNewOrder {
                cl_ord_id: cid("CR-1"),
                report_exec_id: eid("RCR1"),
                instrument_id: inst("AAPL"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: qty(10, 0),
                limit_px: Some(px(10_000, 2)),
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
        .expect("key");
    let _ = src
        .apply(
            VenueInput::EngineAcceptNew {
                key,
                exec_id: eid("ACR1"),
                venue_order_id: vid("VCR1"),
                ts: Timestamp(2),
            },
            &mut buf,
        )
        .expect("ack");
    let _ = src
        .apply(
            VenueInput::EngineFill {
                key,
                exec_id: eid("FCR1"),
                last_qty: nzq(4, 0),
                last_px: px(10_000, 2),
                ts: Timestamp(3),
            },
            &mut buf,
        )
        .expect("fill 4");

    let native_view = src.get_order(key).expect("native view");
    assert_eq!(native_view.cum_executed, qty(4, 0));
    assert_eq!(native_view.cum_reported, qty(0, 0));

    let snap = src.export_order(key).expect("export");
    let mut dst = VenueRegistry::try_new(RegistryConfig::for_orders(4, [0x76; 16])).expect("dst");
    let imported_key = dst
        .apply(
            VenueInput::VenueImportOrder {
                snapshot: snap,
                ts: Timestamp(4),
            },
            &mut buf,
        )
        .expect("import")
        .key
        .expect("imported key");
    let imported_view = dst.get_order(imported_key).expect("imported view");
    assert_eq!(imported_view.cum_executed, qty(4, 0));
    assert_eq!(imported_view.cum_reported, native_view.cum_reported);

    let _ = dst
        .apply(
            VenueInput::EngineFill {
                key: imported_key,
                exec_id: eid("FCR2"),
                last_qty: nzq(2, 0),
                last_px: px(10_000, 2),
                ts: Timestamp(5),
            },
            &mut buf,
        )
        .expect("fill 2");
    let after_fill = dst.get_order(imported_key).expect("after fill");
    assert_eq!(after_fill.cum_executed, qty(6, 0));
    assert_eq!(after_fill.cum_reported, qty(0, 0));
    dst.check_invariants().expect("invariants");
}

// =========================================================================
// PR #171 Thread 2: Authoritative OnOrderSnapshot timer transitions for
// effective Filled <-> PartiallyFilled lifecycle changes
// =========================================================================

#[test]
fn pr171_thread2_snapshot_filled_and_reopen_timer_transitions() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(4, [0x77; 16])).expect("reg");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];

    let key = send_and_ack_client_limit(
        &mut reg,
        "SNAP-TMR-1",
        "V-SNAP-TMR-1",
        10,
        10_000,
        TimeInForce::Day,
        Some(Timestamp(1_000)),
    );
    let initial_rev = reg.get_order(key).expect("view").deadline_rev;

    // 1. Authoritative snapshot transitions New -> Filled (ClosureState::Open):
    // must emit CancelTimer with initial_rev.
    let res1 = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("SNAP-TMR-1")),
                venue_order_id: Some(vid("V-SNAP-TMR-1")),
                snapshot: OrderSnapshot {
                    ack: AckState::Acknowledged,
                    closure: ClosureState::Open,
                    side: Side::Buy,
                    ord_type: OrdType::Limit,
                    tif: TimeInForce::Day,
                    is_triggered: false,
                    exec_inst: ExecInstFlags::NONE,
                    order_qty: nzq(10, 0),
                    limit_px: Some(px(10_000, 2)),
                    stop_px: None,
                    display_qty: None,
                    min_qty: None,
                    price_spec: PriceSpec::None,
                    expire_at: Some(Timestamp(1_000)),
                    cum_qty: qty(10, 0),
                    leaves_qty: Some(qty(0, 0)),
                    avg_px: Some(px(10_000, 2)),
                    reported_status: Some(ReportedStatus::new(b'2')),
                    obs_boundary: Some(ObsBoundary::new(1, SeqNum::try_new(10).expect("seq"))),
                },
                authoritative: true,
                cutover_proven: true,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(10),
            },
            &mut buf,
        )
        .expect("snap filled");
    let outs1 = collect_client_outs(&buf, res1.outputs_written);
    assert!(
        outs1.contains(&ClientOutput::CancelTimer {
            order_key: key,
            deadline_rev: initial_rev,
        }),
        "New -> Filled snapshot must cancel armed timer; got {outs1:?}"
    );
    let view1 = reg.get_order(key).expect("view1");
    assert_eq!(view1.ord_status, OrdStatus::Filled);

    // 2. Authoritative correction snapshot transitions Filled -> PartiallyFilled with same expiry:
    // must bump deadline_rev and emit ScheduleTimer.
    let res2 = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("SNAP-TMR-1")),
                venue_order_id: Some(vid("V-SNAP-TMR-1")),
                snapshot: OrderSnapshot {
                    ack: AckState::Acknowledged,
                    closure: ClosureState::Open,
                    side: Side::Buy,
                    ord_type: OrdType::Limit,
                    tif: TimeInForce::Day,
                    is_triggered: false,
                    exec_inst: ExecInstFlags::NONE,
                    order_qty: nzq(10, 0),
                    limit_px: Some(px(10_000, 2)),
                    stop_px: None,
                    display_qty: None,
                    min_qty: None,
                    price_spec: PriceSpec::None,
                    expire_at: Some(Timestamp(1_000)),
                    cum_qty: qty(4, 0),
                    leaves_qty: Some(qty(6, 0)),
                    avg_px: Some(px(10_000, 2)),
                    reported_status: Some(ReportedStatus::new(b'1')),
                    obs_boundary: Some(ObsBoundary::new(1, SeqNum::try_new(11).expect("seq"))),
                },
                authoritative: true,
                cutover_proven: true,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(11),
            },
            &mut buf,
        )
        .expect("snap partially filled");
    let outs2 = collect_client_outs(&buf, res2.outputs_written);
    let view2 = reg.get_order(key).expect("view2");
    assert_eq!(view2.ord_status, OrdStatus::PartiallyFilled);
    assert!(
        view2.deadline_rev.get() > initial_rev.get(),
        "deadline_rev must advance when re-arming timer"
    );
    assert!(
        outs2.contains(&ClientOutput::ScheduleTimer {
            order_key: key,
            deadline_rev: view2.deadline_rev,
            expire_at: Timestamp(1_000),
        }),
        "Filled -> PartiallyFilled snapshot must re-arm timer with fresh rev; got {outs2:?}"
    );
    reg.check_invariants().expect("invariants");
}

// =========================================================================
// PR #171 Thread 12: VenueImportOrder accepts triggered Stop / TrailingStop
// with a pre-trigger pending_replace that conflicts with live post-trigger state
// =========================================================================

#[test]
fn pr171_thread12_venue_import_accepts_triggered_stop_with_pending_stop_px_replace() {
    let mut src = VenueRegistry::try_new(RegistryConfig::for_orders(4, [0x78; 16])).expect("src");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];

    let key = src
        .apply(
            VenueInput::ClientNewOrder {
                cl_ord_id: cid("STP-1"),
                report_exec_id: eid("RSTP1"),
                instrument_id: inst("AAPL"),
                side: Side::Buy,
                ord_type: OrdType::Stop,
                tif: TimeInForce::Gtc,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: qty(10, 0),
                limit_px: None,
                stop_px: Some(px(10_500, 2)),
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
        .expect("key");
    let _ = src
        .apply(
            VenueInput::EngineAcceptNew {
                key,
                exec_id: eid("ASTP1"),
                venue_order_id: vid("VSTP1"),
                ts: Timestamp(2),
            },
            &mut buf,
        )
        .expect("ack");
    let _ = src
        .apply(
            VenueInput::ClientReplaceRequest {
                cl_ord_id: cid("STP-R1"),
                orig_cl_ord_id: cid("STP-1"),
                report_exec_id: eid("RSTPR1"),
                new_qty: qty(10, 0),
                new_limit_px: FieldUpdate::Keep,
                new_stop_px: FieldUpdate::Set(px(10_600, 2)),
                new_expire_at: FieldUpdate::Keep,
                new_display_qty: FieldUpdate::Keep,
                new_min_qty: FieldUpdate::Keep,
                new_price_spec: FieldUpdate::Keep,
                ts: Timestamp(3),
            },
            &mut buf,
        )
        .expect("replace req");
    let _ = src
        .apply(
            VenueInput::EngineTriggerStop {
                key,
                exec_id: None,
                triggered_stop_px: None,
                activated_limit_px: None,
                ts: Timestamp(4),
            },
            &mut buf,
        )
        .expect("trigger stop");
    src.check_invariants().expect("src invariants");

    let snap = src.export_order(key).expect("export");
    assert!(snap.is_triggered);
    assert!(snap.pending_replace.is_some());

    let mut dst = VenueRegistry::try_new(RegistryConfig::for_orders(4, [0x78; 16])).expect("dst");
    let res = dst
        .apply(
            VenueInput::VenueImportOrder {
                snapshot: snap,
                ts: Timestamp(5),
            },
            &mut buf,
        )
        .expect("import must succeed for reachable triggered stop with pending replace");
    assert_eq!(res.outcome, Outcome::Applied);
    let imported_key = res.key.expect("imported key");
    let outs = collect_venue_outs(&buf, res.outputs_written);
    assert_eq!(
        outs,
        vec![VenueOutput::OrderImported {
            order_key: imported_key
        }]
    );
    dst.check_invariants().expect("dst invariants");

    // EngineAcceptReplace still enforces post-trigger immutability; EngineRejectReplace clears it.
    let accept_err = dst.apply(
        VenueInput::EngineAcceptReplace {
            key: imported_key,
            req_cl_ord_id: cid("STP-R1"),
            exec_id: eid("ARSTP1"),
            new_venue_order_id: None,
            ts: Timestamp(6),
        },
        &mut buf,
    );
    assert!(
        matches!(
            accept_err,
            Err(OrdstateError::Transition(
                TransitionError::InvalidTransition { .. }
            ))
        ),
        "EngineAcceptReplace must still reject post-trigger stop_px mutation; got {accept_err:?}"
    );
    let rej = dst
        .apply(
            VenueInput::EngineRejectReplace {
                key: imported_key,
                req_cl_ord_id: cid("STP-R1"),
                reason: CxlRejReason::Other,
                venue_code: 0,
                ts: Timestamp(7),
            },
            &mut buf,
        )
        .expect("reject replace");
    assert_eq!(rej.outcome, Outcome::Applied);
    dst.check_invariants().expect("dst invariants after reject");
}

// =========================================================================
// PR #171 Thread 13: export_order -> AdoptOrder round-trips cleanly after
// OnExecution with zero leaves and an execution gap
// =========================================================================

#[test]
fn pr171_thread13_export_adopt_roundtrip_with_zero_leaves_and_gap() {
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(4, [0x79; 16])).expect("reg");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];

    let key = reg
        .apply(
            ClientInput::AdoptOrder {
                cl_ord_id: Some(cid("ADOPT-GAP-1")),
                venue_order_id: Some(vid("V-ADOPT-GAP-1")),
                instrument_id: inst("AAPL"),
                snapshot: OrderSnapshot {
                    ack: AckState::Acknowledged,
                    closure: ClosureState::Open,
                    side: Side::Buy,
                    ord_type: OrdType::Limit,
                    tif: TimeInForce::Gtc,
                    is_triggered: false,
                    exec_inst: ExecInstFlags::NONE,
                    order_qty: nzq(16, 0),
                    limit_px: Some(px(10_000, 2)),
                    stop_px: None,
                    display_qty: None,
                    min_qty: None,
                    price_spec: PriceSpec::None,
                    expire_at: None,
                    cum_qty: qty(5, 0),
                    leaves_qty: Some(qty(11, 0)),
                    avg_px: Some(px(10_000, 2)),
                    reported_status: Some(ReportedStatus::new(b'1')),
                    obs_boundary: Some(ObsBoundary::new(1, SeqNum::try_new(4).expect("seq"))),
                },
                user_data: UserData(0),
                ts: Timestamp(1),
            },
            &mut buf,
        )
        .expect("adopt")
        .key
        .expect("key");

    let exec_res = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("ADOPT-GAP-1")),
                venue_order_id: Some(vid("V-ADOPT-GAP-1")),
                obs_boundary: Some(ObsBoundary::new(1, SeqNum::try_new(5).expect("seq"))),
                exec_id: eid("EGAP1"),
                last_qty: nzq(1, 0),
                last_px: px(10_000, 2),
                reported_cum: Some(qty(16, 0)),
                reported_leaves: Some(qty(0, 0)),
                reported_avg_px: Some(px(10_000, 2)),
                reported_status: None,
                alias_segment: None,
                freshness_proven: true,
                ts: Timestamp(2),
            },
            &mut buf,
        )
        .expect("on_execution");
    let exec_outs = collect_client_outs(&buf, exec_res.outputs_written);
    assert!(
        exec_outs.contains(&ClientOutput::QueryOrder {
            order_key: key,
            reason: QueryReason::ReconciliationRequired,
        }),
        "zero leaves with effective cum 6 < order_qty 16 must flag reconciliation; got {exec_outs:?}"
    );
    assert!(
        exec_outs.iter().any(|o| matches!(
            o,
            ClientOutput::Gap { order_key, missing_qty }
            if *order_key == key && *missing_qty == qty(10, 0)
        )),
        "expected Gap(10); got {exec_outs:?}"
    );

    let orig_view = reg.get_order(key).expect("orig view");
    assert_eq!(orig_view.ord_status, OrdStatus::PartiallyFilled);
    assert_eq!(orig_view.cum_accounted, qty(6, 0));
    assert_eq!(orig_view.leaves_qty, qty(10, 0));
    assert!(orig_view.needs_reconciliation);

    let exported = reg.export_order(key).expect("export");
    let mut copy_reg =
        ClientRegistry::try_new(RegistryConfig::for_orders(4, [0x79; 16])).expect("copy_reg");
    let adopt_res = copy_reg
        .apply(
            ClientInput::AdoptOrder {
                cl_ord_id: Some(cid("ADOPT-GAP-1")),
                venue_order_id: Some(vid("V-ADOPT-GAP-1")),
                instrument_id: inst("AAPL"),
                snapshot: exported,
                user_data: UserData(0),
                ts: Timestamp(3),
            },
            &mut buf,
        )
        .expect("adopt exported");
    let copy_key = adopt_res.key.expect("copy key");
    let adopt_outs = collect_client_outs(&buf, adopt_res.outputs_written);
    assert_eq!(
        adopt_outs,
        vec![ClientOutput::OrderAdopted {
            order_key: copy_key
        }]
    );

    let copy_view = copy_reg.get_order(copy_key).expect("copy view");
    assert_eq!(copy_view.ord_status, orig_view.ord_status);
    assert_eq!(copy_view.cum_accounted, orig_view.cum_accounted);
    assert_eq!(copy_view.leaves_qty, orig_view.leaves_qty);

    // Purgeability matches on both original and adopted copy.
    let orig_purge = reg.apply(
        ClientInput::ClientPurge {
            key,
            confirm_discard_history: true,
            ts: Timestamp(4),
        },
        &mut buf,
    );
    let copy_purge = copy_reg.apply(
        ClientInput::ClientPurge {
            key: copy_key,
            confirm_discard_history: true,
            ts: Timestamp(4),
        },
        &mut buf,
    );
    assert!(matches!(
        orig_purge,
        Err(OrdstateError::Transition(TransitionError::OrderNotTerminal))
    ));
    assert!(matches!(
        copy_purge,
        Err(OrdstateError::Transition(TransitionError::OrderNotTerminal))
    ));
}
