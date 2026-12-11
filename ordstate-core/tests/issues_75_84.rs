//! Regression tests for GitHub issues #75, #79, #80, #81, #82, #83, and #84.

#![cfg(all(feature = "venue", feature = "client"))]

use ordstate_core::prelude::*;
use ordstate_core::types::fixed::RawNotional;
use ordstate_core::types::modifiers::{PegRefPrice, PegSpec, TrailOffset, TrailSpec};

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

fn nz_qty(m: i64, s: u8) -> NonZeroQty {
    NonZeroQty::try_new(m, s).expect("valid nz_qty")
}

fn px(m: i64, s: u8) -> Price {
    Price::try_new(m, s).expect("valid price")
}

fn send_new_limit(
    reg: &mut ClientRegistry,
    cl: &str,
    q: i64,
    p: i64,
    tif: TimeInForce,
    expire_at: Option<Timestamp>,
    ts: u64,
) -> OrderKey {
    let mut out = [None; MAX_OUTPUTS_PER_CALL];
    let res = reg
        .apply(
            ClientInput::SendNew {
                cl_ord_id: cid(cl),
                instrument_id: inst("AAPL"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif,
                exec_inst: ExecInstFlags::NONE,
                term_price_scale: 0,
                term_qty_scale: 0,
                qty: nz_qty(q, 0),
                limit_px: Some(px(p, 0)),
                stop_px: None,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                expire_at,
                user_data: UserData(0),
                ts: Timestamp(ts),
            },
            &mut out,
        )
        .expect("SendNew should succeed");
    assert_eq!(res.outcome, Outcome::Applied);
    res.key.expect("order key")
}

// ============================================================================
// Issue #75: OnReplaced carrying both old and new venue_order_id
// ============================================================================

#[test]
fn issue_75_repro1_replaced_keeps_new_venue_id_pinned_and_applies_fill() {
    let cfg = RegistryConfig::for_orders(2, [0x75; 16]);
    let mut reg = ClientRegistry::try_new(cfg).expect("client registry");
    let mut out = [None; MAX_OUTPUTS_PER_CALL];

    // 1. SendNew A0 (buy 100 @ 100); OnAckNew with venue_order_id = V-OLD.
    let key = send_new_limit(&mut reg, "A0", 100, 100, TimeInForce::Gtc, None, 1);
    let r = reg
        .apply(
            ClientInput::OnAckNew {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("A0")),
                venue_order_id: Some(vid("V-OLD")),
                obs_boundary: None,
                ts: Timestamp(2),
            },
            &mut out,
        )
        .expect("OnAckNew");
    assert_eq!(r.outcome, Outcome::Applied);

    // 2. SendReplace A1; OnReplaced carrying venue_order_id = V-OLD and new_venue_order_id = V-NEW.
    let _ = reg
        .apply(
            ClientInput::SendReplace {
                req_cl_ord_id: cid("A1"),
                target: OrderRef::Key(key),
                new_qty: nz_qty(100, 0),
                new_limit_px: FieldUpdate::Keep,
                new_stop_px: FieldUpdate::Keep,
                new_display_qty: FieldUpdate::Keep,
                new_min_qty: FieldUpdate::Keep,
                new_price_spec: FieldUpdate::Keep,
                new_expire_at: FieldUpdate::Keep,
                ts: Timestamp(3),
            },
            &mut out,
        )
        .expect("SendReplace A1");

    let r = reg
        .apply(
            ClientInput::OnReplaced {
                target: OrderRef::Key(key),
                req_cl_ord_id: Some(cid("A1")),
                unsolicited: false,
                cl_ord_id: None,
                venue_order_id: Some(vid("V-OLD")),
                new_venue_order_id: Some(vid("V-NEW")),
                new_qty: nz_qty(100, 0),
                new_limit_px: FieldUpdate::Keep,
                new_stop_px: FieldUpdate::Keep,
                new_display_qty: FieldUpdate::Keep,
                new_min_qty: FieldUpdate::Keep,
                new_price_spec: FieldUpdate::Keep,
                new_expire_at: FieldUpdate::Keep,
                resets_cum_baseline: false,
                obs_boundary: None,
                ts: Timestamp(4),
            },
            &mut out,
        )
        .expect("OnReplaced A1");
    assert_eq!(r.outcome, Outcome::Applied);
    assert_eq!(reg.get_venue_order_id(key), Ok(Some(vid("V-NEW"))));
    assert_eq!(reg.resolve_venue_order_id(&vid("V-NEW")), Some(key));
    reg.check_invariants().expect("invariants after step 2");

    // 3. For A2..=A6: SendReplace by key, then OnReplaced targeted by VenueOrderId(V-NEW).
    for i in 2..=6 {
        let req = format!("A{i}");
        let _ = reg
            .apply(
                ClientInput::SendReplace {
                    req_cl_ord_id: cid(&req),
                    target: OrderRef::Key(key),
                    new_qty: nz_qty(100, 0),
                    new_limit_px: FieldUpdate::Keep,
                    new_stop_px: FieldUpdate::Keep,
                    new_display_qty: FieldUpdate::Keep,
                    new_min_qty: FieldUpdate::Keep,
                    new_price_spec: FieldUpdate::Keep,
                    new_expire_at: FieldUpdate::Keep,
                    ts: Timestamp(10 + i as u64 * 2),
                },
                &mut out,
            )
            .expect("SendReplace");
        let r = reg
            .apply(
                ClientInput::OnReplaced {
                    target: OrderRef::VenueOrderId(vid("V-NEW")),
                    req_cl_ord_id: Some(cid(&req)),
                    unsolicited: false,
                    cl_ord_id: None,
                    venue_order_id: Some(vid("V-NEW")),
                    new_venue_order_id: None,
                    new_qty: nz_qty(100, 0),
                    new_limit_px: FieldUpdate::Keep,
                    new_stop_px: FieldUpdate::Keep,
                    new_display_qty: FieldUpdate::Keep,
                    new_min_qty: FieldUpdate::Keep,
                    new_price_spec: FieldUpdate::Keep,
                    new_expire_at: FieldUpdate::Keep,
                    resets_cum_baseline: false,
                    obs_boundary: None,
                    ts: Timestamp(11 + i as u64 * 2),
                },
                &mut out,
            )
            .expect("OnReplaced");
        assert_eq!(r.outcome, Outcome::Applied, "replace #{i} must apply");
        assert_eq!(
            reg.resolve_venue_order_id(&vid("V-NEW")),
            Some(key),
            "V-NEW must remain pinned after replace #{i}"
        );
        reg.check_invariants().expect("invariants after replace");
    }

    // 4. OnExecution targeted by VenueOrderId(V-NEW) must apply!
    let r = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::VenueOrderId(vid("V-NEW")),
                exec_id: eid("E1"),
                cl_ord_id: None,
                venue_order_id: Some(vid("V-NEW")),
                last_qty: nz_qty(10, 0),
                last_px: px(100, 0),
                reported_cum: None,
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                obs_boundary: None,
                freshness_proven: false,
                ts: Timestamp(50),
            },
            &mut out,
        )
        .expect("OnExecution");
    assert_eq!(r.outcome, Outcome::Applied);
    let view = reg.get_order(key).expect("order view");
    assert_eq!(view.cum_executed.mantissa(), 10);
    reg.check_invariants().expect("invariants after fill");
}

