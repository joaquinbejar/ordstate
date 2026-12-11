//! Regression tests for issue #132 (follow-ups to #112 on non-authoritative
//! snapshots and `export_order` average-price overflow).

#![cfg(feature = "client")]

use ordstate_core::prelude::*;

fn cid(s: &str) -> ClOrdId {
    ClOrdId::try_new(s.as_bytes()).expect("cid")
}
fn vid(s: &str) -> VenueOrderId {
    VenueOrderId::try_new(s.as_bytes()).expect("vid")
}
fn eid(s: &str) -> ExecId {
    ExecId::try_new(s.as_bytes()).expect("eid")
}
fn inst(s: &str) -> InstrumentId {
    InstrumentId::try_new(s.as_bytes()).expect("inst")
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

fn submit_and_ack(
    reg: &mut ClientRegistry,
    cl_id: &str,
    venue_id: &str,
    order_qty: i64,
    exec_inst: ExecInstFlags,
) -> OrderKey {
    let mut out = [None; MAX_OUTPUTS_PER_CALL];
    let r = reg
        .apply(
            ClientInput::SendNew {
                cl_ord_id: cid(cl_id),
                instrument_id: inst("AAPL"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                exec_inst,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: nz_qty(order_qty, 0),
                limit_px: Some(px(10_000, 2)),
                stop_px: None,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                expire_at: None,
                user_data: UserData(0),
                ts: Timestamp(1),
            },
            &mut out,
        )
        .expect("send new");
    let key = r.key.expect("order key");

    let ack = reg
        .apply(
            ClientInput::OnAckNew {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid(cl_id)),
                venue_order_id: Some(vid(venue_id)),
                obs_boundary: None,
                ts: Timestamp(2),
            },
            &mut out,
        )
        .expect("ack");
    assert_eq!(ack.outcome, Outcome::Applied);

    key
}

#[allow(clippy::too_many_arguments)]
fn apply_fill(
    reg: &mut ClientRegistry,
    key: OrderKey,
    cl_id: &str,
    venue_id: &str,
    exec_id: &str,
    last_qty: NonZeroQty,
    last_px: Price,
    reported_cum: Option<Qty>,
    ts: u64,
) {
    let mut out = [None; MAX_OUTPUTS_PER_CALL];
    let res = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid(cl_id)),
                venue_order_id: Some(vid(venue_id)),
                exec_id: eid(exec_id),
                last_qty,
                last_px,
                reported_cum,
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                obs_boundary: None,
                freshness_proven: true,
                alias_segment: None,
                ts: Timestamp(ts),
            },
            &mut out,
        )
        .expect("fill");
    assert_eq!(res.outcome, Outcome::Applied);
}

// ============================================================================
// Item 1: Deduplicate Gap and AllOrNonePartialClosure on repeated snapshots
// ============================================================================

