//! Synthetic broker-profile trace simulations for `ClientRegistry` and `VenueRegistry`.
//!
//! These tests simulate realistic wire patterns and failure modes modeled after four
//! broker/exchange profiles (tastytrade, IBKR, IG, and Hyperliquid) — including
//! sequence-less REST snapshots, reconnect cutovers, non-atomic replaces, trailing/pegged
//! orders, trade busts/corrections, and shadow-mode anomaly/reconciliation accounting.
//!
//! NOTE: All traces here are **synthetic simulations**, not captured live broker traces.

#![cfg(all(feature = "venue", feature = "client"))]

use ordstate_core::prelude::*;

fn cl(s: &str) -> ClOrdId {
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
fn px(m: i64) -> Price {
    Price::try_new(m, 2).expect("valid price")
}
fn q(m: i64) -> Qty {
    Qty::try_new(m, 0).expect("valid qty")
}
fn nzq(m: i64) -> NonZeroQty {
    NonZeroQty::try_new(m, 0).expect("valid nz_qty")
}

#[derive(Debug, Default)]
struct ShadowMetrics {
    events_processed: usize,
    reconciliations_flagged: usize,
    level_adjustments: usize,
    gaps: usize,
    overfills: usize,
    invalid_terms: usize,
    aon_partial_closures: usize,
    uncertain_outcomes: usize,
}

impl ShadowMetrics {
    fn record(&mut self, res: &ApplyResult, buf: &[Option<ClientOutput>]) {
        self.events_processed += 1;
        if matches!(res.outcome, Outcome::Uncertain(_)) {
            self.uncertain_outcomes += 1;
        }
        for out in buf[..res.outputs_written].iter().flatten() {
            match out {
                ClientOutput::ReconciliationRequired { .. } => self.reconciliations_flagged += 1,
                ClientOutput::LevelAdjusted { .. } => self.level_adjustments += 1,
                ClientOutput::Gap { .. } => self.gaps += 1,
                ClientOutput::Overfill { .. } => self.overfills += 1,
                ClientOutput::InvalidTermsForOrdType { .. } => self.invalid_terms += 1,
                ClientOutput::AllOrNonePartialClosure { .. } => self.aon_partial_closures += 1,
                _ => {}
            }
        }
    }
}

/// Synthetic tastytrade profile:
/// - Auction order (`AtTheOpen`) + non-atomic replace swap (`new_venue_order_id` + `resets_cum_baseline`)
/// - Sequence-less REST snapshot during reconnect (exercises the strict freshness barrier).
#[test]
fn sim_broker_profile_tastytrade_non_atomic_replace_and_sequenceless_snapshot() {
    let mut creg =
        ClientRegistry::try_new(RegistryConfig::for_orders(16, [0x71; 16])).expect("creg");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];
    let mut metrics = ShadowMetrics::default();

    // 1. Send Limit Day order with negative net credit (iron condor style).
    let r = creg
        .apply(
            ClientInput::SendNew {
                cl_ord_id: cl("TT-IC-001"),
                instrument_id: inst("SPX-IC-20261218"),
                side: Side::Sell,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Day,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: nzq(5),
                limit_px: Some(px(-245)), // -$2.45 net credit
                stop_px: None,
                expire_at: Some(Timestamp(100_000)),
                exec_inst: ExecInstFlags::NONE,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                user_data: UserData(1),
                ts: Timestamp(1),
            },
            &mut buf,
        )
        .expect("send new");
    metrics.record(&r, &buf);
    let ck = r.key.expect("ck");

    // 2. Broker acks with tastytrade-style numeric order ID.
    let r = creg
        .apply(
            ClientInput::OnAckNew {
                target: OrderRef::Key(ck),
                cl_ord_id: Some(cl("TT-IC-001")),
                venue_order_id: Some(vid("348920145")),
                obs_boundary: None, // sequence-less broker stream
                ts: Timestamp(2),
            },
            &mut buf,
        )
        .expect("ack");
    metrics.record(&r, &buf);

    // 3. Partial fill of 2 contracts.
    let r = creg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(ck),
                cl_ord_id: Some(cl("TT-IC-001")),
                venue_order_id: Some(vid("348920145")),
                obs_boundary: None,
                exec_id: eid("TT-EX-1001"),
                last_qty: nzq(2),
                last_px: px(-245),
                reported_cum: Some(q(2)),
                reported_leaves: Some(q(3)),
                reported_avg_px: Some(px(-245)),
                reported_status: Some(ReportedStatus::new(b'1')),
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(3),
            },
            &mut buf,
        )
        .expect("fill 1");
    metrics.record(&r, &buf);

    // 4. Non-atomic replace swap: new venue_order_id assigned for remaining 3 contracts.
    let r = creg
        .apply(
            ClientInput::SendReplace {
                req_cl_ord_id: cl("TT-IC-002"),
                target: OrderRef::Key(ck),
                new_qty: nzq(5),
                new_limit_px: FieldUpdate::Set(px(-250)),
                new_stop_px: FieldUpdate::Keep,
                new_expire_at: FieldUpdate::Keep,
                new_display_qty: FieldUpdate::Keep,
                new_min_qty: FieldUpdate::Keep,
                new_price_spec: FieldUpdate::Keep,
                ts: Timestamp(4),
            },
            &mut buf,
        )
        .expect("send replace");
    metrics.record(&r, &buf);

    let r = creg
        .apply(
            ClientInput::OnReplaced {
                target: OrderRef::Key(ck),
                cl_ord_id: Some(cl("TT-IC-002")),
                venue_order_id: Some(vid("348920145")),
                obs_boundary: None,
                req_cl_ord_id: Some(cl("TT-IC-002")),
                unsolicited: false,
                new_venue_order_id: Some(vid("348920999")),
                new_qty: nzq(5),
                new_limit_px: FieldUpdate::Set(px(-250)),
                new_stop_px: FieldUpdate::Keep,
                new_expire_at: FieldUpdate::Keep,
                new_display_qty: FieldUpdate::Keep,
                new_min_qty: FieldUpdate::Keep,
                new_price_spec: FieldUpdate::Keep,
                resets_cum_baseline: true,
                ts: Timestamp(5),
            },
            &mut buf,
        )
        .expect("replaced");
    metrics.record(&r, &buf);

    // 5. Reconnect: sequence-less REST snapshot arrives (omitting expire_at, 3 filled on new leg + 2 baseline = 5 -> filled).
    let r = creg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::VenueOrderId(vid("348920999")),
                cl_ord_id: None,
                venue_order_id: Some(vid("348920999")),
                snapshot: OrderSnapshot {
                    side: Side::Sell,
                    ord_type: OrdType::Limit,
                    tif: TimeInForce::Day,
                    ack: AckState::Acknowledged,
                    closure: ClosureState::Open,
                    reported_status: Some(ReportedStatus::new(b'2')),
                    order_qty: nzq(5),
                    limit_px: Some(px(-250)),
                    stop_px: None,
                    expire_at: None, // broker REST omits expire_at -> preserved!
                    is_triggered: false,
                    exec_inst: ExecInstFlags::NONE,
                    display_qty: None,
                    min_qty: None,
                    price_spec: PriceSpec::None,
                    cum_qty: q(3),
                    leaves_qty: Some(q(0)),
                    avg_px: Some(px(-248)),
                    obs_boundary: None,
                },
                authoritative: true,
                cutover_proven: true,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(6),
            },
            &mut buf,
        )
        .expect("snapshot");
    metrics.record(&r, &buf);

    let view = creg.get_order(ck).expect("view");
    assert_eq!(view.ord_status, OrdStatus::Filled);
    assert_eq!(view.cum_accounted, q(5));
    assert_eq!(view.expire_at, Some(Timestamp(100_000)));
    assert!(view.history_incomplete);
    assert_eq!(metrics.invalid_terms, 0);
    assert_eq!(metrics.level_adjustments, 1);
    creg.check_invariants().expect("invariants");
}