#[test]
fn issue_75_repro2_preflight_matches_commit_under_tight_alias_capacity() {
    let mut cfg = RegistryConfig::for_orders(1, [0x75; 16]);
    cfg.max_aliases = 4;
    cfg.max_aliases_per_order = 4;
    let mut reg = ClientRegistry::try_new(cfg).expect("client registry");
    let mut out = [None; MAX_OUTPUTS_PER_CALL];

    // 1. SendNew A0; ack V0.
    let key = send_new_limit(&mut reg, "A0", 100, 100, TimeInForce::Gtc, None, 1);
    let _ = reg
        .apply(
            ClientInput::OnAckNew {
                target: OrderRef::Key(key),
                cl_ord_id: None,
                venue_order_id: Some(vid("V0")),
                obs_boundary: None,
                ts: Timestamp(2),
            },
            &mut out,
        )
        .expect("ack");

    // 2. Unsolicited OnReplaced with new_venue_order_id = V1.
    let _ = reg
        .apply(
            ClientInput::OnReplaced {
                target: OrderRef::Key(key),
                req_cl_ord_id: None,
                unsolicited: true,
                cl_ord_id: None,
                venue_order_id: None,
                new_venue_order_id: Some(vid("V1")),
                new_qty: nz_qty(100, 0),
                new_limit_px: FieldUpdate::Keep,
                new_stop_px: FieldUpdate::Keep,
                new_display_qty: FieldUpdate::Keep,
                new_min_qty: FieldUpdate::Keep,
                new_price_spec: FieldUpdate::Keep,
                new_expire_at: FieldUpdate::Keep,
                resets_cum_baseline: false,
                obs_boundary: None,
                ts: Timestamp(3),
            },
            &mut out,
        )
        .expect("unsolicited replace V1");

    // 3. Three OnExecution carrying cl_ord_id X1, X2, X3.
    for (i, x) in ["X1", "X2", "X3"].iter().enumerate() {
        let _ = reg
            .apply(
                ClientInput::OnExecution {
                    target: OrderRef::Key(key),
                    exec_id: eid(&format!("EX-{i}")),
                    cl_ord_id: Some(cid(x)),
                    venue_order_id: None,
                    last_qty: nz_qty(1, 0),
                    last_px: px(100, 0),
                    reported_cum: None,
                    reported_leaves: None,
                    reported_avg_px: None,
                    reported_status: None,
                    alias_segment: None,
                    obs_boundary: None,
                    freshness_proven: false,
                    ts: Timestamp(10 + i as u64),
                },
                &mut out,
            )
            .expect("exec");
    }

    // 4. Unsolicited OnReplaced { venue_order_id: V1, new_venue_order_id: V2, cl_ord_id: C-NEW }.
    // Must not panic in debug mode (preflight matches commit) and V2 must stay pinned.
    // Note: cl_table is full (A0, X1, X2, X3 == max_aliases=4), so C-NEW legitimately
    // triggers AliasCapacityExceeded in both preflight and commit without panicking.
    let r = reg
        .apply(
            ClientInput::OnReplaced {
                target: OrderRef::Key(key),
                req_cl_ord_id: None,
                unsolicited: true,
                cl_ord_id: Some(cid("C-NEW")),
                venue_order_id: Some(vid("V1")),
                new_venue_order_id: Some(vid("V2")),
                new_qty: nz_qty(100, 0),
                new_limit_px: FieldUpdate::Keep,
                new_stop_px: FieldUpdate::Keep,
                new_display_qty: FieldUpdate::Keep,
                new_min_qty: FieldUpdate::Keep,
                new_price_spec: FieldUpdate::Keep,
                new_expire_at: FieldUpdate::Keep,
                resets_cum_baseline: false,
                obs_boundary: None,
                ts: Timestamp(20),
            },
            &mut out,
        )
        .expect("unsolicited replace V2");
    assert_eq!(r.outcome, Outcome::Applied);
    assert_eq!(reg.get_venue_order_id(key), Ok(Some(vid("V2"))));
    assert_eq!(reg.resolve_venue_order_id(&vid("V2")), Some(key));
    reg.check_invariants().expect("invariants");
}