#[test]
fn issue_132_item1_repeated_non_auth_snapshot_does_not_repeat_gap_or_aon() {
    let cfg = RegistryConfig::for_orders(4, [1; 16]);
    let mut reg = ClientRegistry::try_new(cfg).expect("reg");
    let mut out = [None; MAX_OUTPUTS_PER_CALL];

    let key = submit_and_ack(
        &mut reg,
        "AON-1",
        "V-1",
        100,
        ExecInstFlags::from_bits(ExecInstFlags::ALL_OR_NONE),
    );
    apply_fill(
        &mut reg,
        key,
        "AON-1",
        "V-1",
        "E-1",
        nz_qty(10, 0),
        px(10_000, 2),
        Some(qty(10, 0)),
        3,
    );

    let mut snap = reg.export_order(key).expect("export");
    snap.closure = ClosureState::Canceled;
    snap.cum_qty = qty(40, 0);
    snap.leaves_qty = Some(qty(0, 0));

    // Snapshot #1: emits OrderClosed, Gap(30), AllOrNonePartialClosure(40/100).
    let res1 = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("AON-1")),
                venue_order_id: Some(vid("V-1")),
                snapshot: snap,
                authoritative: false,
                cutover_proven: false,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(4),
            },
            &mut out,
        )
        .expect("snap #1");
    assert_eq!(res1.outcome, Outcome::Applied);
    let emitted1: Vec<ClientOutput> = out[..res1.outputs_written]
        .iter()
        .flatten()
        .copied()
        .collect();
    assert_eq!(emitted1.len(), 3, "expected 3 outputs, got {emitted1:?}");
    assert!(emitted1.iter().any(|o| matches!(
        o,
        ClientOutput::OrderClosed {
            closure: ClosureState::Canceled,
            ..
        }
    )));
    assert!(emitted1.iter().any(|o| matches!(
        o,
        ClientOutput::Gap { missing_qty, .. } if *missing_qty == qty(30, 0)
    )));
    assert!(emitted1.iter().any(|o| matches!(
        o,
        ClientOutput::AllOrNonePartialClosure {
            cum_qty,
            order_qty,
            ..
        } if *cum_qty == qty(40, 0) && *order_qty == qty(100, 0)
    )));

    // Snapshot #2 & #3: identical repeats must emit zero outputs.
    for ts in [5, 6] {
        let res = reg
            .apply(
                ClientInput::OnOrderSnapshot {
                    target: OrderRef::Key(key),
                    cl_ord_id: Some(cid("AON-1")),
                    venue_order_id: Some(vid("V-1")),
                    snapshot: snap,
                    authoritative: false,
                    cutover_proven: false,
                    resolved_cancel_req_id: None,
                    resolved_replace_req_id: None,
                    ts: Timestamp(ts),
                },
                &mut out,
            )
            .expect("repeat snap");
        assert_eq!(res.outcome, Outcome::Applied);
        assert_eq!(
            res.outputs_written, 0,
            "identical repeat at ts={ts} must emit no outputs"
        );
    }

    // Snapshot #4: missing quantity increases (cum_qty 40 -> 60) -> emits updated Gap(50) + AON(60/100).
    let mut snap_higher = snap;
    snap_higher.cum_qty = qty(60, 0);
    let res4 = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("AON-1")),
                venue_order_id: Some(vid("V-1")),
                snapshot: snap_higher,
                authoritative: false,
                cutover_proven: false,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(7),
            },
            &mut out,
        )
        .expect("snap #4");
    assert_eq!(res4.outcome, Outcome::Applied);
    let emitted4: Vec<ClientOutput> = out[..res4.outputs_written]
        .iter()
        .flatten()
        .copied()
        .collect();
    assert_eq!(emitted4.len(), 2, "expected Gap + AON, got {emitted4:?}");
    assert!(emitted4.iter().any(|o| matches!(
        o,
        ClientOutput::Gap { missing_qty, .. } if *missing_qty == qty(50, 0)
    )));
    assert!(emitted4.iter().any(|o| matches!(
        o,
        ClientOutput::AllOrNonePartialClosure {
            cum_qty,
            order_qty,
            ..
        } if *cum_qty == qty(60, 0) && *order_qty == qty(100, 0)
    )));

    // Snapshot #5: identical repeat of cum_qty=60 emits zero outputs.
    let res5 = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("AON-1")),
                venue_order_id: Some(vid("V-1")),
                snapshot: snap_higher,
                authoritative: false,
                cutover_proven: false,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(8),
            },
            &mut out,
        )
        .expect("snap #5");
    assert_eq!(res5.outcome, Outcome::Applied);
    assert_eq!(res5.outputs_written, 0);

    reg.check_invariants().expect("invariants");
}