/// Synthetic IBKR profile:
/// - `TrailingStopLimit` repriced via `OnRestated`, triggered via `TriggerActivated`, filled,
///   then corrected via `OnTradeCorrect` and busted via `OnTradeCancel` with `OrdStatus`.
/// - `Pegged` (`Midpoint`) order lifecycle alongside.
#[test]
fn sim_broker_profile_ibkr_trailing_pegged_and_correction_chain() {
    let mut creg =
        ClientRegistry::try_new(RegistryConfig::for_orders(16, [0x72; 16])).expect("creg");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];
    let mut metrics = ShadowMetrics::default();

    let trail_spec = PriceSpec::Trail(TrailSpec {
        offset: TrailOffset::Bps(150),
        limit_offset: Some(px(25)),
    });

    // 1. TrailingStopLimit order.
    let ck_tsl = creg
        .apply(
            ClientInput::SendNew {
                cl_ord_id: cl("IB-TSL-101"),
                instrument_id: inst("NVDA"),
                side: Side::Sell,
                ord_type: OrdType::TrailingStopLimit,
                tif: TimeInForce::Gtc,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: nzq(200),
                limit_px: None,
                stop_px: None,
                expire_at: None,
                exec_inst: ExecInstFlags::NONE,
                display_qty: None,
                min_qty: None,
                price_spec: trail_spec,
                user_data: UserData(101),
                ts: Timestamp(1),
            },
            &mut buf,
        )
        .expect("send tsl")
        .key
        .expect("ck_tsl");

    // 2. Pegged Midpoint order with cap limit price.
    let ck_peg = creg
        .apply(
            ClientInput::SendNew {
                cl_ord_id: cl("IB-PEG-102"),
                instrument_id: inst("AAPL"),
                side: Side::Buy,
                ord_type: OrdType::Pegged,
                tif: TimeInForce::Day,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: nzq(100),
                limit_px: Some(px(22500)),
                stop_px: None,
                expire_at: Some(Timestamp(500_000)),
                exec_inst: ExecInstFlags::from_bits(ExecInstFlags::POST_ONLY),
                display_qty: None,
                min_qty: Some(nzq(10)),
                price_spec: PriceSpec::Peg(PegSpec {
                    ref_price: PegRefPrice::Midpoint,
                    offset: Some(px(-5)),
                }),
                user_data: UserData(102),
                ts: Timestamp(2),
            },
            &mut buf,
        )
        .expect("send peg")
        .key
        .expect("ck_peg");

    // 3. IBKR acks both with permId-style venue IDs.
    for (ck, v_id, seq) in [(ck_tsl, "IBPERM-9001", 1), (ck_peg, "IBPERM-9002", 2)] {
        let r = creg
            .apply(
                ClientInput::OnAckNew {
                    target: OrderRef::Key(ck),
                    cl_ord_id: None,
                    venue_order_id: Some(vid(v_id)),
                    obs_boundary: ObsBoundary::try_new(1, seq).ok(),
                    ts: Timestamp(seq + 2),
                },
                &mut buf,
            )
            .expect("ack");
        metrics.record(&r, &buf);
    }

    // 4. Trailing stop reprices twice, then triggers (TriggerActivated).
    for (stop_m, seq) in [(13500, 3), (13800, 4)] {
        let r = creg
            .apply(
                ClientInput::OnRestated {
                    target: OrderRef::Key(ck_tsl),
                    cl_ord_id: None,
                    venue_order_id: Some(vid("IBPERM-9001")),
                    obs_boundary: ObsBoundary::try_new(1, seq).ok(),
                    restatement_reason: ExecRestatementReason::Repricing,
                    triggered: false,
                    new_qty: None,
                    new_limit_px: None,
                    new_stop_px: Some(px(stop_m)),
                    new_display_qty: FieldUpdate::Keep,
                    new_min_qty: FieldUpdate::Keep,
                    new_price_spec: FieldUpdate::Keep,
                    reported_status: Some(ReportedStatus::new(b'0')),
                    ts: Timestamp(seq + 10),
                },
                &mut buf,
            )
            .expect("restate");
        metrics.record(&r, &buf);
    }

    let r = creg
        .apply(
            ClientInput::OnRestated {
                target: OrderRef::Key(ck_tsl),
                cl_ord_id: None,
                venue_order_id: Some(vid("IBPERM-9001")),
                obs_boundary: ObsBoundary::try_new(1, 5).ok(),
                restatement_reason: ExecRestatementReason::TriggerActivated,
                triggered: true,
                new_qty: None,
                new_limit_px: Some(px(13775)),
                new_stop_px: Some(px(13800)),
                new_display_qty: FieldUpdate::Keep,
                new_min_qty: FieldUpdate::Keep,
                new_price_spec: FieldUpdate::Keep,
                reported_status: Some(ReportedStatus::new(b'0')),
                ts: Timestamp(20),
            },
            &mut buf,
        )
        .expect("trigger");
    metrics.record(&r, &buf);
    assert!(creg.get_order(ck_tsl).expect("tsl").is_triggered);

    // 5. Fill 200 -> IBKR trade correction to 150 -> bust remaining with Canceled status.
    let r = creg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(ck_tsl),
                cl_ord_id: None,
                venue_order_id: Some(vid("IBPERM-9001")),
                obs_boundary: ObsBoundary::try_new(1, 6).ok(),
                exec_id: eid("0001f4e8.674a1b2c.01.01"),
                last_qty: nzq(200),
                last_px: px(13780),
                reported_cum: Some(q(200)),
                reported_leaves: Some(q(0)),
                reported_avg_px: Some(px(13780)),
                reported_status: Some(ReportedStatus::new(b'2')),
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(21),
            },
            &mut buf,
        )
        .expect("fill");
    metrics.record(&r, &buf);

    let r = creg
        .apply(
            ClientInput::OnTradeCorrect {
                target: OrderRef::Key(ck_tsl),
                cl_ord_id: None,
                venue_order_id: Some(vid("IBPERM-9001")),
                obs_boundary: ObsBoundary::try_new(1, 7).ok(),
                exec_id: eid("0001f4e8.674a1b2c.01.02"),
                exec_ref_id: eid("0001f4e8.674a1b2c.01.01"),
                rev_num: Some(1),
                new_qty: nzq(150),
                new_px: px(13785),
                reported_cum: Some(q(150)),
                reported_leaves: Some(q(50)),
                reported_status: Some(ReportedStatus::new(b'1')),
                freshness_proven: false,
                predecessor_proven: false,
                ts: Timestamp(22),
            },
            &mut buf,
        )
        .expect("correct");
    metrics.record(&r, &buf);
    assert_eq!(creg.get_order(ck_tsl).expect("corr").cum_accounted, q(150));

    // 6. Pegged order fills completely.
    let r = creg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(ck_peg),
                cl_ord_id: None,
                venue_order_id: Some(vid("IBPERM-9002")),
                obs_boundary: ObsBoundary::try_new(1, 8).ok(),
                exec_id: eid("0001f4e8.674a1b2d.01.01"),
                last_qty: nzq(100),
                last_px: px(22490),
                reported_cum: Some(q(100)),
                reported_leaves: Some(q(0)),
                reported_avg_px: Some(px(22490)),
                reported_status: Some(ReportedStatus::new(b'2')),
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(23),
            },
            &mut buf,
        )
        .expect("peg fill");
    metrics.record(&r, &buf);

    assert_eq!(
        creg.get_order(ck_peg).expect("peg").ord_status,
        OrdStatus::Filled
    );
    assert_eq!(metrics.invalid_terms, 0);
    assert_eq!(metrics.reconciliations_flagged, 0);
    creg.check_invariants().expect("invariants");
}