// ============================================================================
// Issue #79: Retired alias removal must check owner and deduplicate ring
// ============================================================================

#[test]
fn issue_79_repro1_purge_does_not_unbind_reused_cl_ord_id_of_live_order() {
    let cfg = RegistryConfig::for_orders(4, [0x79; 16]);
    let mut reg = ClientRegistry::try_new(cfg).expect("client registry");
    let mut out = [None; MAX_OUTPUTS_PER_CALL];

    // 1. SendNew A1 (order A).
    let key_a = send_new_limit(&mut reg, "A1", 8, 100, TimeInForce::Gtc, None, 1);

    // 2. Authoritative OnOrderSnapshot for A with cl_ord_id = X, venue_order_id = V0.
    let snap = reg.export_order(key_a).expect("export A");
    let mut snap_open = snap;
    snap_open.ack = AckState::Acknowledged;
    let _ = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(key_a),
                cl_ord_id: Some(cid("X")),
                venue_order_id: Some(vid("V0")),
                snapshot: snap_open,
                authoritative: true,
                cutover_proven: true,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(2),
            },
            &mut out,
        )
        .expect("snapshot A");

    // 3. Unsolicited OnReplaced for A rotating aliases until X is evicted from A's retired ring.
    for i in 1..=6 {
        let _ = reg
            .apply(
                ClientInput::OnReplaced {
                    target: OrderRef::Key(key_a),
                    req_cl_ord_id: Some(cid(&format!("R{i}"))),
                    unsolicited: true,
                    cl_ord_id: None,
                    venue_order_id: Some(vid(&format!("V{i}"))),
                    new_venue_order_id: Some(vid(&format!("VN{i}"))),
                    new_qty: nz_qty(8, 0),
                    new_limit_px: FieldUpdate::Keep,
                    new_stop_px: FieldUpdate::Keep,
                    new_display_qty: FieldUpdate::Keep,
                    new_min_qty: FieldUpdate::Keep,
                    new_price_spec: FieldUpdate::Keep,
                    new_expire_at: FieldUpdate::Keep,
                    resets_cum_baseline: false,
                    obs_boundary: None,
                    ts: Timestamp(10 + i as u64),
                },
                &mut out,
            )
            .expect("replace A");
    }
    assert_eq!(reg.resolve_cl_ord_id(&cid("X")), None);

    // 4. Fill A (8 lots).
    let _ = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(key_a),
                exec_id: eid("FA1"),
                cl_ord_id: None,
                venue_order_id: None,
                last_qty: nz_qty(8, 0),
                last_px: px(100, 0),
                reported_cum: None,
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                obs_boundary: None,
                freshness_proven: true,
                ts: Timestamp(20),
            },
            &mut out,
        )
        .expect("fill A");

    // 5. SendNew X (order B).
    let key_b = send_new_limit(&mut reg, "X", 10, 100, TimeInForce::Gtc, None, 21);
    assert_eq!(reg.resolve_cl_ord_id(&cid("X")), Some(key_b));

    // 6. ClientPurge(A) must NOT unbind X from order B.
    let r = reg
        .apply(
            ClientInput::ClientPurge {
                key: key_a,
                confirm_discard_history: true,
                ts: Timestamp(22),
            },
            &mut out,
        )
        .expect("purge A");
    assert_eq!(r.outcome, Outcome::Applied);
    assert_eq!(reg.resolve_cl_ord_id(&cid("X")), Some(key_b));
    reg.check_invariants().expect("invariants after purge A");

    // Ack for B addressed by ClOrdId(X) must apply.
    let r = reg
        .apply(
            ClientInput::OnAckNew {
                target: OrderRef::ClOrdId(cid("X")),
                cl_ord_id: None,
                venue_order_id: Some(vid("VB1")),
                obs_boundary: None,
                ts: Timestamp(23),
            },
            &mut out,
        )
        .expect("ack B");
    assert_eq!(r.outcome, Outcome::Applied);
}