#[test]
fn issue_132_item1_aon_equal_cum_and_non_aon_gap_do_not_repeat() {
    let cfg = RegistryConfig::for_orders(4, [2; 16]);
    let mut reg = ClientRegistry::try_new(cfg).expect("reg");
    let mut out = [None; MAX_OUTPUTS_PER_CALL];

    // AON order with cum_qty == accounted (10): AllOrNonePartialClosure emitted once.
    let aon_key = submit_and_ack(
        &mut reg,
        "AON-EQ",
        "V-EQ",
        100,
        ExecInstFlags::from_bits(ExecInstFlags::ALL_OR_NONE),
    );
    apply_fill(
        &mut reg,
        aon_key,
        "AON-EQ",
        "V-EQ",
        "E-EQ",
        nz_qty(10, 0),
        px(10_000, 2),
        Some(qty(10, 0)),
        3,
    );
    let mut snap_eq = reg.export_order(aon_key).expect("export");
    snap_eq.closure = ClosureState::Canceled;
    snap_eq.cum_qty = qty(10, 0);

    let r1 = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(aon_key),
                cl_ord_id: Some(cid("AON-EQ")),
                venue_order_id: Some(vid("V-EQ")),
                snapshot: snap_eq,
                authoritative: false,
                cutover_proven: false,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(4),
            },
            &mut out,
        )
        .expect("aon eq #1");
    assert_eq!(r1.outcome, Outcome::Applied);
    assert_eq!(r1.outputs_written, 2); // OrderClosed + AllOrNonePartialClosure

    let r2 = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(aon_key),
                cl_ord_id: Some(cid("AON-EQ")),
                venue_order_id: Some(vid("V-EQ")),
                snapshot: snap_eq,
                authoritative: false,
                cutover_proven: false,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(5),
            },
            &mut out,
        )
        .expect("aon eq #2");
    assert_eq!(r2.outcome, Outcome::Applied);
    assert_eq!(r2.outputs_written, 0);

    // Non-AON order with gap: Gap(30) emitted once, not on repeat.
    let key = submit_and_ack(&mut reg, "ORD-1", "V-1", 100, ExecInstFlags::NONE);
    apply_fill(
        &mut reg,
        key,
        "ORD-1",
        "V-1",
        "E-1",
        nz_qty(10, 0),
        px(10_000, 2),
        Some(qty(10, 0)),
        6,
    );
    let mut snap_gap = reg.export_order(key).expect("export");
    snap_gap.closure = ClosureState::Canceled;
    snap_gap.cum_qty = qty(40, 0);

    let g1 = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("ORD-1")),
                venue_order_id: Some(vid("V-1")),
                snapshot: snap_gap,
                authoritative: false,
                cutover_proven: false,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(7),
            },
            &mut out,
        )
        .expect("gap #1");
    assert_eq!(g1.outcome, Outcome::Applied);
    assert_eq!(g1.outputs_written, 2); // OrderClosed + Gap(30)

    let g2 = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("ORD-1")),
                venue_order_id: Some(vid("V-1")),
                snapshot: snap_gap,
                authoritative: false,
                cutover_proven: false,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(8),
            },
            &mut out,
        )
        .expect("gap #2");
    assert_eq!(g2.outcome, Outcome::Applied);
    assert_eq!(g2.outputs_written, 0);

    reg.check_invariants().expect("invariants");
}

// ============================================================================
// Item 2: cum_baseline arithmetic in non-authoritative OnOrderSnapshot
// ============================================================================