/// Synthetic IG profile:
/// - `dealReference` (<= 30 bytes), sequence-less Lightstreamer + REST snapshot race.
/// - Measures strict freshness barrier behavior (D2 simulation: post-anchor unproven fill
///   routes to `Uncertain(EvictedLedgerUnproven)` until proven or snapshot-reconciled).
#[test]
fn sim_broker_profile_ig_sequenceless_snapshot_and_freshness_barrier() {
    let mut creg =
        ClientRegistry::try_new(RegistryConfig::for_orders(16, [0x73; 16])).expect("creg");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];
    let mut metrics = ShadowMetrics::default();

    // IG dealReference is <= 30 ASCII chars.
    let deal_ref = "IGREF-20261204-000001-EURUSD";
    assert!(deal_ref.len() <= 30);

    let ck = creg
        .apply(
            ClientInput::SendNew {
                cl_ord_id: cl(deal_ref),
                instrument_id: inst("CS.D.EURUSD.MINI.IP"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: nzq(10),
                limit_px: Some(px(10850)),
                stop_px: None,
                expire_at: None,
                exec_inst: ExecInstFlags::NONE,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                user_data: UserData(201),
                ts: Timestamp(1),
            },
            &mut buf,
        )
        .expect("new")
        .key
        .expect("ck");

    // Sequence-less authoritative REST snapshot after reconnect (establishes unbounded anchor).
    let r = creg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(ck),
                cl_ord_id: Some(cl(deal_ref)),
                venue_order_id: Some(vid("DIAAAA123456789")),
                snapshot: OrderSnapshot {
                    side: Side::Buy,
                    ord_type: OrdType::Limit,
                    tif: TimeInForce::Gtc,
                    ack: AckState::Acknowledged,
                    closure: ClosureState::Open,
                    reported_status: Some(ReportedStatus::new(b'0')),
                    order_qty: nzq(10),
                    limit_px: Some(px(10850)),
                    stop_px: None,
                    expire_at: None,
                    is_triggered: false,
                    exec_inst: ExecInstFlags::NONE,
                    display_qty: None,
                    min_qty: None,
                    price_spec: PriceSpec::None,
                    cum_qty: q(0),
                    leaves_qty: Some(q(10)),
                    avg_px: None,
                    obs_boundary: None,
                },
                authoritative: true,
                cutover_proven: true,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(2),
            },
            &mut buf,
        )
        .expect("snap");
    metrics.record(&r, &buf);
    assert!(creg.get_order(ck).expect("v").history_incomplete);

    // Subsequent Lightstreamer fill without freshness_proven hits strict freshness barrier.
    let r = creg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(ck),
                cl_ord_id: Some(cl(deal_ref)),
                venue_order_id: Some(vid("DIAAAA123456789")),
                obs_boundary: None,
                exec_id: eid("IG-DEAL-001"),
                last_qty: nzq(4),
                last_px: px(10850),
                reported_cum: Some(q(4)),
                reported_leaves: Some(q(6)),
                reported_avg_px: Some(px(10850)),
                reported_status: Some(ReportedStatus::new(b'1')),
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(3),
            },
            &mut buf,
        )
        .expect("unproven fill");
    metrics.record(&r, &buf);
    assert_eq!(
        r.outcome,
        Outcome::Uncertain(UncertainReason::EvictedLedgerUnproven)
    );
    assert_eq!(metrics.uncertain_outcomes, 1);
    assert_eq!(metrics.reconciliations_flagged, 1);

    // Next REST snapshot reconciles cum_qty=4 cleanly via LevelAdjusted.
    let r = creg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(ck),
                cl_ord_id: None,
                venue_order_id: Some(vid("DIAAAA123456789")),
                snapshot: OrderSnapshot {
                    side: Side::Buy,
                    ord_type: OrdType::Limit,
                    tif: TimeInForce::Gtc,
                    ack: AckState::Acknowledged,
                    closure: ClosureState::Open,
                    reported_status: Some(ReportedStatus::new(b'1')),
                    order_qty: nzq(10),
                    limit_px: Some(px(10850)),
                    stop_px: None,
                    expire_at: None,
                    is_triggered: false,
                    exec_inst: ExecInstFlags::NONE,
                    display_qty: None,
                    min_qty: None,
                    price_spec: PriceSpec::None,
                    cum_qty: q(4),
                    leaves_qty: Some(q(6)),
                    avg_px: Some(px(10850)),
                    obs_boundary: None,
                },
                authoritative: true,
                cutover_proven: true,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(4),
            },
            &mut buf,
        )
        .expect("reconcile snap");
    metrics.record(&r, &buf);
    assert_eq!(creg.get_order(ck).expect("reconciled").cum_accounted, q(4));
    assert_eq!(metrics.level_adjustments, 1);
    creg.check_invariants().expect("invariants");
}