#[test]
fn issue_79_repro2_ring_eviction_does_not_unbind_reused_cl_ord_id_of_live_order() {
    let cfg = RegistryConfig::for_orders(2, [0x79; 16]);
    let mut reg = ClientRegistry::try_new(cfg).expect("client registry");
    let mut out = [None; MAX_OUTPUTS_PER_CALL];

    // 1. SendNew A0 (order A); ack.
    let key_a = send_new_limit(&mut reg, "A0", 10, 100, TimeInForce::Gtc, None, 1);
    let _ = reg
        .apply(
            ClientInput::OnAckNew {
                target: OrderRef::Key(key_a),
                cl_ord_id: None,
                venue_order_id: Some(vid("VA")),
                obs_boundary: None,
                ts: Timestamp(2),
            },
            &mut out,
        )
        .expect("ack A");

    // 2. Unsolicited OnReplaced on A with A1, A0, A2, A3, A4, A4B in turn (with deduplication
    //    in the retired ring, A0 is only stored once and is evicted on A4B).
    for (i, req) in ["A1", "A0", "A2", "A3", "A4", "A4B"].iter().enumerate() {
        let _ = reg
            .apply(
                ClientInput::OnReplaced {
                    target: OrderRef::Key(key_a),
                    req_cl_ord_id: Some(cid(req)),
                    unsolicited: true,
                    cl_ord_id: None,
                    venue_order_id: None,
                    new_venue_order_id: None,
                    new_qty: nz_qty(10, 0),
                    new_limit_px: FieldUpdate::Keep,
                    new_stop_px: FieldUpdate::Keep,
                    new_display_qty: FieldUpdate::Keep,
                    new_min_qty: FieldUpdate::Keep,
                    new_price_spec: FieldUpdate::Keep,
                    new_expire_at: FieldUpdate::Keep,
                    resets_cum_baseline: false,
                    obs_boundary: None,
                    ts: Timestamp(10 + i as u64),
                },
                &mut out,
            )
            .expect("replace A");
    }
    assert_eq!(reg.resolve_cl_ord_id(&cid("A0")), None);

    // 3. SendNew A0 (order B); ack.
    let key_b = send_new_limit(&mut reg, "A0", 10, 100, TimeInForce::Gtc, None, 20);
    let _ = reg
        .apply(
            ClientInput::OnAckNew {
                target: OrderRef::Key(key_b),
                cl_ord_id: None,
                venue_order_id: Some(vid("VB")),
                obs_boundary: None,
                ts: Timestamp(21),
            },
            &mut out,
        )
        .expect("ack B");
    assert_eq!(reg.resolve_cl_ord_id(&cid("A0")), Some(key_b));

    // 4. Unsolicited OnReplaced on A with A5, then A6.
    for (i, req) in ["A5", "A6"].iter().enumerate() {
        let _ = reg
            .apply(
                ClientInput::OnReplaced {
                    target: OrderRef::Key(key_a),
                    req_cl_ord_id: Some(cid(req)),
                    unsolicited: true,
                    cl_ord_id: None,
                    venue_order_id: None,
                    new_venue_order_id: None,
                    new_qty: nz_qty(10, 0),
                    new_limit_px: FieldUpdate::Keep,
                    new_stop_px: FieldUpdate::Keep,
                    new_display_qty: FieldUpdate::Keep,
                    new_min_qty: FieldUpdate::Keep,
                    new_price_spec: FieldUpdate::Keep,
                    new_expire_at: FieldUpdate::Keep,
                    resets_cum_baseline: false,
                    obs_boundary: None,
                    ts: Timestamp(30 + i as u64),
                },
                &mut out,
            )
            .expect("replace A");
        assert_eq!(
            reg.resolve_cl_ord_id(&cid("A0")),
            Some(key_b),
            "order B's active ClOrdId A0 must remain bound after A rotates to {req}"
        );
    }

    reg.check_invariants().expect("invariants");

    // Fill for B targeted by its active ClOrdId A0 must apply.
    let r = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::ClOrdId(cid("A0")),
                exec_id: eid("FB1"),
                cl_ord_id: None,
                venue_order_id: None,
                last_qty: nz_qty(5, 0),
                last_px: px(100, 0),
                reported_cum: None,
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                obs_boundary: None,
                freshness_proven: false,
                ts: Timestamp(40),
            },
            &mut out,
        )
        .expect("fill B");
    assert_eq!(r.outcome, Outcome::Applied);
    assert_eq!(
        reg.get_order(key_b)
            .expect("view B")
            .cum_executed
            .mantissa(),
        5
    );
}

// ============================================================================
// Issue #80: OnReplaced NumericOverflow retires pending_replace alias cleanly
// ============================================================================