fn setup_replaced_order_with_baseline(
    reg: &mut ClientRegistry,
    cl_id: &str,
    rep_cl_id: &str,
    venue_id: &str,
) -> OrderKey {
    let mut out = [None; MAX_OUTPUTS_PER_CALL];
    let key = submit_and_ack(reg, cl_id, venue_id, 100, ExecInstFlags::NONE);

    // 10 filled before replace.
    apply_fill(
        reg,
        key,
        cl_id,
        venue_id,
        "E-PRE",
        nz_qty(10, 0),
        px(10_000, 2),
        Some(qty(10, 0)),
        3,
    );

    // Replace with resets_cum_baseline: true (cum_baseline becomes 10).
    let sr = reg
        .apply(
            ClientInput::SendReplace {
                target: OrderRef::Key(key),
                req_cl_ord_id: cid(rep_cl_id),
                new_qty: nz_qty(100, 0),
                new_limit_px: FieldUpdate::Set(px(10_100, 2)),
                new_stop_px: FieldUpdate::Keep,
                new_display_qty: FieldUpdate::Keep,
                new_min_qty: FieldUpdate::Keep,
                new_price_spec: FieldUpdate::Keep,
                new_expire_at: FieldUpdate::Keep,
                ts: Timestamp(4),
            },
            &mut out,
        )
        .expect("send replace");
    assert_eq!(sr.outcome, Outcome::Applied);

    let or = reg
        .apply(
            ClientInput::OnReplaced {
                target: OrderRef::Key(key),
                cl_ord_id: None,
                req_cl_ord_id: Some(cid(rep_cl_id)),
                unsolicited: false,
                venue_order_id: Some(vid(venue_id)),
                new_venue_order_id: None,
                new_qty: nz_qty(100, 0),
                new_limit_px: FieldUpdate::Set(px(10_100, 2)),
                new_stop_px: FieldUpdate::Keep,
                new_display_qty: FieldUpdate::Keep,
                new_min_qty: FieldUpdate::Keep,
                new_price_spec: FieldUpdate::Keep,
                new_expire_at: FieldUpdate::Keep,
                resets_cum_baseline: true,
                obs_boundary: None,
                ts: Timestamp(5),
            },
            &mut out,
        )
        .expect("on replaced");
    assert_eq!(or.outcome, Outcome::Applied);

    // 5 more filled since replace (total accounted = 15, venue reports 5 since replace).
    apply_fill(
        reg,
        key,
        rep_cl_id,
        venue_id,
        "E-POST",
        nz_qty(5, 0),
        px(10_100, 2),
        Some(qty(5, 0)),
        6,
    );

    key
}

#[test]
fn issue_132_item2_non_auth_snapshot_uses_cum_baseline_for_gap_and_consistency() {
    let cfg = RegistryConfig::for_orders(4, [3; 16]);
    let mut reg = ClientRegistry::try_new(cfg).expect("reg");
    let mut out = [None; MAX_OUTPUTS_PER_CALL];

    // Case A: venue reports cum 20 since replace -> true total 30 -> Gap(15).
    let k1 = setup_replaced_order_with_baseline(&mut reg, "BASE-1", "BASE-1R", "VB-1");
    let mut snap_gap = reg.export_order(k1).expect("export k1");
    snap_gap.closure = ClosureState::Canceled;
    snap_gap.cum_qty = qty(20, 0);
    snap_gap.leaves_qty = Some(qty(0, 0));

    let r1 = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(k1),
                cl_ord_id: Some(cid("BASE-1R")),
                venue_order_id: Some(vid("VB-1")),
                snapshot: snap_gap,
                authoritative: false,
                cutover_proven: false,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(7),
            },
            &mut out,
        )
        .expect("snap with gap");
    assert_eq!(r1.outcome, Outcome::Applied);
    let emitted1: Vec<ClientOutput> = out[..r1.outputs_written]
        .iter()
        .flatten()
        .copied()
        .collect();
    assert!(emitted1.iter().any(|o| matches!(
        o,
        ClientOutput::OrderClosed {
            closure: ClosureState::Canceled,
            ..
        }
    )));
    assert!(
        emitted1.iter().any(|o| matches!(
            o,
            ClientOutput::Gap { missing_qty, .. } if *missing_qty == qty(15, 0)
        )),
        "expected Gap(15), got {emitted1:?}"
    );
    let view1 = reg.get_order(k1).expect("view k1");
    assert_eq!(view1.cum_reported, qty(30, 0));

    // Case B: venue reports consistent cum 5 since replace -> NOT Stale, closes cleanly with no Gap.
    let k2 = setup_replaced_order_with_baseline(&mut reg, "BASE-2", "BASE-2R", "VB-2");
    let mut snap_ok = reg.export_order(k2).expect("export k2");
    snap_ok.closure = ClosureState::Canceled;
    snap_ok.cum_qty = qty(5, 0);
    snap_ok.leaves_qty = Some(qty(0, 0));

    let r2 = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(k2),
                cl_ord_id: Some(cid("BASE-2R")),
                venue_order_id: Some(vid("VB-2")),
                snapshot: snap_ok,
                authoritative: false,
                cutover_proven: false,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(8),
            },
            &mut out,
        )
        .expect("consistent snap");
    assert_eq!(r2.outcome, Outcome::Applied);
    let emitted2: Vec<ClientOutput> = out[..r2.outputs_written]
        .iter()
        .flatten()
        .copied()
        .collect();
    assert_eq!(
        emitted2.len(),
        1,
        "expected only OrderClosed, got {emitted2:?}"
    );
    assert!(matches!(
        emitted2[0],
        ClientOutput::OrderClosed {
            closure: ClosureState::Canceled,
            ..
        }
    ));
    let view2 = reg.get_order(k2).expect("view k2");
    assert_eq!(view2.cum_reported, qty(15, 0));
    assert_eq!(view2.closure, ClosureState::Canceled);

    reg.check_invariants().expect("invariants");
}