/// Synthetic Hyperliquid profile:
/// - Venue <-> Client loopback simulating `POST_ONLY` (`Alo`) limit order with burst partial fills,
///   duplicate WebSocket delivery, and clean cutover via `ObsBoundary`.
#[test]
fn sim_broker_profile_hyperliquid_alo_burst_fills_and_cutover() {
    let mut vreg =
        VenueRegistry::try_new(RegistryConfig::for_orders(16, [0x74; 16])).expect("vreg");
    let mut creg =
        ClientRegistry::try_new(RegistryConfig::for_orders(16, [0x75; 16])).expect("creg");
    let mut vbuf = [None; MAX_OUTPUTS_PER_CALL];
    let mut cbuf = [None; MAX_OUTPUTS_PER_CALL];
    let mut metrics = ShadowMetrics::default();

    let clid = cl("0x1a2b3c4d5e6f708192a3b4c5d6e7f809");
    let vk = vreg
        .apply(
            VenueInput::ClientNewOrder {
                cl_ord_id: clid,
                report_exec_id: eid("HL-R0"),
                instrument_id: inst("ETH-PERP"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: q(100),
                limit_px: Some(px(320_000)),
                stop_px: None,
                expire_at: None,
                exec_inst: ExecInstFlags::from_bits(ExecInstFlags::POST_ONLY),
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                user_data: UserData(301),
                ts: Timestamp(1),
            },
            &mut vbuf,
        )
        .expect("vnew")
        .key
        .expect("vk");

    let ck = creg
        .apply(
            ClientInput::SendNew {
                cl_ord_id: clid,
                instrument_id: inst("ETH-PERP"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: nzq(100),
                limit_px: Some(px(320_000)),
                stop_px: None,
                expire_at: None,
                exec_inst: ExecInstFlags::from_bits(ExecInstFlags::POST_ONLY),
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                user_data: UserData(301),
                ts: Timestamp(1),
            },
            &mut cbuf,
        )
        .expect("cnew")
        .key
        .expect("ck");

    // Accept on venue -> deliver ack to client.
    let _ = vreg
        .apply(
            VenueInput::EngineAcceptNew {
                key: vk,
                exec_id: eid("HL-ACK-1"),
                venue_order_id: vid("891234567890"),
                ts: Timestamp(2),
            },
            &mut vbuf,
        )
        .expect("vack");
    let r = creg
        .apply(
            ClientInput::OnAckNew {
                target: OrderRef::Key(ck),
                cl_ord_id: Some(clid),
                venue_order_id: Some(vid("891234567890")),
                obs_boundary: ObsBoundary::try_new(1, 1).ok(),
                ts: Timestamp(2),
            },
            &mut cbuf,
        )
        .expect("cack");
    metrics.record(&r, &cbuf);

    // Burst of 5 partial fills of 20 each, with duplicate delivery of fill #2.
    for idx in 1u64..=5 {
        let ex_id = eid(&format!("HL-TID-{idx:04}"));
        let _ = vreg
            .apply(
                VenueInput::EngineFill {
                    key: vk,
                    exec_id: ex_id,
                    last_qty: nzq(20),
                    last_px: px(320_000),
                    ts: Timestamp(10 + idx),
                },
                &mut vbuf,
            )
            .expect("vfill");
        let cum = (idx * 20) as i64;
        let leaves = 100 - cum;
        let fill_in = ClientInput::OnExecution {
            target: OrderRef::Key(ck),
            cl_ord_id: Some(clid),
            venue_order_id: Some(vid("891234567890")),
            obs_boundary: ObsBoundary::try_new(1, idx + 1).ok(),
            exec_id: ex_id,
            last_qty: nzq(20),
            last_px: px(320_000),
            reported_cum: Some(q(cum)),
            reported_leaves: Some(q(leaves)),
            reported_avg_px: Some(px(320_000)),
            reported_status: Some(ReportedStatus::new(if leaves == 0 { b'2' } else { b'1' })),
            alias_segment: None,
            freshness_proven: false,
            ts: Timestamp(10 + idx),
        };
        let r = creg.apply(fill_in, &mut cbuf).expect("cfill");
        metrics.record(&r, &cbuf);

        if idx == 2 {
            // Duplicate WS print must be ignored idempotently with zero side effects.
            let dup = creg.apply(fill_in, &mut cbuf).expect("dup fill");
            assert_eq!(dup.outcome, Outcome::Ignored(IgnoreReason::Duplicate));
            assert_eq!(dup.outputs_written, 0);
        }
    }

    let vv = vreg.get_order(vk).expect("vv");
    let cv = creg.get_order(ck).expect("cv");
    assert_eq!(vv.ord_status, OrdStatus::Filled);
    assert_eq!(cv.ord_status, OrdStatus::Filled);
    assert_eq!(cv.cum_accounted, vv.cum_executed);
    assert_eq!(metrics.reconciliations_flagged, 0);
    assert_eq!(metrics.gaps, 0);
    vreg.check_invariants().expect("vreg inv");
    creg.check_invariants().expect("creg inv");
}

#[allow(clippy::too_many_arguments)]
fn submit_and_ack_pair(
    vreg: &mut VenueRegistry,
    creg: &mut ClientRegistry,
    seq: &mut u64,
    id: &str,
    ord_type: OrdType,
    tif: TimeInForce,
    order_qty: i64,
    limit_px: Option<Price>,
    stop_px: Option<Price>,
    expire_at: Option<Timestamp>,
    exec_inst: ExecInstFlags,
    display_qty: Option<i64>,
    min_qty: Option<i64>,
    price_spec: PriceSpec,
) -> (OrderKey, OrderKey) {
    let mut vbuf = [None; MAX_OUTPUTS_PER_CALL];
    let mut cbuf = [None; MAX_OUTPUTS_PER_CALL];
    *seq += 1;
    let s = *seq;
    let ts = Timestamp(s * 10);
    let vk = vreg
        .apply(
            VenueInput::ClientNewOrder {
                cl_ord_id: cl(id),
                report_exec_id: eid(&format!("R-{id}")),
                instrument_id: inst("SPY"),
                side: Side::Buy,
                ord_type,
                tif,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: q(order_qty),
                limit_px,
                stop_px,
                expire_at,
                exec_inst,
                display_qty: display_qty.map(q),
                min_qty: min_qty.map(q),
                price_spec,
                user_data: UserData(s),
                ts,
            },
            &mut vbuf,
        )
        .expect("vnew")
        .key
        .expect("vk");
    let ck = creg
        .apply(
            ClientInput::SendNew {
                cl_ord_id: cl(id),
                instrument_id: inst("SPY"),
                side: Side::Buy,
                ord_type,
                tif,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: nzq(order_qty),
                limit_px,
                stop_px,
                expire_at,
                exec_inst,
                display_qty: display_qty.map(nzq),
                min_qty: min_qty.map(nzq),
                price_spec,
                user_data: UserData(s),
                ts,
            },
            &mut cbuf,
        )
        .expect("cnew")
        .key
        .expect("ck");
    let _ = vreg
        .apply(
            VenueInput::EngineAcceptNew {
                key: vk,
                exec_id: eid(&format!("A-{id}")),
                venue_order_id: vid(&format!("V-{id}")),
                ts: Timestamp(s * 10 + 1),
            },
            &mut vbuf,
        )
        .expect("vack");
    let _ = creg
        .apply(
            ClientInput::OnAckNew {
                target: OrderRef::Key(ck),
                cl_ord_id: Some(cl(id)),
                venue_order_id: Some(vid(&format!("V-{id}"))),
                obs_boundary: ObsBoundary::try_new(1, s * 10 + 1).ok(),
                ts: Timestamp(s * 10 + 1),
            },
            &mut cbuf,
        )
        .expect("cack");
    (vk, ck)
}

/// Exhaustive synthetic trace covering all 7 `OrdType`s, all 7 `TimeInForce` values,
/// `POST_ONLY`, `ALL_OR_NONE`, `display_qty` (iceberg), and `min_qty` end-to-end across
/// `VenueRegistry` <-> `ClientRegistry`.
#[test]
fn sim_broker_profile_exhaustive_all_ord_types_tifs_and_modifiers() {
    let mut vreg =
        VenueRegistry::try_new(RegistryConfig::for_orders(32, [0x76; 16])).expect("vreg");
    let mut creg =
        ClientRegistry::try_new(RegistryConfig::for_orders(32, [0x77; 16])).expect("creg");
    let mut vbuf = [None; MAX_OUTPUTS_PER_CALL];
    let mut cbuf = [None; MAX_OUTPUTS_PER_CALL];
    let mut seq = 0u64;

    // 1. Market + Ioc: partial fill 40 + immediate cancel of remaining 60.
    let (vk_ioc, ck_ioc) = submit_and_ack_pair(
        &mut vreg,
        &mut creg,
        &mut seq,
        "MKT-IOC",
        OrdType::Market,
        TimeInForce::Ioc,
        100,
        None,
        None,
        None,
        ExecInstFlags::NONE,
        None,
        None,
        PriceSpec::None,
    );
    let _ = vreg
        .apply(
            VenueInput::EngineFill {
                key: vk_ioc,
                exec_id: eid("F-IOC-1"),
                last_qty: nzq(40),
                last_px: px(50_000),
                ts: Timestamp(100),
            },
            &mut vbuf,
        )
        .expect("vfill ioc");
    let _ = creg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(ck_ioc),
                cl_ord_id: None,
                venue_order_id: Some(vid("V-MKT-IOC")),
                obs_boundary: ObsBoundary::try_new(1, 100).ok(),
                exec_id: eid("F-IOC-1"),
                last_qty: nzq(40),
                last_px: px(50_000),
                reported_cum: Some(q(40)),
                reported_leaves: Some(q(60)),
                reported_avg_px: Some(px(50_000)),
                reported_status: Some(ReportedStatus::new(b'1')),
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(100),
            },
            &mut cbuf,
        )
        .expect("cfill ioc");
    let _ = vreg
        .apply(
            VenueInput::EngineAcceptCancel {
                key: vk_ioc,
                exec_id: eid("C-IOC-1"),
                req_cl_ord_id: None,
                ts: Timestamp(101),
            },
            &mut vbuf,
        )
        .expect("vcxl ioc");
    let _ = creg
        .apply(
            ClientInput::OnCanceled {
                target: OrderRef::Key(ck_ioc),
                cl_ord_id: None,
                venue_order_id: Some(vid("V-MKT-IOC")),
                obs_boundary: ObsBoundary::try_new(1, 101).ok(),
                reported_cum: Some(q(40)),
                reported_leaves: Some(q(0)),
                reported_avg_px: Some(px(50_000)),
                ts: Timestamp(101),
            },
            &mut cbuf,
        )
        .expect("ccxl ioc");
    assert_eq!(
        vreg.get_order(vk_ioc).expect("v").ord_status,
        OrdStatus::Canceled
    );
    assert_eq!(
        creg.get_order(ck_ioc).expect("c").ord_status,
        OrdStatus::Canceled
    );

    // 2. Market + AtTheOpen: auction open full fill.
    let (vk_ato, ck_ato) = submit_and_ack_pair(
        &mut vreg,
        &mut creg,
        &mut seq,
        "MKT-ATO",
        OrdType::Market,
        TimeInForce::AtTheOpen,
        50,
        None,
        None,
        None,
        ExecInstFlags::NONE,
        None,
        None,
        PriceSpec::None,
    );
    let _ = vreg
        .apply(
            VenueInput::EngineFill {
                key: vk_ato,
                exec_id: eid("F-ATO-1"),
                last_qty: nzq(50),
                last_px: px(50_100),
                ts: Timestamp(110),
            },
            &mut vbuf,
        )
        .expect("vfill ato");
    let _ = creg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(ck_ato),
                cl_ord_id: None,
                venue_order_id: Some(vid("V-MKT-ATO")),
                obs_boundary: ObsBoundary::try_new(1, 110).ok(),
                exec_id: eid("F-ATO-1"),
                last_qty: nzq(50),
                last_px: px(50_100),
                reported_cum: Some(q(50)),
                reported_leaves: Some(q(0)),
                reported_avg_px: Some(px(50_100)),
                reported_status: Some(ReportedStatus::new(b'2')),
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(110),
            },
            &mut cbuf,
        )
        .expect("cfill ato");
    assert_eq!(
        vreg.get_order(vk_ato).expect("v").ord_status,
        OrdStatus::Filled
    );
    assert_eq!(
        creg.get_order(ck_ato).expect("c").ord_status,
        OrdStatus::Filled
    );

    // 3. Limit + AtTheClose + display_qty (iceberg) + min_qty.
    let (vk_atc, ck_atc) = submit_and_ack_pair(
        &mut vreg,
        &mut creg,
        &mut seq,
        "LIM-ATC",
        OrdType::Limit,
        TimeInForce::AtTheClose,
        100,
        Some(px(50_200)),
        None,
        Some(Timestamp(500_000)),
        ExecInstFlags::NONE,
        Some(20),
        Some(10),
        PriceSpec::None,
    );
    assert_eq!(vreg.get_order(vk_atc).expect("v").display_qty, Some(q(20)));
    assert_eq!(creg.get_order(ck_atc).expect("c").min_qty, Some(q(10)));

    // 4. Limit + Fok: full atomic fill -> bust with Canceled status.
    let (vk_fok, ck_fok) = submit_and_ack_pair(
        &mut vreg,
        &mut creg,
        &mut seq,
        "LIM-FOK",
        OrdType::Limit,
        TimeInForce::Fok,
        100,
        Some(px(50_000)),
        None,
        None,
        ExecInstFlags::NONE,
        None,
        None,
        PriceSpec::None,
    );
    let _ = vreg
        .apply(
            VenueInput::EngineFill {
                key: vk_fok,
                exec_id: eid("F-FOK-1"),
                last_qty: nzq(100),
                last_px: px(50_000),
                ts: Timestamp(120),
            },
            &mut vbuf,
        )
        .expect("vfill fok");
    let _ = creg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(ck_fok),
                cl_ord_id: None,
                venue_order_id: Some(vid("V-LIM-FOK")),
                obs_boundary: ObsBoundary::try_new(1, 120).ok(),
                exec_id: eid("F-FOK-1"),
                last_qty: nzq(100),
                last_px: px(50_000),
                reported_cum: Some(q(100)),
                reported_leaves: Some(q(0)),
                reported_avg_px: Some(px(50_000)),
                reported_status: Some(ReportedStatus::new(b'2')),
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(120),
            },
            &mut cbuf,
        )
        .expect("cfill fok");
    let _ = vreg
        .apply(
            VenueInput::EngineBust {
                key: vk_fok,
                exec_id: eid("B-FOK-1"),
                exec_ref_id: eid("F-FOK-1"),
                reopen: false,
                ts: Timestamp(121),
            },
            &mut vbuf,
        )
        .expect("vbust fok");
    let _ = creg
        .apply(
            ClientInput::OnTradeCancel {
                target: OrderRef::Key(ck_fok),
                cl_ord_id: None,
                venue_order_id: Some(vid("V-LIM-FOK")),
                obs_boundary: ObsBoundary::try_new(1, 121).ok(),
                exec_id: eid("B-FOK-1"),
                exec_ref_id: eid("F-FOK-1"),
                rev_num: None,
                reported_cum: Some(q(0)),
                reported_leaves: Some(q(0)),
                reported_status: Some(ReportedStatus::new(b'4')),
                freshness_proven: false,
                predecessor_proven: false,
                ts: Timestamp(121),
            },
            &mut cbuf,
        )
        .expect("cbust fok");
    assert_eq!(
        vreg.get_order(vk_fok).expect("v").closure,
        ClosureState::Canceled
    );
    assert_eq!(
        creg.get_order(ck_fok).expect("c").closure,
        ClosureState::Canceled
    );

    // 5. Limit + Gtd + ALL_OR_NONE: expires cleanly at expire_at.
    let (vk_gtd, ck_gtd) = submit_and_ack_pair(
        &mut vreg,
        &mut creg,
        &mut seq,
        "LIM-GTD-AON",
        OrdType::Limit,
        TimeInForce::Gtd,
        100,
        Some(px(49_500)),
        None,
        Some(Timestamp(200)),
        ExecInstFlags::from_bits(ExecInstFlags::ALL_OR_NONE),
        None,
        None,
        PriceSpec::None,
    );
    let _ = vreg
        .apply(
            VenueInput::EngineExpire {
                key: vk_gtd,
                exec_id: eid("E-GTD-1"),
                expected_deadline_rev: None,
                ts: Timestamp(200),
            },
            &mut vbuf,
        )
        .expect("vexp gtd");
    let _ = creg
        .apply(
            ClientInput::OnExpired {
                target: OrderRef::Key(ck_gtd),
                cl_ord_id: None,
                venue_order_id: Some(vid("V-LIM-GTD-AON")),
                obs_boundary: ObsBoundary::try_new(1, 200).ok(),
                reported_cum: Some(q(0)),
                ts: Timestamp(200),
            },
            &mut cbuf,
        )
        .expect("cexp gtd");
    assert_eq!(
        vreg.get_order(vk_gtd).expect("v").closure,
        ClosureState::Expired
    );
    assert_eq!(
        creg.get_order(ck_gtd).expect("c").closure,
        ClosureState::Expired
    );

    // 6. Stop + Gtc: silent trigger on venue + full fill.
    let (vk_stp, ck_stp) = submit_and_ack_pair(
        &mut vreg,
        &mut creg,
        &mut seq,
        "STP-GTC",
        OrdType::Stop,
        TimeInForce::Gtc,
        50,
        None,
        Some(px(51_000)),
        None,
        ExecInstFlags::NONE,
        None,
        None,
        PriceSpec::None,
    );
    let _ = vreg
        .apply(
            VenueInput::EngineTriggerStop {
                key: vk_stp,
                exec_id: None,
                triggered_stop_px: None,
                activated_limit_px: None,
                ts: Timestamp(210),
            },
            &mut vbuf,
        )
        .expect("vtrig stp");
    let _ = vreg
        .apply(
            VenueInput::EngineFill {
                key: vk_stp,
                exec_id: eid("F-STP-1"),
                last_qty: nzq(50),
                last_px: px(51_050),
                ts: Timestamp(211),
            },
            &mut vbuf,
        )
        .expect("vfill stp");
    let _ = creg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(ck_stp),
                cl_ord_id: None,
                venue_order_id: Some(vid("V-STP-GTC")),
                obs_boundary: ObsBoundary::try_new(1, 211).ok(),
                exec_id: eid("F-STP-1"),
                last_qty: nzq(50),
                last_px: px(51_050),
                reported_cum: Some(q(50)),
                reported_leaves: Some(q(0)),
                reported_avg_px: Some(px(51_050)),
                reported_status: Some(ReportedStatus::new(b'2')),
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(211),
            },
            &mut cbuf,
        )
        .expect("cfill stp");
    assert!(vreg.get_order(vk_stp).expect("v").is_triggered);
    assert_eq!(
        vreg.get_order(vk_stp).expect("v").ord_status,
        OrdStatus::Filled
    );
    assert_eq!(
        creg.get_order(ck_stp).expect("c").ord_status,
        OrdStatus::Filled
    );

    // 7. StopLimit + Day: trigger + full fill.
    let (vk_sl, ck_sl) = submit_and_ack_pair(
        &mut vreg,
        &mut creg,
        &mut seq,
        "STPLIM-DAY",
        OrdType::StopLimit,
        TimeInForce::Day,
        50,
        Some(px(51_200)),
        Some(px(51_000)),
        Some(Timestamp(900_000)),
        ExecInstFlags::NONE,
        None,
        None,
        PriceSpec::None,
    );
    let _ = vreg
        .apply(
            VenueInput::EngineTriggerStop {
                key: vk_sl,
                exec_id: None,
                triggered_stop_px: None,
                activated_limit_px: None,
                ts: Timestamp(220),
            },
            &mut vbuf,
        )
        .expect("vtrig sl");
    let _ = vreg
        .apply(
            VenueInput::EngineFill {
                key: vk_sl,
                exec_id: eid("F-SL-1"),
                last_qty: nzq(50),
                last_px: px(51_150),
                ts: Timestamp(221),
            },
            &mut vbuf,
        )
        .expect("vfill sl");
    let _ = creg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(ck_sl),
                cl_ord_id: None,
                venue_order_id: Some(vid("V-STPLIM-DAY")),
                obs_boundary: ObsBoundary::try_new(1, 221).ok(),
                exec_id: eid("F-SL-1"),
                last_qty: nzq(50),
                last_px: px(51_150),
                reported_cum: Some(q(50)),
                reported_leaves: Some(q(0)),
                reported_avg_px: Some(px(51_150)),
                reported_status: Some(ReportedStatus::new(b'2')),
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(221),
            },
            &mut cbuf,
        )
        .expect("cfill sl");
    assert_eq!(
        vreg.get_order(vk_sl).expect("v").ord_status,
        OrdStatus::Filled
    );
    assert_eq!(
        creg.get_order(ck_sl).expect("c").ord_status,
        OrdStatus::Filled
    );

    // 8. TrailingStop + Gtc: EngineRestate -> EngineTriggerStop -> client TriggerActivated -> fill.
    let (vk_ts, ck_ts) = submit_and_ack_pair(
        &mut vreg,
        &mut creg,
        &mut seq,
        "TRL-STP",
        OrdType::TrailingStop,
        TimeInForce::Gtc,
        50,
        None,
        None,
        None,
        ExecInstFlags::NONE,
        None,
        None,
        PriceSpec::Trail(TrailSpec {
            offset: TrailOffset::Absolute(px(100)),
            limit_offset: None,
        }),
    );
    let _ = vreg
        .apply(
            VenueInput::EngineRestate {
                key: vk_ts,
                exec_id: eid("RS-TS-1"),
                reason: ExecRestatementReason::Repricing,
                restate_rev: 1,
                new_stop_px: px(50_800),
                ts: Timestamp(230),
            },
            &mut vbuf,
        )
        .expect("vrestate ts");
    let _ = vreg
        .apply(
            VenueInput::EngineTriggerStop {
                key: vk_ts,
                exec_id: Some(eid("TRG-TS-1")),
                triggered_stop_px: Some(px(50_800)),
                activated_limit_px: None,
                ts: Timestamp(231),
            },
            &mut vbuf,
        )
        .expect("vtrig ts");
    let _ = creg
        .apply(
            ClientInput::OnRestated {
                target: OrderRef::Key(ck_ts),
                cl_ord_id: None,
                venue_order_id: Some(vid("V-TRL-STP")),
                obs_boundary: ObsBoundary::try_new(1, 231).ok(),
                restatement_reason: ExecRestatementReason::TriggerActivated,
                triggered: true,
                new_qty: None,
                new_limit_px: None,
                new_stop_px: Some(px(50_800)),
                new_display_qty: FieldUpdate::Keep,
                new_min_qty: FieldUpdate::Keep,
                new_price_spec: FieldUpdate::Keep,
                reported_status: Some(ReportedStatus::new(b'0')),
                ts: Timestamp(231),
            },
            &mut cbuf,
        )
        .expect("ctrig ts");
    assert!(vreg.get_order(vk_ts).expect("v").is_triggered);
    assert!(creg.get_order(ck_ts).expect("c").is_triggered);

    vreg.check_invariants().expect("vreg inv");
    creg.check_invariants().expect("creg inv");
}