#[test]
fn issue_80_replaced_numeric_overflow_retires_pending_replace_alias() {
    let cfg = RegistryConfig::for_orders(2, [0x80; 16]);
    let mut reg = ClientRegistry::try_new(cfg).expect("client registry");
    let mut out = [None; MAX_OUTPUTS_PER_CALL];

    // 1. SendNew A0: qty 100_000_000_000 @ 1; ack.
    let key = send_new_limit(
        &mut reg,
        "A0",
        100_000_000_000,
        1,
        TimeInForce::Gtc,
        None,
        1,
    );
    let _ = reg
        .apply(
            ClientInput::OnAckNew {
                target: OrderRef::Key(key),
                cl_ord_id: None,
                venue_order_id: Some(vid("V0")),
                obs_boundary: None,
                ts: Timestamp(2),
            },
            &mut out,
        )
        .expect("ack");

    // 2. SendReplace A1 (same qty).
    let _ = reg
        .apply(
            ClientInput::SendReplace {
                req_cl_ord_id: cid("A1"),
                target: OrderRef::Key(key),
                new_qty: nz_qty(100_000_000_000, 0),
                new_limit_px: FieldUpdate::Keep,
                new_stop_px: FieldUpdate::Keep,
                new_display_qty: FieldUpdate::Keep,
                new_min_qty: FieldUpdate::Keep,
                new_price_spec: FieldUpdate::Keep,
                new_expire_at: FieldUpdate::Keep,
                ts: Timestamp(3),
            },
            &mut out,
        )
        .expect("SendReplace A1");

    // 3. OnReplaced with new_display_qty at scale 8 -> widening order_qty overflows i64.
    let r = reg
        .apply(
            ClientInput::OnReplaced {
                target: OrderRef::Key(key),
                req_cl_ord_id: Some(cid("A1")),
                unsolicited: false,
                cl_ord_id: None,
                venue_order_id: None,
                new_venue_order_id: None,
                new_qty: nz_qty(100_000_000_000, 0),
                new_limit_px: FieldUpdate::Keep,
                new_stop_px: FieldUpdate::Keep,
                new_display_qty: FieldUpdate::Set(nz_qty(1, 8)),
                new_min_qty: FieldUpdate::Keep,
                new_price_spec: FieldUpdate::Keep,
                new_expire_at: FieldUpdate::Keep,
                resets_cum_baseline: false,
                obs_boundary: None,
                ts: Timestamp(4),
            },
            &mut out,
        )
        .expect("OnReplaced overflow");
    assert_eq!(r.outcome, Outcome::Applied);
    assert!(
        out[..r.outputs_written]
            .iter()
            .flatten()
            .any(|o| matches!(o, ClientOutput::NumericOverflow { .. }))
    );

    // 4. Authoritative snapshot clears needs_reconciliation.
    let snap = reg.export_order(key).expect("export");
    let _ = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(key),
                cl_ord_id: None,
                venue_order_id: None,
                snapshot: snap,
                authoritative: true,
                cutover_proven: true,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: Some(cid("A1")),
                ts: Timestamp(5),
            },
            &mut out,
        )
        .expect("snapshot");

    // 5. OnCanceled; ClientPurge.
    let _ = reg
        .apply(
            ClientInput::OnCanceled {
                target: OrderRef::Key(key),
                cl_ord_id: None,
                venue_order_id: None,
                reported_cum: None,
                reported_leaves: None,
                reported_avg_px: None,
                obs_boundary: None,
                ts: Timestamp(6),
            },
            &mut out,
        )
        .expect("cancel");
    let _ = reg
        .apply(
            ClientInput::ClientPurge {
                key,
                confirm_discard_history: true,
                ts: Timestamp(7),
            },
            &mut out,
        )
        .expect("purge");

    reg.check_invariants().expect("invariants after purge");
    assert_eq!(reg.resolve_cl_ord_id(&cid("A1")), None);

    // 6. SendNew reusing A1 on empty registry must succeed.
    let key2 = send_new_limit(&mut reg, "A1", 10, 100, TimeInForce::Gtc, None, 8);
    assert_eq!(reg.resolve_cl_ord_id(&cid("A1")), Some(key2));
}

// ============================================================================
// Issue #81: Two fills at very different price scales; invariants & bust/correct
// ============================================================================

