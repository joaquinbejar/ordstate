//! Regression tests for issues #110, #111, and #112.

#![cfg(all(feature = "venue", feature = "client"))]

use ordstate_core::prelude::*;
use ordstate_core::storage::alias_index::AliasIndex;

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

// ============================================================================
// Issue #110: VenueImportOrder accepts negative notional from export_order
// ============================================================================

#[test]
fn issue_110_venue_import_accepts_negative_notional_roundtrip() {
    let cfg = RegistryConfig::for_orders(4, [7; 16]);
    let mut src = VenueRegistry::try_new(cfg).expect("src venue");
    let mut out = [None; MAX_OUTPUTS_PER_CALL];

    let r = src
        .apply(
            VenueInput::ClientNewOrder {
                cl_ord_id: cid("NEG-1"),
                report_exec_id: eid("R-0"),
                instrument_id: inst("SPREAD-1"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                exec_inst: ExecInstFlags::NONE,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: qty(10, 0),
                limit_px: Some(px(-125, 2)),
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
        .expect("new");
    let key = r.key.expect("key");

    let _ = src
        .apply(
            VenueInput::EngineAcceptNew {
                key,
                exec_id: eid("E-1"),
                venue_order_id: vid("V-NEG-1"),
                ts: Timestamp(2),
            },
            &mut out,
        )
        .expect("accept");

    let _ = src
        .apply(
            VenueInput::EngineFill {
                key,
                exec_id: eid("F-1"),
                last_qty: nz_qty(4, 0),
                last_px: px(-125, 2),
                ts: Timestamp(3),
            },
            &mut out,
        )
        .expect("fill at negative price");

    src.check_invariants().expect("src invariants");
    let snap = src.export_order(key).expect("export");
    assert_eq!(snap.notional, RawNotional(-500));

    let mut dst = VenueRegistry::try_new(cfg).expect("dst venue");
    let imp = dst
        .apply(
            VenueInput::VenueImportOrder {
                snapshot: snap,
                ts: Timestamp(10),
            },
            &mut out,
        )
        .expect("import negative notional must succeed");
    assert_eq!(imp.outcome, Outcome::Applied);
    let dst_key = imp.key.expect("dst key");
    dst.check_invariants().expect("dst invariants");

    let view = dst.get_order(dst_key).expect("view");
    assert_eq!(view.cum_executed, qty(4, 0));
    assert_eq!(view.avg_px, Some(px(-125, 2)));
    assert_eq!(
        dst.order_notional(dst_key).expect("notional"),
        RawNotional(-500)
    );

    // Negative non-zero notional with cum_executed == 0 must still be rejected.
    let mut bad = snap;
    bad.active_cl_ord_id = cid("NEG-BAD");
    bad.active_venue_order_id = Some(vid("V-NEG-BAD"));
    bad.cum_executed = qty(0, 0);
    bad.notional = RawNotional(-500);
    let err = dst
        .apply(
            VenueInput::VenueImportOrder {
                snapshot: bad,
                ts: Timestamp(11),
            },
            &mut out,
        )
        .expect_err("non-zero negative notional with cum=0 must fail");
    assert!(matches!(err, OrdstateError::Validation(_)), "got {err:?}");
}

// ============================================================================
// Issue #111: O(1) retired-alias duplicate check & explicit config limit errors
// ============================================================================

#[test]
fn issue_111_alias_ring_o1_dedup_and_pinned_eviction() {
    // Horizon = 2 so we can exercise re-promotion and pinned eviction cleanly.
    let mut idx = AliasIndex::new(2, 16, 2, [0x11; 16]);
    let k0 = OrderKey::try_new(0, 1).expect("k0");
    let c0 = cid("C0");
    let c1 = cid("C1");
    let c2 = cid("C2");
    let c3 = cid("C3");
    let c4 = cid("C4");

    idx.bind_initial_cl_ord_id(k0, c0).expect("bind c0");
    // Retire c0 into ring: ring = [c0], active = c1.
    idx.rotate_active_cl_ord_id(k0, c1).expect("rot c1");
    // Promote c0 back to active while c0 is STILL in retired ring: ring = [c0, c1], active = c0.
    idx.rotate_active_cl_ord_id(k0, c0).expect("rot back c0");
    // Rotate c0 out again: c0 is ALREADY in retired ring, so it must NOT be duplicated!
    // Ring stays [c0, c1], active = c2.
    idx.rotate_active_cl_ord_id(k0, c2).expect("rot c2");
    assert_eq!(idx.resolve_cl_ord_id(&c0), Some(k0));
    assert_eq!(idx.resolve_cl_ord_id(&c1), Some(k0));
    assert_eq!(idx.resolve_cl_ord_id(&c2), Some(k0));

    // Now promote c0 back to active so c0 is pinned AND at the head of the ring.
    // Retiring c2 evicts c0 from the ring, but c0 is pinned as active -> c0 MUST remain resolvable
    // AND its `in_retired` flag must be cleared.
    idx.rotate_active_cl_ord_id(k0, c0).expect("promote c0");
    assert_eq!(idx.resolve_cl_ord_id(&c0), Some(k0));
    assert_eq!(idx.resolve_cl_ord_id(&c1), Some(k0));
    assert_eq!(idx.resolve_cl_ord_id(&c2), Some(k0));

    // Now rotate active from c0 -> c3. Because c0's `in_retired` flag was cleared when it was
    // evicted while pinned, c0 MUST be pushed into the retired ring (evicting c1).
    idx.rotate_active_cl_ord_id(k0, c3).expect("rot c3");
    assert_eq!(idx.resolve_cl_ord_id(&c1), None, "c1 should be evicted");
    assert_eq!(
        idx.resolve_cl_ord_id(&c0),
        Some(k0),
        "c0 must be retained in ring"
    );
    assert_eq!(idx.resolve_cl_ord_id(&c2), Some(k0));
    assert_eq!(idx.resolve_cl_ord_id(&c3), Some(k0));

    // One more rotation (c3 -> c4) evicts c2; c0 and c3 remain in ring, c4 active.
    idx.rotate_active_cl_ord_id(k0, c4).expect("rot c4");
    assert_eq!(idx.resolve_cl_ord_id(&c2), None, "c2 should be evicted");
    assert_eq!(idx.resolve_cl_ord_id(&c0), Some(k0));
    assert_eq!(idx.resolve_cl_ord_id(&c3), Some(k0));
    assert_eq!(idx.resolve_cl_ord_id(&c4), Some(k0));

    idx.purge_order(k0);
    assert_eq!(idx.cl_len(), 0);
}

#[test]
fn issue_111_large_horizon_rotations_and_purge() {
    let mut cfg = RegistryConfig::for_orders(1, [0x22; 16]);
    cfg.max_aliases_per_order = 4_096;
    cfg.max_aliases = 8_192;
    let mut reg = ClientRegistry::try_new(cfg).expect("client");
    reg.set_replay_recording(false);
    let mut out = [None; MAX_OUTPUTS_PER_CALL];

    let r = reg
        .apply(
            ClientInput::SendNew {
                cl_ord_id: cid("R-0"),
                instrument_id: inst("AAPL"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                exec_inst: ExecInstFlags::NONE,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: nz_qty(100, 0),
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
    let key = r.key.expect("key");

    let _ = reg
        .apply(
            ClientInput::OnAckNew {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("R-0")),
                venue_order_id: Some(vid("V-0")),
                obs_boundary: None,
                ts: Timestamp(2),
            },
            &mut out,
        )
        .expect("ack");

    // Rotate 4200 times (exceeding horizon 4096) to verify eviction & O(1) rotation correctness.
    for i in 1u32..=4_200 {
        let mut buf = [0u8; 16];
        let label = format!("R-{i}");
        buf[..label.len()].copy_from_slice(label.as_bytes());
        let next_cl = ClOrdId::try_new(&buf[..label.len()]).expect("cl");
        let _ = reg
            .apply(
                ClientInput::OnReplaced {
                    target: OrderRef::Key(key),
                    cl_ord_id: Some(next_cl),
                    req_cl_ord_id: Some(next_cl),
                    venue_order_id: Some(vid("V-0")),
                    new_venue_order_id: None,
                    unsolicited: true,
                    new_qty: nz_qty(100, 0),
                    new_limit_px: FieldUpdate::Set(px(10_000, 2)),
                    new_stop_px: FieldUpdate::Keep,
                    new_display_qty: FieldUpdate::Keep,
                    new_min_qty: FieldUpdate::Keep,
                    new_price_spec: FieldUpdate::Keep,
                    new_expire_at: FieldUpdate::Keep,
                    resets_cum_baseline: false,
                    obs_boundary: None,
                    ts: Timestamp(u64::from(i) + 10),
                },
                &mut out,
            )
            .expect("replaced");
    }

    reg.check_invariants().expect("invariants");
    // Oldest rotated IDs beyond horizon 4096 must be evicted, recent ones retained.
    assert_eq!(reg.resolve_cl_ord_id(&cid("R-0")), None);
    assert_eq!(reg.resolve_cl_ord_id(&cid("R-4200")), Some(key));
    assert_eq!(reg.resolve_cl_ord_id(&cid("R-4199")), Some(key));
}

#[test]
fn issue_111_config_bounds_name_exact_limits() {
    let mut cfg = RegistryConfig::for_orders(16, [0x33; 16]);
    cfg.max_aliases_per_order = 4_097;
    let err = cfg
        .validate_client()
        .expect_err("per_order > 4096 must fail");
    match err {
        OrdstateError::Validation(ValidationError::ValidationFailed { reason }) => {
            assert!(
                reason.contains("MAX_CONFIG_ALIASES_PER_ORDER") && reason.contains("4096"),
                "unexpected reason: {reason}"
            );
        }
        other => panic!("expected Validation, got {other:?}"),
    }

    let mut cfg2 = RegistryConfig::for_orders(100_000, [0x33; 16]);
    cfg2.max_aliases_per_order = 1_024;
    let err2 = cfg2
        .validate_venue()
        .expect_err("ring_slots > 67_108_864 must fail");
    match err2 {
        OrdstateError::Validation(ValidationError::ValidationFailed { reason }) => {
            assert!(
                reason.contains("MAX_CONFIG_RETIRED_RING_SLOTS") && reason.contains("67108864"),
                "unexpected reason: {reason}"
            );
        }
        other => panic!("expected Validation, got {other:?}"),
    }
}

// ============================================================================
// Issue #112: Three ClientRegistry edge cases
// ============================================================================

fn new_client_limit_order(
    reg: &mut ClientRegistry,
    cl: &str,
    limit: Price,
    order_qty: NonZeroQty,
    exec_inst: ExecInstFlags,
) -> OrderKey {
    let mut out = [None; MAX_OUTPUTS_PER_CALL];
    let r = reg
        .apply(
            ClientInput::SendNew {
                cl_ord_id: cid(cl),
                instrument_id: inst("BTC-USD"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                exec_inst,
                term_price_scale: limit.scale(),
                term_qty_scale: order_qty.scale(),
                qty: order_qty,
                limit_px: Some(limit),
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
        .expect("SendNew");
    let key = r.key.expect("key");
    let _ = reg
        .apply(
            ClientInput::OnAckNew {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid(cl)),
                venue_order_id: Some(vid("V-1")),
                obs_boundary: None,
                ts: Timestamp(2),
            },
            &mut out,
        )
        .expect("OnAckNew");
    key
}

#[test]
fn issue_112_1_execution_arrival_order_independent_across_scales() {
    let run = |first_fine: bool| -> (Qty, RawNotional, Option<Price>, bool) {
        let mut reg =
            ClientRegistry::try_new(RegistryConfig::for_orders(2, [0x44; 16])).expect("client");
        let key = new_client_limit_order(
            &mut reg,
            "ORD-1",
            px(10_000_000, 0),
            nz_qty(100, 0),
            ExecInstFlags::NONE,
        );
        let mut out = [None; MAX_OUTPUTS_PER_CALL];

        let e_coarse = (eid("E1"), px(10_000_000, 0));
        let e_fine = (eid("E2"), px(1, 12));
        let fills = if first_fine {
            [e_fine, e_coarse]
        } else {
            [e_coarse, e_fine]
        };

        for (i, (exec_id, last_px)) in fills.into_iter().enumerate() {
            let res = reg
                .apply(
                    ClientInput::OnExecution {
                        target: OrderRef::Key(key),
                        cl_ord_id: Some(cid("ORD-1")),
                        venue_order_id: Some(vid("V-1")),
                        exec_id,
                        last_qty: nz_qty(1, 0),
                        last_px,
                        reported_cum: None,
                        reported_leaves: None,
                        reported_avg_px: None,
                        reported_status: None,
                        obs_boundary: None,
                        freshness_proven: true,
                        alias_segment: None,
                        ts: Timestamp(10 + i as u64),
                    },
                    &mut out,
                )
                .expect("OnExecution");
            assert_eq!(res.outcome, Outcome::Applied);
            assert!(
                out[..res.outputs_written]
                    .iter()
                    .flatten()
                    .any(|o| matches!(o, ClientOutput::ExecutionApplied { .. })),
                "expected ExecutionApplied, got {:?}",
                &out[..res.outputs_written]
            );
            assert!(
                !out[..res.outputs_written]
                    .iter()
                    .flatten()
                    .any(|o| matches!(o, ClientOutput::NumericOverflow { .. })),
                "unexpected NumericOverflow on fill {i}"
            );
        }

        // Also exercise OnTradeCorrect to a coarse price while acct_price_scale == 12.
        let corr = reg
            .apply(
                ClientInput::OnTradeCorrect {
                    target: OrderRef::Key(key),
                    cl_ord_id: Some(cid("ORD-1")),
                    venue_order_id: Some(vid("V-1")),
                    exec_id: eid("E2-CORR"),
                    exec_ref_id: eid("E2"),
                    rev_num: Some(1),
                    new_qty: nz_qty(1, 0),
                    new_px: px(10_000_000, 0),
                    reported_cum: None,
                    reported_leaves: None,
                    reported_status: None,
                    obs_boundary: None,
                    freshness_proven: true,
                    predecessor_proven: true,
                    ts: Timestamp(20),
                },
                &mut out,
            )
            .expect("OnTradeCorrect");
        assert_eq!(corr.outcome, Outcome::Applied);
        assert!(
            !out[..corr.outputs_written]
                .iter()
                .flatten()
                .any(|o| matches!(o, ClientOutput::NumericOverflow { .. })),
            "unexpected NumericOverflow on TradeCorrect"
        );

        // Correct E2 back to Price(1, 12) and verify invariants + state.
        let corr2 = reg
            .apply(
                ClientInput::OnTradeCorrect {
                    target: OrderRef::Key(key),
                    cl_ord_id: Some(cid("ORD-1")),
                    venue_order_id: Some(vid("V-1")),
                    exec_id: eid("E2-CORR-2"),
                    exec_ref_id: eid("E2"),
                    rev_num: Some(2),
                    new_qty: nz_qty(1, 0),
                    new_px: px(1, 12),
                    reported_cum: None,
                    reported_leaves: None,
                    reported_status: None,
                    obs_boundary: None,
                    freshness_proven: true,
                    predecessor_proven: true,
                    ts: Timestamp(21),
                },
                &mut out,
            )
            .expect("OnTradeCorrect 2");
        assert_eq!(corr2.outcome, Outcome::Applied);

        reg.check_invariants().expect("invariants");
        let view = reg.get_order(key).expect("view");
        let notional = reg.order_notional(key).expect("notional");
        (
            view.cum_executed,
            notional,
            view.avg_px,
            view.needs_reconciliation,
        )
    };

    let state_a = run(false);
    let state_b = run(true);
    assert_eq!(
        state_a, state_b,
        "both arrival orders must yield identical state"
    );
    assert_eq!(state_a.0, qty(2, 0));
    assert!(!state_a.3);
}

#[test]
fn issue_112_2_adopt_order_term_scale_independent_of_avg_px() {
    let mut reg =
        ClientRegistry::try_new(RegistryConfig::for_orders(4, [0x55; 16])).expect("client");
    let mut out = [None; MAX_OUTPUTS_PER_CALL];

    // Case 1: limit scale 2, avg_px scale 6 -> term_price_scale stays 2, acct_price_scale is 6.
    let snap1 = OrderSnapshot {
        side: Side::Buy,
        ord_type: OrdType::Limit,
        tif: TimeInForce::Gtc,
        exec_inst: ExecInstFlags::NONE,
        order_qty: nz_qty(100, 0),
        limit_px: Some(px(15_025, 2)),
        stop_px: None,
        display_qty: None,
        min_qty: None,
        price_spec: PriceSpec::None,
        expire_at: None,
        is_triggered: false,
        ack: AckState::Acknowledged,
        closure: ClosureState::Open,
        cum_qty: qty(10, 0),
        leaves_qty: Some(qty(90, 0)),
        avg_px: Some(px(150_123_456, 6)),
        reported_status: None,
        obs_boundary: None,
    };
    let r1 = reg
        .apply(
            ClientInput::AdoptOrder {
                cl_ord_id: Some(cid("ADOPT-1")),
                venue_order_id: Some(vid("V-ADOPT-1")),
                instrument_id: inst("AAPL"),
                snapshot: snap1,
                user_data: UserData(0),
                ts: Timestamp(1),
            },
            &mut out,
        )
        .expect("adopt 1");
    assert_eq!(r1.outcome, Outcome::Applied);
    let k1 = r1.key.expect("k1");
    let v1 = reg.get_order(k1).expect("v1");
    assert_eq!(v1.term_price_scale, 2);
    assert_eq!(v1.limit_px, Some(px(15_025, 2)));
    assert_eq!(v1.acct_price_scale, 6);

    // Case 2: limit scale 0 (10_000_000), avg_px scale 12 -> must NOT overflow widen_price!
    let snap2 = OrderSnapshot {
        side: Side::Buy,
        ord_type: OrdType::Limit,
        tif: TimeInForce::Gtc,
        exec_inst: ExecInstFlags::NONE,
        order_qty: nz_qty(100, 0),
        limit_px: Some(px(10_000_000, 0)),
        stop_px: None,
        display_qty: None,
        min_qty: None,
        price_spec: PriceSpec::None,
        expire_at: None,
        is_triggered: false,
        ack: AckState::Acknowledged,
        closure: ClosureState::Open,
        cum_qty: qty(1, 0),
        leaves_qty: Some(qty(99, 0)),
        avg_px: Some(px(9_999_999_500_000_000, 12)),
        reported_status: None,
        obs_boundary: None,
    };
    let r2 = reg
        .apply(
            ClientInput::AdoptOrder {
                cl_ord_id: Some(cid("ADOPT-2")),
                venue_order_id: Some(vid("V-ADOPT-2")),
                instrument_id: inst("BTC-USD"),
                snapshot: snap2,
                user_data: UserData(0),
                ts: Timestamp(2),
            },
            &mut out,
        )
        .expect("adopt 2 must not overflow");
    assert_eq!(r2.outcome, Outcome::Applied);
    let k2 = r2.key.expect("k2");
    let v2 = reg.get_order(k2).expect("v2");
    assert_eq!(v2.term_price_scale, 0);
    assert_eq!(v2.limit_px, Some(px(10_000_000, 0)));
    assert_eq!(v2.acct_price_scale, 12);

    reg.check_invariants().expect("invariants");
}

#[test]
fn issue_112_3_non_authoritative_closing_snapshot_emits_gap_and_aon() {
    let mut reg =
        ClientRegistry::try_new(RegistryConfig::for_orders(2, [0x66; 16])).expect("client");
    let key = new_client_limit_order(
        &mut reg,
        "AON-1",
        px(10_000, 2),
        nz_qty(100, 0),
        ExecInstFlags::from_bits(ExecInstFlags::ALL_OR_NONE),
    );
    let mut out = [None; MAX_OUTPUTS_PER_CALL];

    // Apply one fill of 10.
    let _ = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("AON-1")),
                venue_order_id: Some(vid("V-1")),
                exec_id: eid("F-1"),
                last_qty: nz_qty(10, 0),
                last_px: px(10_000, 2),
                reported_cum: Some(qty(10, 0)),
                reported_leaves: Some(qty(90, 0)),
                reported_avg_px: None,
                reported_status: None,
                obs_boundary: None,
                freshness_proven: true,
                alias_segment: None,
                ts: Timestamp(3),
            },
            &mut out,
        )
        .expect("fill 10");

    // Non-authoritative closing snapshot reporting Canceled with cum_qty = 40.
    let mut snap = reg.export_order(key).expect("export");
    snap.closure = ClosureState::Canceled;
    snap.cum_qty = qty(40, 0);
    snap.leaves_qty = Some(qty(0, 0));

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
                ts: Timestamp(4),
            },
            &mut out,
        )
        .expect("non-auth closing snapshot");
    assert_eq!(res.outcome, Outcome::Applied);

    let emitted: Vec<&ClientOutput> = out[..res.outputs_written].iter().flatten().collect();
    assert!(
        emitted.iter().any(|o| matches!(
            o,
            ClientOutput::OrderClosed {
                order_key,
                closure: ClosureState::Canceled,
                closure_source: ClosureSource::VenueFact,
            } if *order_key == key
        )),
        "expected OrderClosed, got {emitted:?}"
    );
    assert!(
        emitted.iter().any(|o| matches!(
            o,
            ClientOutput::Gap {
                order_key,
                missing_qty,
            } if *order_key == key && *missing_qty == qty(30, 0)
        )),
        "expected Gap(30), got {emitted:?}"
    );
    assert!(
        emitted.iter().any(|o| matches!(
            o,
            ClientOutput::AllOrNonePartialClosure {
                order_key,
                cum_qty,
                order_qty,
            } if *order_key == key && *cum_qty == qty(40, 0) && *order_qty == qty(100, 0)
        )),
        "expected AllOrNonePartialClosure(40/100), got {emitted:?}"
    );

    reg.check_invariants().expect("invariants");
}