// ============================================================================
// Item 3: Finer-scale snapshot.cum_qty in non-authoritative OnOrderSnapshot
// ============================================================================

#[test]
fn issue_132_item3_finer_scale_cum_qty_widens_instead_of_zero() {
    let cfg = RegistryConfig::for_orders(4, [4; 16]);
    let mut reg = ClientRegistry::try_new(cfg).expect("reg");
    let mut out = [None; MAX_OUTPUTS_PER_CALL];

    // Order with qty scale 0, 10 filled, AON, qty 100.
    let k1 = submit_and_ack(
        &mut reg,
        "FINE-1",
        "VF-1",
        100,
        ExecInstFlags::from_bits(ExecInstFlags::ALL_OR_NONE),
    );
    apply_fill(
        &mut reg,
        k1,
        "FINE-1",
        "VF-1",
        "EF-1",
        nz_qty(10, 0),
        px(10_000, 2),
        Some(qty(10, 0)),
        3,
    );

    // Regressed finer-scale value (5.0 < 10.0) must be Ignored(Stale) without widening.
    let mut snap_regressed = reg.export_order(k1).expect("export k1");
    snap_regressed.cum_qty = qty(50, 1);
    let r_stale = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(k1),
                cl_ord_id: Some(cid("FINE-1")),
                venue_order_id: Some(vid("VF-1")),
                snapshot: snap_regressed,
                authoritative: false,
                cutover_proven: false,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(4),
            },
            &mut out,
        )
        .expect("regressed finer scale");
    assert_eq!(r_stale.outcome, Outcome::Ignored(IgnoreReason::Stale));
    assert_eq!(reg.get_order(k1).expect("v").acct_qty_scale, 0);

    // Equal value 10.0 written as Qty(100, 1) must NOT be Stale.
    let mut snap_eq = reg.export_order(k1).expect("export k1");
    snap_eq.cum_qty = qty(100, 1);
    let r_eq = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(k1),
                cl_ord_id: Some(cid("FINE-1")),
                venue_order_id: Some(vid("VF-1")),
                snapshot: snap_eq,
                authoritative: false,
                cutover_proven: false,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(5),
            },
            &mut out,
        )
        .expect("equal finer scale");
    assert_eq!(r_eq.outcome, Outcome::Applied);
    assert_eq!(r_eq.outputs_written, 0);

    // Closing snapshot with cum_qty = 40.0 written as Qty(400, 1):
    // exactly representable at scale 0, so it applies without widening acct_qty_scale.
    let mut snap_close = reg.export_order(k1).expect("export k1");
    snap_close.closure = ClosureState::Canceled;
    snap_close.cum_qty = qty(400, 1);
    snap_close.leaves_qty = Some(qty(0, 1));
    let r_close = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(k1),
                cl_ord_id: Some(cid("FINE-1")),
                venue_order_id: Some(vid("VF-1")),
                snapshot: snap_close,
                authoritative: false,
                cutover_proven: false,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(6),
            },
            &mut out,
        )
        .expect("closing finer scale");
    assert_eq!(r_close.outcome, Outcome::Applied);
    let emitted: Vec<ClientOutput> = out[..r_close.outputs_written]
        .iter()
        .flatten()
        .copied()
        .collect();
    assert_eq!(emitted.len(), 3, "got {emitted:?}");
    assert!(emitted.iter().any(|o| matches!(
        o,
        ClientOutput::Gap { missing_qty, .. } if *missing_qty == qty(30, 0)
    )));
    assert!(emitted.iter().any(|o| matches!(
        o,
        ClientOutput::AllOrNonePartialClosure {
            cum_qty,
            order_qty,
            ..
        } if *cum_qty == qty(40, 0) && *order_qty == qty(100, 0)
    )));
    assert_eq!(reg.get_order(k1).expect("v1").acct_qty_scale, 0);

    // No fills, Canceled snapshot with cum_qty = 40.5 (Qty(405, 1)).
    let k2 = submit_and_ack(
        &mut reg,
        "FINE-2",
        "VF-2",
        100,
        ExecInstFlags::from_bits(ExecInstFlags::ALL_OR_NONE),
    );
    let mut snap_frac = reg.export_order(k2).expect("export k2");
    snap_frac.closure = ClosureState::Canceled;
    snap_frac.cum_qty = qty(405, 1);
    snap_frac.leaves_qty = Some(qty(0, 1));
    let r_frac = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(k2),
                cl_ord_id: Some(cid("FINE-2")),
                venue_order_id: Some(vid("VF-2")),
                snapshot: snap_frac,
                authoritative: false,
                cutover_proven: false,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(7),
            },
            &mut out,
        )
        .expect("fractional finer scale");
    assert_eq!(r_frac.outcome, Outcome::Applied);
    let emitted2: Vec<ClientOutput> = out[..r_frac.outputs_written]
        .iter()
        .flatten()
        .copied()
        .collect();
    assert_eq!(emitted2.len(), 3, "got {emitted2:?}");
    assert!(emitted2.iter().any(|o| matches!(
        o,
        ClientOutput::Gap { missing_qty, .. } if *missing_qty == qty(405, 1)
    )));
    assert!(emitted2.iter().any(|o| matches!(
        o,
        ClientOutput::AllOrNonePartialClosure {
            cum_qty,
            order_qty,
            ..
        } if *cum_qty == qty(405, 1) && *order_qty == qty(1000, 1)
    )));
    assert_eq!(reg.get_order(k2).expect("v2").cum_reported, qty(405, 1));

    reg.check_invariants().expect("invariants");
}