#[test]
fn issue_81_wide_price_scale_fills_keep_invariants_and_allow_bust_and_correct() {
    let cfg = RegistryConfig::for_orders(2, [0x81; 16]);
    let mut reg = ClientRegistry::try_new(cfg).expect("client registry");
    let mut out = [None; MAX_OUTPUTS_PER_CALL];

    // 1. SendNew buy 100 @ 10_000_000 (scale 0); ack.
    let key = send_new_limit(&mut reg, "A0", 100, 10_000_000, TimeInForce::Gtc, None, 1);
    let _ = reg
        .apply(
            ClientInput::OnAckNew {
                target: OrderRef::Key(key),
                cl_ord_id: None,
                venue_order_id: Some(vid("V0")),
                obs_boundary: None,
                ts: Timestamp(2),
            },
            &mut out,
        )
        .expect("ack");

    // 2. OnExecution E1: qty 1, price (10_000_000, scale 0).
    let _ = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(key),
                exec_id: eid("E1"),
                cl_ord_id: None,
                venue_order_id: None,
                last_qty: nz_qty(1, 0),
                last_px: px(10_000_000, 0),
                reported_cum: None,
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                obs_boundary: None,
                freshness_proven: false,
                ts: Timestamp(3),
            },
            &mut out,
        )
        .expect("exec E1");

    // 3. OnExecution E2: qty 1, price (1, scale 12).
    let _ = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(key),
                exec_id: eid("E2"),
                cl_ord_id: None,
                venue_order_id: None,
                last_qty: nz_qty(1, 0),
                last_px: px(1, 12),
                reported_cum: None,
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                obs_boundary: None,
                freshness_proven: false,
                ts: Timestamp(4),
            },
            &mut out,
        )
        .expect("exec E2");

    // Invariants must pass without widen_price overflow!
    reg.check_invariants()
        .expect("invariants must pass after E2");

    // 4. OnTradeCancel with exec_ref_id = E1 must succeed!
    let r = reg
        .apply(
            ClientInput::OnTradeCancel {
                target: OrderRef::Key(key),
                exec_id: eid("BUST-E1"),
                exec_ref_id: eid("E1"),
                cl_ord_id: None,
                venue_order_id: None,
                rev_num: None,
                reported_cum: None,
                reported_leaves: None,
                reported_status: None,
                obs_boundary: None,
                freshness_proven: false,
                predecessor_proven: false,
                ts: Timestamp(5),
            },
            &mut out,
        )
        .expect("bust E1 must succeed");
    assert_eq!(r.outcome, Outcome::Applied);
    assert_eq!(reg.get_order(key).expect("view").cum_executed.mantissa(), 1);
    reg.check_invariants()
        .expect("invariants must pass after bust");

    // Also verify OnTradeCorrect on a scale-0 execution after a scale-12 fill.
    let key2 = send_new_limit(&mut reg, "B0", 100, 10_000_000, TimeInForce::Gtc, None, 10);
    let _ = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(key2),
                exec_id: eid("BE1"),
                cl_ord_id: None,
                venue_order_id: None,
                last_qty: nz_qty(1, 0),
                last_px: px(10_000_000, 0),
                reported_cum: None,
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                obs_boundary: None,
                freshness_proven: false,
                ts: Timestamp(11),
            },
            &mut out,
        )
        .expect("BE1");
    let _ = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(key2),
                exec_id: eid("BE2"),
                cl_ord_id: None,
                venue_order_id: None,
                last_qty: nz_qty(1, 0),
                last_px: px(1, 12),
                reported_cum: None,
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                obs_boundary: None,
                freshness_proven: false,
                ts: Timestamp(12),
            },
            &mut out,
        )
        .expect("BE2");
    let r = reg
        .apply(
            ClientInput::OnTradeCorrect {
                target: OrderRef::Key(key2),
                exec_id: eid("CORR-BE1"),
                exec_ref_id: eid("BE1"),
                cl_ord_id: None,
                venue_order_id: None,
                rev_num: None,
                new_qty: nz_qty(2, 0),
                new_px: px(5_000_000, 0),
                reported_cum: None,
                reported_leaves: None,
                reported_status: None,
                obs_boundary: None,
                freshness_proven: false,
                predecessor_proven: false,
                ts: Timestamp(13),
            },
            &mut out,
        )
        .expect("correct BE1 must succeed");
    assert_eq!(r.outcome, Outcome::Applied);
    assert_eq!(
        reg.get_order(key2).expect("view2").cum_executed.mantissa(),
        3
    );
    reg.check_invariants()
        .expect("invariants must pass after correct");
}

// ============================================================================
// Issue #82: Non-authoritative OnOrderSnapshot closing an order emits outputs
// ============================================================================

#[test]
fn issue_82_non_authoritative_snapshot_close_emits_order_closed_cancel_timer_and_retires_pending() {
    let cfg = RegistryConfig::for_orders(2, [0x82; 16]);
    let mut reg = ClientRegistry::try_new(cfg).expect("client registry");
    let mut out = [None; MAX_OUTPUTS_PER_CALL];

    // 1. SendNew A0, DAY, expire_at = 1000; ack.
    let key = send_new_limit(
        &mut reg,
        "A0",
        100,
        100,
        TimeInForce::Day,
        Some(Timestamp(1_000)),
        1,
    );
    let _ = reg
        .apply(
            ClientInput::OnAckNew {
                target: OrderRef::Key(key),
                cl_ord_id: None,
                venue_order_id: Some(vid("V0")),
                obs_boundary: None,
                ts: Timestamp(2),
            },
            &mut out,
        )
        .expect("ack");

    // 2. SendCancel X1.
    let _ = reg
        .apply(
            ClientInput::SendCancel {
                req_cl_ord_id: cid("X1"),
                target: OrderRef::Key(key),
                ts: Timestamp(3),
            },
            &mut out,
        )
        .expect("SendCancel");
    assert!(reg.get_order(key).expect("view").has_pending_cancel);

    // 3. Non-authoritative OnOrderSnapshot with closure = Canceled.
    let mut snap = reg.export_order(key).expect("export");
    snap.closure = ClosureState::Canceled;
    let r = reg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(key),
                cl_ord_id: None,
                venue_order_id: None,
                snapshot: snap,
                authoritative: false,
                cutover_proven: false,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(4),
            },
            &mut out,
        )
        .expect("non-auth snapshot");
    assert_eq!(r.outcome, Outcome::Applied);
    let emitted: Vec<&ClientOutput> = out[..r.outputs_written].iter().flatten().collect();
    assert!(
        emitted
            .iter()
            .any(|o| matches!(o, ClientOutput::CancelTimer { order_key, .. } if *order_key == key)),
        "expected CancelTimer, got {emitted:?}"
    );
    assert!(
        emitted.iter().any(|o| matches!(
            o,
            ClientOutput::OrderClosed {
                order_key,
                closure: ClosureState::Canceled,
                closure_source: ClosureSource::VenueFact,
            } if *order_key == key
        )),
        "expected OrderClosed(Canceled), got {emitted:?}"
    );
    let view = reg.get_order(key).expect("view");
    assert_eq!(view.closure, ClosureState::Canceled);
    assert!(!view.has_pending_cancel, "pending_cancel must be cleared");
    reg.check_invariants().expect("invariants");

    // 4. Subsequent OnCanceled is cleanly Ignored(Duplicate).
    let r = reg
        .apply(
            ClientInput::OnCanceled {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("X1")),
                venue_order_id: None,
                reported_cum: None,
                reported_leaves: None,
                reported_avg_px: None,
                obs_boundary: None,
                ts: Timestamp(5),
            },
            &mut out,
        )
        .expect("dup cancel");
    assert_eq!(r.outcome, Outcome::Ignored(IgnoreReason::Duplicate));
}

// ============================================================================
// Issue #83: adopt_order includes price_spec offset scales in term_price_scale
// ============================================================================

#[test]
fn issue_83_adopt_order_preserves_price_spec_scale_for_pegged_and_trailing() {
    let cfg = RegistryConfig::for_orders(8, [0x83; 16]);
    let mut src = ClientRegistry::try_new(cfg).expect("src");
    let mut dst = ClientRegistry::try_new(cfg).expect("dst");
    let mut out = [None; MAX_OUTPUTS_PER_CALL];

    // Pegged order with offset -0.01 (scale 2) and no limit_px / stop_px.
    let res = src
        .apply(
            ClientInput::SendNew {
                cl_ord_id: cid("PEG-1"),
                instrument_id: inst("AAPL"),
                side: Side::Buy,
                ord_type: OrdType::Pegged,
                tif: TimeInForce::Gtc,
                exec_inst: ExecInstFlags::NONE,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: nz_qty(50, 0),
                limit_px: None,
                stop_px: None,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::Peg(PegSpec {
                    ref_price: PegRefPrice::Primary,
                    offset: Some(px(-1, 2)),
                }),
                expire_at: None,
                user_data: UserData(0),
                ts: Timestamp(1),
            },
            &mut out,
        )
        .expect("SendNew pegged");
    let k = res.key.expect("key");
    let _ = src
        .apply(
            ClientInput::OnAckNew {
                target: OrderRef::Key(k),
                cl_ord_id: None,
                venue_order_id: Some(vid("V1")),
                obs_boundary: None,
                ts: Timestamp(2),
            },
            &mut out,
        )
        .expect("ack");

    let snap = src.export_order(k).expect("export");
    let adopt_res = dst
        .apply(
            ClientInput::AdoptOrder {
                cl_ord_id: Some(cid("PEG-1")),
                venue_order_id: Some(vid("V1")),
                instrument_id: inst("AAPL"),
                snapshot: snap,
                user_data: UserData(0),
                ts: Timestamp(3),
            },
            &mut out,
        )
        .expect("adopt pegged");
    assert_eq!(adopt_res.outcome, Outcome::Applied);
    assert!(
        !out[..adopt_res.outputs_written]
            .iter()
            .flatten()
            .any(|o| matches!(o, ClientOutput::InvalidTermsForOrdType { .. })),
        "adopt must not emit spurious InvalidTermsForOrdType"
    );
    let dst_key = adopt_res.key.expect("dst key");

    // Replacing with a scale-2 limit_px cap must succeed!
    let rep_res = dst
        .apply(
            ClientInput::SendReplace {
                req_cl_ord_id: cid("PEG-2"),
                target: OrderRef::Key(dst_key),
                new_qty: nz_qty(50, 0),
                new_limit_px: FieldUpdate::Set(px(10_125, 2)),
                new_stop_px: FieldUpdate::Keep,
                new_display_qty: FieldUpdate::Keep,
                new_min_qty: FieldUpdate::Keep,
                new_price_spec: FieldUpdate::Keep,
                new_expire_at: FieldUpdate::Keep,
                ts: Timestamp(4),
            },
            &mut out,
        )
        .expect("SendReplace on adopted pegged order must succeed");
    assert_eq!(rep_res.outcome, Outcome::Applied);

    // Also test TrailingStop with Absolute offset at scale 2.
    let ts_res = src
        .apply(
            ClientInput::SendNew {
                cl_ord_id: cid("TRL-1"),
                instrument_id: inst("AAPL"),
                side: Side::Sell,
                ord_type: OrdType::TrailingStop,
                tif: TimeInForce::Gtc,
                exec_inst: ExecInstFlags::NONE,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: nz_qty(20, 0),
                limit_px: None,
                stop_px: None,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::Trail(TrailSpec {
                    offset: TrailOffset::Absolute(px(50, 2)),
                    limit_offset: None,
                }),
                expire_at: None,
                user_data: UserData(0),
                ts: Timestamp(10),
            },
            &mut out,
        )
        .expect("SendNew trailing");
    let tk = ts_res.key.expect("tk");
    let tsnap = src.export_order(tk).expect("export trailing");
    let tadopt = dst
        .apply(
            ClientInput::AdoptOrder {
                cl_ord_id: Some(cid("TRL-1")),
                venue_order_id: None,
                instrument_id: inst("AAPL"),
                snapshot: tsnap,
                user_data: UserData(0),
                ts: Timestamp(11),
            },
            &mut out,
        )
        .expect("adopt trailing");
    assert!(
        !out[..tadopt.outputs_written]
            .iter()
            .flatten()
            .any(|o| matches!(o, ClientOutput::InvalidTermsForOrdType { .. })),
        "adopt trailing must not emit spurious InvalidTermsForOrdType"
    );
}