#[test]
fn issue_132_item3_unwidenable_cum_qty_emits_numeric_overflow() {
    let cfg = RegistryConfig::for_orders(4, [5; 16]);
    let mut reg = ClientRegistry::try_new(cfg).expect("reg");
    let mut out = [None; MAX_OUTPUTS_PER_CALL];

    // Non-regressed finer-scale cum_qty that genuinely requires widening (scale 9)
    // where widening order_qty (10_000_000_000 * 10^9) overflows i64.
    let key = submit_and_ack(
        &mut reg,
        "OVF-1",
        "VO-1",
        10_000_000_000,
        ExecInstFlags::NONE,
    );
    apply_fill(
        &mut reg,
        key,
        "OVF-1",
        "VO-1",
        "EO-1",
        nz_qty(10_000_000, 0),
        px(100, 2),
        Some(qty(10_000_000, 0)),
        3,
    );

    let mut snap = reg.export_order(key).expect("export");
    snap.closure = ClosureState::Canceled;
    snap.cum_qty = qty(10_000_000_000_000_001, 9);

    let res = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("OVF-1")),
                venue_order_id: Some(vid("VO-1")),
                snapshot: snap,
                authoritative: false,
                cutover_proven: false,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(4),
            },
            &mut out,
        )
        .expect("overflow handled");
    assert_eq!(res.outcome, Outcome::Applied);
    let emitted: Vec<ClientOutput> = out[..res.outputs_written]
        .iter()
        .flatten()
        .copied()
        .collect();
    assert!(
        emitted
            .iter()
            .any(|o| matches!(o, ClientOutput::NumericOverflow { .. })),
        "expected NumericOverflow, got {emitted:?}"
    );
    assert!(emitted.iter().any(|o| matches!(
        o,
        ClientOutput::ReconciliationRequired {
            reason: ReconcileReason::NumericOverflow,
            ..
        }
    )));
    assert!(reg.get_order(key).expect("view").needs_reconciliation);
    assert_eq!(
        reg.get_order(key).expect("view").closure,
        ClosureState::Open
    );

    reg.check_invariants().expect("invariants");
}