// ============================================================================
// Issue #84: Unvalidated host input (VenueImportOrder notional & huge config)
// ============================================================================

#[test]
fn issue_84_venue_import_rejects_invalid_notional() {
    let cfg = RegistryConfig::for_orders(4, [0x84; 16]);
    let mut venue = VenueRegistry::try_new(cfg).expect("venue");
    let mut out = [None; MAX_OUTPUTS_PER_CALL];

    let base_snap = |cl: &str, cum: i64, notional: i128| VenueOrderSnapshot {
        active_cl_ord_id: cid(cl),
        active_venue_order_id: Some(vid(&format!("V-{cl}"))),
        instrument_id: inst("AAPL"),
        side: Side::Buy,
        ord_type: OrdType::Limit,
        tif: TimeInForce::Gtc,
        is_triggered: false,
        exec_inst: ExecInstFlags::NONE,
        term_price_scale: 2,
        term_qty_scale: 0,
        order_qty: nz_qty(10, 0),
        limit_px: Some(px(10_000, 2)),
        stop_px: None,
        display_qty: None,
        min_qty: None,
        price_spec: PriceSpec::None,
        expire_at: None,
        deadline_rev: DeadlineRev::INITIAL,
        ack: AckState::Acknowledged,
        closure: ClosureState::Open,
        cum_executed: qty(cum, 0),
        notional: RawNotional(notional),
        last_restate_rev: 0,
        pending_cancel: None,
        pending_replace: None,
        user_data: UserData(0),
    };

    // 1. Huge notional that overflows avg_px (i128::MAX with cum = 1) must be rejected.
    let err = venue
        .apply(
            VenueInput::VenueImportOrder {
                snapshot: base_snap("IMP-MAX", 1, i128::MAX),
                ts: Timestamp(1),
            },
            &mut out,
        )
        .expect_err("i128::MAX notional must be rejected");
    assert!(matches!(err, OrdstateError::Math(_)), "got {err:?}");

    // 2. Huge negative notional that overflows avg_px (i128::MIN with cum = 1) must be rejected.
    //    (Valid negative notionals from credit combos/spreads are permitted per #110.)
    let err = venue
        .apply(
            VenueInput::VenueImportOrder {
                snapshot: base_snap("IMP-MIN", 1, i128::MIN),
                ts: Timestamp(2),
            },
            &mut out,
        )
        .expect_err("i128::MIN notional must be rejected");
    assert!(matches!(err, OrdstateError::Math(_)), "got {err:?}");

    // 3. Non-zero notional with cum_executed == 0 must be rejected.
    let err = venue
        .apply(
            VenueInput::VenueImportOrder {
                snapshot: base_snap("IMP-ZERO", 0, 777),
                ts: Timestamp(3),
            },
            &mut out,
        )
        .expect_err("non-zero notional with cum=0 must be rejected");
    assert!(matches!(err, OrdstateError::Validation(_)), "got {err:?}");

    // 4. Valid import still works.
    let ok = venue
        .apply(
            VenueInput::VenueImportOrder {
                snapshot: base_snap("IMP-OK", 2, 20_000),
                ts: Timestamp(4),
            },
            &mut out,
        )
        .expect("valid import should succeed");
    assert_eq!(ok.outcome, Outcome::Applied);
    venue.check_invariants().expect("venue invariants");
}

#[test]
fn issue_84_huge_capacities_return_error_instead_of_aborting() {
    // Huge max_aliases_per_order must return Err, not SIGABRT.
    let mut cfg = RegistryConfig::for_orders(4, [0x84; 16]);
    cfg.max_aliases_per_order = u32::MAX;
    assert!(VenueRegistry::try_new(cfg).is_err());
    assert!(ClientRegistry::try_new(cfg).is_err());

    // Overflowing max_orders * 4 must return Validation error.
    let mut cfg2 = RegistryConfig::for_orders(4, [0x84; 16]);
    cfg2.max_orders = u32::MAX;
    cfg2.max_aliases = u32::MAX;
    assert!(matches!(
        VenueRegistry::try_new(cfg2),
        Err(OrdstateError::Validation(_))
    ));
    assert!(matches!(
        ClientRegistry::try_new(cfg2),
        Err(OrdstateError::Validation(_))
    ));
}