// ============================================================================
// Item 4: export_order returns avg_px: None when average price overflows i64
// ============================================================================

#[test]
fn issue_132_item4_export_order_succeeds_with_none_when_avg_px_overflows_i64() {
    for fine_first in [false, true] {
        let cfg = RegistryConfig::for_orders(4, [6; 16]);
        let mut reg = ClientRegistry::try_new(cfg).expect("reg");
        let mut out = [None; MAX_OUTPUTS_PER_CALL];

        let r = reg
            .apply(
                ClientInput::SendNew {
                    cl_ord_id: cid("AVG-1"),
                    instrument_id: inst("BTC"),
                    side: Side::Buy,
                    ord_type: OrdType::Limit,
                    tif: TimeInForce::Gtc,
                    exec_inst: ExecInstFlags::NONE,
                    term_price_scale: 0,
                    term_qty_scale: 0,
                    qty: nz_qty(20, 0),
                    limit_px: Some(px(10_000_000, 0)),
                    stop_px: None,
                    display_qty: None,
                    min_qty: None,
                    price_spec: PriceSpec::None,
                    expire_at: None,
                    user_data: UserData(0),
                    ts: Timestamp(1),
                },
                &mut out,
            )
            .expect("send new");
        let key = r.key.expect("key");

        let mut prices: Vec<Price> = Vec::with_capacity(16);
        if fine_first {
            prices.push(px(1, 12));
            for _ in 0..15 {
                prices.push(px(10_000_000, 0));
            }
        } else {
            for _ in 0..15 {
                prices.push(px(10_000_000, 0));
            }
            prices.push(px(1, 12));
        }

        for (i, fill_px) in prices.into_iter().enumerate() {
            let eid_str = format!("EF-{i}");
            apply_fill(
                &mut reg,
                key,
                "AVG-1",
                "VA-1",
                &eid_str,
                nz_qty(1, 0),
                fill_px,
                Some(qty((i + 1) as i64, 0)),
                (i + 2) as u64,
            );
        }

        let view = reg.get_order(key).expect("view");
        assert!(!view.needs_reconciliation);
        assert_eq!(view.avg_px, None);

        let exported = reg
            .export_order(key)
            .expect("export_order must succeed with avg_px: None");
        assert_eq!(exported.avg_px, None);
        assert_eq!(exported.cum_qty, qty(16, 0));

        // Verify the exported snapshot can be adopted cleanly in a fresh registry.
        let mut dst = ClientRegistry::try_new(cfg).expect("dst");
        let adopt = dst
            .apply(
                ClientInput::AdoptOrder {
                    cl_ord_id: Some(cid("AVG-1")),
                    venue_order_id: Some(vid("VA-1")),
                    instrument_id: inst("BTC"),
                    snapshot: exported,
                    user_data: UserData(0),
                    ts: Timestamp(100),
                },
                &mut out,
            )
            .expect("adopt exported");
        assert_eq!(adopt.outcome, Outcome::Applied);

        reg.check_invariants().expect("src invariants");
        dst.check_invariants().expect("dst invariants");
    }
}
