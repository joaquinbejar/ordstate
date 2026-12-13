//! Comprehensive v0.2.0 test suite covering:
//! - Auction TIFs (`AtTheOpen`, `AtTheClose`) with optional effective `expire_at`
//! - Execution modifiers (`POST_ONLY`, `ALL_OR_NONE`, `display_qty`, `min_qty`)
//! - Trailing (`TrailingStop`, `TrailingStopLimit`) & `Pegged` order types
//! - `EngineRestate` monotonic revision guard (`A -> B -> A` and post-trigger stale)
//! - Deferred tri-state `FieldUpdate` resolution & replace races
//! - Client loopback trigger visibility, rollback guard, and anomalies
//! - Replay schema v1, v0 rejection (`UnsupportedSchemaVersion`), and export/import round-trip.

#![cfg(all(feature = "venue", feature = "client"))]

use ordstate_core::prelude::*;
use ordstate_core::replay::codec::{
    MAX_RECORD_BYTES, PERSPECTIVE_CLIENT, PERSPECTIVE_VENUE, REPLAY_SCHEMA_VERSION,
    decode_client_input, decode_venue_input, encode_client_input, encode_venue_input,
};

fn cl(s: &str) -> ClOrdId {
    ClOrdId::try_new(s.as_bytes()).expect("cl")
}
fn ex(s: &str) -> ExecId {
    ExecId::try_new(s.as_bytes()).expect("exec")
}
fn vid(s: &str) -> VenueOrderId {
    VenueOrderId::try_new(s.as_bytes()).expect("vid")
}
fn inst(s: &str) -> InstrumentId {
    InstrumentId::try_new(s.as_bytes()).expect("inst")
}
fn px(m: i64) -> Price {
    Price::try_new(m, 2).expect("px")
}
fn qty(m: i64) -> Qty {
    Qty::try_new(m, 0).expect("qty")
}
fn nz_qty(m: i64) -> NonZeroQty {
    NonZeroQty::try_new(m, 0).expect("nz_qty")
}

#[test]
fn test_v02_exhaustive_validation_matrix() {
    let mut reg = VenueRegistry::try_new(RegistryConfig::for_orders(64, [0x22; 16])).expect("reg");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];
    let mut n = 0u32;

    let mut submit = |ord_type: OrdType,
                      tif: TimeInForce,
                      limit_px: Option<Price>,
                      stop_px: Option<Price>,
                      expire_at: Option<Timestamp>,
                      exec_inst: ExecInstFlags,
                      display_qty: Option<Qty>,
                      min_qty: Option<Qty>,
                      price_spec: PriceSpec|
     -> Result<ApplyResult, OrdstateError> {
        n += 1;
        reg.apply(
            VenueInput::ClientNewOrder {
                cl_ord_id: cl(&format!("M-{n}")),
                report_exec_id: ex(&format!("R-{n}")),
                instrument_id: inst("AAPL"),
                side: Side::Buy,
                ord_type,
                tif,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: qty(100),
                limit_px,
                stop_px,
                expire_at,
                exec_inst,
                display_qty,
                min_qty,
                price_spec,
                user_data: UserData(0),
                ts: Timestamp(u64::from(n)),
            },
            &mut buf,
        )
    };

    // 1. Auction TIFs: OPG / CLO accept both None and Some(expire_at).
    for tif in [TimeInForce::AtTheOpen, TimeInForce::AtTheClose] {
        let r1 = submit(
            OrdType::Market,
            tif,
            None,
            None,
            None,
            ExecInstFlags::NONE,
            None,
            None,
            PriceSpec::None,
        )
        .expect("auction market without expire_at");
        assert!(r1.key.is_some());

        let r2 = submit(
            OrdType::Limit,
            tif,
            Some(px(15000)),
            None,
            Some(Timestamp(999_000)),
            ExecInstFlags::NONE,
            None,
            None,
            PriceSpec::None,
        )
        .expect("auction limit with effective expire_at");
        assert!(r2.key.is_some());
    }

    // 2. ExecInst unknown bits rejected on commands.
    let r_unk = submit(
        OrdType::Limit,
        TimeInForce::Gtc,
        Some(px(15000)),
        None,
        None,
        ExecInstFlags::from_bits(1 << 31),
        None,
        None,
        PriceSpec::None,
    )
    .expect("rejected new emits EmitExecReport");
    assert!(r_unk.key.is_none());

    // 3. POST_ONLY rejected on Market/Stop/TrailingStop, accepted on Limit/Pegged.
    for ot in [OrdType::Market, OrdType::Stop, OrdType::TrailingStop] {
        let (lp, sp, spec) = match ot {
            OrdType::Market => (None, None, PriceSpec::None),
            OrdType::Stop => (None, Some(px(14900)), PriceSpec::None),
            OrdType::TrailingStop => (
                None,
                None,
                PriceSpec::Trail(TrailSpec {
                    offset: TrailOffset::Bps(100),
                    limit_offset: None,
                }),
            ),
            _ => unreachable!(),
        };
        let r = submit(
            ot,
            TimeInForce::Gtc,
            lp,
            sp,
            None,
            ExecInstFlags::from_bits(ExecInstFlags::POST_ONLY),
            None,
            None,
            spec,
        )
        .expect("reject");
        assert!(r.key.is_none(), "POST_ONLY must reject {ot:?}");
    }

    let r_po_lim = submit(
        OrdType::Limit,
        TimeInForce::Gtc,
        Some(px(15000)),
        None,
        None,
        ExecInstFlags::from_bits(ExecInstFlags::POST_ONLY),
        None,
        None,
        PriceSpec::None,
    )
    .expect("post_only limit");
    assert!(r_po_lim.key.is_some());

    // 4. ALL_OR_NONE rejected with IOC/FOK, rejected with display_qty, accepted with GTC.
    for tif in [TimeInForce::Ioc, TimeInForce::Fok] {
        let r = submit(
            OrdType::Limit,
            tif,
            Some(px(15000)),
            None,
            None,
            ExecInstFlags::from_bits(ExecInstFlags::ALL_OR_NONE),
            None,
            None,
            PriceSpec::None,
        )
        .expect("reject");
        assert!(r.key.is_none(), "ALL_OR_NONE must reject {tif:?}");
    }
    let r_aon_iceberg = submit(
        OrdType::Limit,
        TimeInForce::Gtc,
        Some(px(15000)),
        None,
        None,
        ExecInstFlags::from_bits(ExecInstFlags::ALL_OR_NONE),
        Some(qty(25)),
        None,
        PriceSpec::None,
    )
    .expect("reject");
    assert!(r_aon_iceberg.key.is_none());

    // 5. TrailOffset::Bps bounds: 0 and 10_000 rejected; 1 and 9_999 accepted.
    for bad_bps in [0u32, 10_000u32] {
        let r = submit(
            OrdType::TrailingStop,
            TimeInForce::Gtc,
            None,
            None,
            None,
            ExecInstFlags::NONE,
            None,
            None,
            PriceSpec::Trail(TrailSpec {
                offset: TrailOffset::Bps(bad_bps),
                limit_offset: None,
            }),
        )
        .expect("reject");
        assert!(r.key.is_none(), "bps {bad_bps} must be rejected");
    }
    for good_bps in [1u32, 9_999u32] {
        let r = submit(
            OrdType::TrailingStop,
            TimeInForce::Gtc,
            None,
            None,
            None,
            ExecInstFlags::NONE,
            None,
            None,
            PriceSpec::Trail(TrailSpec {
                offset: TrailOffset::Bps(good_bps),
                limit_offset: None,
            }),
        )
        .expect("accept");
        assert!(r.key.is_some(), "bps {good_bps} must be accepted");
    }

    // 6. Pegged order with optional cap/floor limit_px and offset.
    let r_peg = submit(
        OrdType::Pegged,
        TimeInForce::Gtc,
        Some(px(15100)),
        None,
        None,
        ExecInstFlags::from_bits(ExecInstFlags::POST_ONLY),
        Some(qty(20)),
        Some(qty(10)),
        PriceSpec::Peg(PegSpec {
            ref_price: PegRefPrice::Midpoint,
            offset: Some(px(-5)),
        }),
    )
    .expect("pegged");
    assert!(r_peg.key.is_some());

    // 7. display_qty > order_qty and min_qty > order_qty rejected.
    let r_bad_disp = submit(
        OrdType::Limit,
        TimeInForce::Gtc,
        Some(px(15000)),
        None,
        None,
        ExecInstFlags::NONE,
        Some(qty(101)),
        None,
        PriceSpec::None,
    )
    .expect("reject");
    assert!(r_bad_disp.key.is_none());

    let r_bad_min = submit(
        OrdType::Limit,
        TimeInForce::Gtc,
        Some(px(15000)),
        None,
        None,
        ExecInstFlags::NONE,
        None,
        Some(qty(101)),
        PriceSpec::None,
    )
    .expect("reject");
    assert!(r_bad_min.key.is_none());
}

#[test]
fn test_v02_all_or_none_partial_closure_guard_venue_and_client() {
    let cfg = RegistryConfig::for_orders(8, [0x33; 16]);
    let mut vreg = VenueRegistry::try_new(cfg).expect("vreg");
    let mut creg = ClientRegistry::try_new(cfg).expect("creg");
    let mut vbuf = [None; MAX_OUTPUTS_PER_CALL];
    let mut cbuf = [None; MAX_OUTPUTS_PER_CALL];

    // Venue: AON order admitted, accepted, partially filled (multi-print allowed), then cancel/expire rejected.
    let vk = vreg
        .apply(
            VenueInput::ClientNewOrder {
                cl_ord_id: cl("AON-1"),
                report_exec_id: ex("R-1"),
                instrument_id: inst("AAPL"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Day,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: qty(100),
                limit_px: Some(px(15000)),
                stop_px: None,
                expire_at: Some(Timestamp(1000)),
                exec_inst: ExecInstFlags::from_bits(ExecInstFlags::ALL_OR_NONE),
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                user_data: UserData(0),
                ts: Timestamp(1),
            },
            &mut vbuf,
        )
        .expect("new")
        .key
        .expect("key");

    let _ = vreg
        .apply(
            VenueInput::EngineAcceptNew {
                key: vk,
                exec_id: ex("A-1"),
                venue_order_id: vid("V-1"),
                ts: Timestamp(2),
            },
            &mut vbuf,
        )
        .expect("accept");

    let _ = vreg
        .apply(
            VenueInput::EngineFill {
                key: vk,
                exec_id: ex("F-1"),
                last_qty: nz_qty(40),
                last_px: px(15000),
                ts: Timestamp(3),
            },
            &mut vbuf,
        )
        .expect("partial fill 1");

    // Partial closure via cancel or expire MUST fail with AllOrNonePartialClosure!
    let cxl_err = vreg
        .apply(
            VenueInput::EngineAcceptCancel {
                key: vk,
                exec_id: ex("C-1"),
                req_cl_ord_id: None,
                ts: Timestamp(4),
            },
            &mut vbuf,
        )
        .expect_err("aon cancel after partial fill must fail");
    assert_eq!(
        cxl_err,
        OrdstateError::Transition(TransitionError::AllOrNonePartialClosure)
    );

    let exp_err = vreg
        .apply(
            VenueInput::EngineExpire {
                key: vk,
                exec_id: ex("E-1"),
                expected_deadline_rev: None,
                ts: Timestamp(1000),
            },
            &mut vbuf,
        )
        .expect_err("aon expire after partial fill must fail");
    assert_eq!(
        exp_err,
        OrdstateError::Transition(TransitionError::AllOrNonePartialClosure)
    );

    // Completing the remaining 60 in a second print succeeds cleanly!
    let _ = vreg
        .apply(
            VenueInput::EngineFill {
                key: vk,
                exec_id: ex("F-2"),
                last_qty: nz_qty(60),
                last_px: px(15000),
                ts: Timestamp(5),
            },
            &mut vbuf,
        )
        .expect("completing fill 2");
    assert_eq!(vreg.get_order(vk).expect("v").ord_status, OrdStatus::Filled);

    // Client: absorbs partial cancel on AON order and emits AllOrNonePartialClosure anomaly.
    let ck = creg
        .apply(
            ClientInput::SendNew {
                cl_ord_id: cl("AON-C1"),
                instrument_id: inst("AAPL"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: nz_qty(100),
                limit_px: Some(px(15000)),
                stop_px: None,
                expire_at: None,
                exec_inst: ExecInstFlags::from_bits(ExecInstFlags::ALL_OR_NONE),
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                user_data: UserData(0),
                ts: Timestamp(1),
            },
            &mut cbuf,
        )
        .expect("cnew")
        .key
        .expect("ck");

    let _ = creg
        .apply(
            ClientInput::OnAckNew {
                target: OrderRef::Key(ck),
                cl_ord_id: Some(cl("AON-C1")),
                venue_order_id: Some(vid("VC-1")),
                obs_boundary: ObsBoundary::try_new(1, 1).ok(),
                ts: Timestamp(2),
            },
            &mut cbuf,
        )
        .expect("ack");

    let _ = creg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(ck),
                cl_ord_id: Some(cl("AON-C1")),
                venue_order_id: Some(vid("VC-1")),
                obs_boundary: ObsBoundary::try_new(1, 2).ok(),
                exec_id: ex("CF-1"),
                last_qty: nz_qty(40),
                last_px: px(15000),
                reported_cum: Some(qty(40)),
                reported_leaves: Some(qty(60)),
                reported_avg_px: Some(px(15000)),
                reported_status: Some(ReportedStatus::new(b'1')),
                alias_segment: None,
                freshness_proven: true,
                ts: Timestamp(3),
            },
            &mut cbuf,
        )
        .expect("fill");

    let cres = creg
        .apply(
            ClientInput::OnCanceled {
                target: OrderRef::Key(ck),
                cl_ord_id: Some(cl("AON-C1")),
                venue_order_id: Some(vid("VC-1")),
                obs_boundary: ObsBoundary::try_new(1, 3).ok(),
                reported_cum: Some(qty(40)),
                reported_leaves: Some(qty(0)),
                reported_avg_px: Some(px(15000)),
                ts: Timestamp(4),
            },
            &mut cbuf,
        )
        .expect("canceled");
    assert!(
        cbuf[..cres.outputs_written]
            .iter()
            .flatten()
            .any(|o| matches!(o, ClientOutput::AllOrNonePartialClosure { .. }))
    );
}

#[test]
fn test_v02_trailing_stop_limit_restate_aba_trigger_replace_races_and_client_loopback() {
    let cfg = RegistryConfig::for_orders(8, [0x44; 16]);
    let mut vreg = VenueRegistry::try_new(cfg).expect("vreg");
    let mut creg = ClientRegistry::try_new(cfg).expect("creg");
    let mut vbuf = [None; MAX_OUTPUTS_PER_CALL];
    let mut cbuf = [None; MAX_OUTPUTS_PER_CALL];
    let mut replay_log: Vec<Vec<u8>> = Vec::new();

    let trail_spec = PriceSpec::Trail(TrailSpec {
        offset: TrailOffset::Absolute(px(200)),
        limit_offset: Some(px(50)),
    });

    // 1. Client SendNew -> Venue ClientNewOrder
    let ck = creg
        .apply(
            ClientInput::SendNew {
                cl_ord_id: cl("TSL-1"),
                instrument_id: inst("NVDA"),
                side: Side::Sell,
                ord_type: OrdType::TrailingStopLimit,
                tif: TimeInForce::Gtc,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: nz_qty(100),
                limit_px: None,
                stop_px: None,
                expire_at: None,
                exec_inst: ExecInstFlags::NONE,
                display_qty: None,
                min_qty: None,
                price_spec: trail_spec,
                user_data: UserData(77),
                ts: Timestamp(1),
            },
            &mut cbuf,
        )
        .expect("cnew")
        .key
        .expect("ck");

    let vk = vreg
        .apply(
            VenueInput::ClientNewOrder {
                cl_ord_id: cl("TSL-1"),
                report_exec_id: ex("R-1"),
                instrument_id: inst("NVDA"),
                side: Side::Sell,
                ord_type: OrdType::TrailingStopLimit,
                tif: TimeInForce::Gtc,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: qty(100),
                limit_px: None,
                stop_px: None,
                expire_at: None,
                exec_inst: ExecInstFlags::NONE,
                display_qty: None,
                min_qty: None,
                price_spec: trail_spec,
                user_data: UserData(77),
                ts: Timestamp(1),
            },
            &mut vbuf,
        )
        .expect("vnew")
        .key
        .expect("vk");
    replay_log.push(vreg.last_record().to_vec());

    let _ = vreg
        .apply(
            VenueInput::EngineAcceptNew {
                key: vk,
                exec_id: ex("A-1"),
                venue_order_id: vid("V-TSL-1"),
                ts: Timestamp(2),
            },
            &mut vbuf,
        )
        .expect("vack");
    replay_log.push(vreg.last_record().to_vec());

    let _ = creg
        .apply(
            ClientInput::OnAckNew {
                target: OrderRef::Key(ck),
                cl_ord_id: Some(cl("TSL-1")),
                venue_order_id: Some(vid("V-TSL-1")),
                obs_boundary: ObsBoundary::try_new(1, 1).ok(),
                ts: Timestamp(2),
            },
            &mut cbuf,
        )
        .expect("cack");

    // 2. Replace race: stage replace (qty=150, Keep stop_px & price_spec), THEN EngineRestate A -> B -> A!
    let _ = vreg
        .apply(
            VenueInput::ClientReplaceRequest {
                cl_ord_id: cl("TSL-2"),
                orig_cl_ord_id: cl("TSL-1"),
                report_exec_id: ex("RR-2"),
                new_qty: qty(150),
                new_limit_px: FieldUpdate::Keep,
                new_stop_px: FieldUpdate::Keep,
                new_expire_at: FieldUpdate::Keep,
                new_display_qty: FieldUpdate::Keep,
                new_min_qty: FieldUpdate::Keep,
                new_price_spec: FieldUpdate::Keep,
                ts: Timestamp(3),
            },
            &mut vbuf,
        )
        .expect("stage replace");
    replay_log.push(vreg.last_record().to_vec());

    // restate_rev = 0 must be rejected as ValidationError.
    let rev0_err = vreg
        .apply(
            VenueInput::EngineRestate {
                key: vk,
                exec_id: ex("RS-0"),
                reason: ExecRestatementReason::BrokerOption,
                restate_rev: 0,
                new_stop_px: px(10000),
                ts: Timestamp(4),
            },
            &mut vbuf,
        )
        .expect_err("restate_rev 0 rejected");
    assert!(matches!(rev0_err, OrdstateError::Validation { .. }));

    // A: restate_rev = 1, stop = 100.00
    let r_a = vreg
        .apply(
            VenueInput::EngineRestate {
                key: vk,
                exec_id: ex("RS-1"),
                reason: ExecRestatementReason::BrokerOption,
                restate_rev: 1,
                new_stop_px: px(10000),
                ts: Timestamp(5),
            },
            &mut vbuf,
        )
        .expect("restate A");
    assert_eq!(r_a.outcome, Outcome::Applied);
    assert_eq!(vreg.get_order(vk).expect("v").stop_px, Some(px(10000)));
    replay_log.push(vreg.last_record().to_vec());

    // B: restate_rev = 2, stop = 105.00
    let r_b = vreg
        .apply(
            VenueInput::EngineRestate {
                key: vk,
                exec_id: ex("RS-2"),
                reason: ExecRestatementReason::BrokerOption,
                restate_rev: 2,
                new_stop_px: px(10500),
                ts: Timestamp(6),
            },
            &mut vbuf,
        )
        .expect("restate B");
    assert_eq!(r_b.outcome, Outcome::Applied);
    assert_eq!(vreg.get_order(vk).expect("v").stop_px, Some(px(10500)));
    replay_log.push(vreg.last_record().to_vec());

    // A retried (A -> B -> A): restate_rev = 1 -> Ignored(Stale), stop stays 105.00!
    let r_a2 = vreg
        .apply(
            VenueInput::EngineRestate {
                key: vk,
                exec_id: ex("RS-1"),
                reason: ExecRestatementReason::BrokerOption,
                restate_rev: 1,
                new_stop_px: px(10000),
                ts: Timestamp(7),
            },
            &mut vbuf,
        )
        .expect("restate A retry");
    assert_eq!(r_a2.outcome, Outcome::Ignored(IgnoreReason::Stale));
    assert_eq!(vreg.get_order(vk).expect("v").stop_px, Some(px(10500)));
    replay_log.push(vreg.last_record().to_vec());

    // Now accept the replace: deferred Keep MUST preserve stop_px = 105.00!
    let _ = vreg
        .apply(
            VenueInput::EngineAcceptReplace {
                key: vk,
                exec_id: ex("AR-2"),
                req_cl_ord_id: cl("TSL-2"),
                new_venue_order_id: None,
                ts: Timestamp(8),
            },
            &mut vbuf,
        )
        .expect("accept replace");
    replay_log.push(vreg.last_record().to_vec());
    let v_after_rpl = vreg.get_order(vk).expect("v");
    assert_eq!(v_after_rpl.order_qty, qty(150));
    assert_eq!(v_after_rpl.stop_px, Some(px(10500)));

    // 3. Replace race #2: stage replace modifying TrailSpec -> trigger fires -> EngineAcceptReplace fails -> EngineRejectReplace clears pending!
    let _ = vreg
        .apply(
            VenueInput::ClientReplaceRequest {
                cl_ord_id: cl("TSL-3"),
                orig_cl_ord_id: cl("TSL-2"),
                report_exec_id: ex("RR-3"),
                new_qty: qty(150),
                new_limit_px: FieldUpdate::Keep,
                new_stop_px: FieldUpdate::Keep,
                new_expire_at: FieldUpdate::Keep,
                new_display_qty: FieldUpdate::Keep,
                new_min_qty: FieldUpdate::Keep,
                new_price_spec: FieldUpdate::Set(PriceSpec::Trail(TrailSpec {
                    offset: TrailOffset::Bps(150),
                    limit_offset: Some(px(25)),
                })),
                ts: Timestamp(9),
            },
            &mut vbuf,
        )
        .expect("stage replace 3");
    replay_log.push(vreg.last_record().to_vec());

    // Trigger fires with activated_limit_px = 104.50
    let trig_res = vreg
        .apply(
            VenueInput::EngineTriggerStop {
                key: vk,
                exec_id: Some(ex("TRIG-1")),
                triggered_stop_px: Some(px(10500)),
                activated_limit_px: Some(px(10450)),
                ts: Timestamp(10),
            },
            &mut vbuf,
        )
        .expect("trigger");
    replay_log.push(vreg.last_record().to_vec());
    assert_eq!(trig_res.outcome, Outcome::Applied);
    assert_eq!(trig_res.outputs_written, 2);

    // Verify both StopTriggered and EmitExecReport(Restated, TriggerActivated) emitted!
    let mut saw_stop_triggered = false;
    let mut trig_terms: Option<EventTerms> = None;
    for out in vbuf[..trig_res.outputs_written].iter().flatten() {
        match out {
            VenueOutput::StopTriggered { .. } => saw_stop_triggered = true,
            VenueOutput::EmitExecReport {
                exec_type,
                restatement_reason,
                event_terms,
                ..
            } => {
                assert_eq!(*exec_type, ExecType::Restated);
                assert_eq!(
                    *restatement_reason,
                    Some(ExecRestatementReason::TriggerActivated)
                );
                trig_terms = *event_terms;
            }
            _ => {}
        }
    }
    assert!(saw_stop_triggered);
    let terms = trig_terms.expect("event_terms on trigger report");
    assert!(terms.is_triggered);
    assert_eq!(terms.stop_px, Some(px(10500)));
    assert_eq!(terms.limit_px, Some(px(10450)));

    // Post-trigger stale restate (rev=1 <= 2) MUST return Ignored(Stale), NOT InvalidTransition!
    let post_trig_stale = vreg
        .apply(
            VenueInput::EngineRestate {
                key: vk,
                exec_id: ex("RS-1"),
                reason: ExecRestatementReason::BrokerOption,
                restate_rev: 1,
                new_stop_px: px(10000),
                ts: Timestamp(11),
            },
            &mut vbuf,
        )
        .expect("stale post-trigger restate");
    assert_eq!(
        post_trig_stale.outcome,
        Outcome::Ignored(IgnoreReason::Stale)
    );
    replay_log.push(vreg.last_record().to_vec());

    // Post-trigger fresh restate (rev=3 > 2) MUST return Err(InvalidTransition)!
    let post_trig_fresh = vreg
        .apply(
            VenueInput::EngineRestate {
                key: vk,
                exec_id: ex("RS-3"),
                reason: ExecRestatementReason::BrokerOption,
                restate_rev: 3,
                new_stop_px: px(10600),
                ts: Timestamp(12),
            },
            &mut vbuf,
        )
        .expect_err("fresh post-trigger restate fails");
    assert!(matches!(
        post_trig_fresh,
        OrdstateError::Transition(TransitionError::InvalidTransition { .. })
    ));

    // EngineAcceptReplace of TSL-3 (which tried to change TrailSpec) MUST fail and leave PendingReplace in flight!
    let accept_rpl_err = vreg
        .apply(
            VenueInput::EngineAcceptReplace {
                key: vk,
                exec_id: ex("AR-3"),
                req_cl_ord_id: cl("TSL-3"),
                new_venue_order_id: None,
                ts: Timestamp(13),
            },
            &mut vbuf,
        )
        .expect_err("modifying trail spec after trigger must fail at accept");
    assert!(matches!(
        accept_rpl_err,
        OrdstateError::Transition(TransitionError::InvalidTransition { .. })
    ));
    assert!(vreg.get_order(vk).expect("v").has_pending_replace);

    // EngineRejectReplace clears the pending replace cleanly!
    let _ = vreg
        .apply(
            VenueInput::EngineRejectReplace {
                key: vk,
                req_cl_ord_id: cl("TSL-3"),
                reason: CxlRejReason::Other,
                venue_code: 99,
                ts: Timestamp(14),
            },
            &mut vbuf,
        )
        .expect("reject replace 3");
    replay_log.push(vreg.last_record().to_vec());
    assert!(!vreg.get_order(vk).expect("v").has_pending_replace);

    // 4. Client loopback: feed TriggerActivated restatement -> client matches venue BEFORE any fill!
    let _ = creg
        .apply(
            ClientInput::OnRestated {
                target: OrderRef::Key(ck),
                cl_ord_id: Some(cl("TSL-2")),
                venue_order_id: Some(vid("V-TSL-1")),
                obs_boundary: ObsBoundary::try_new(1, 2).ok(),
                restatement_reason: ExecRestatementReason::TriggerActivated,
                triggered: true,
                new_qty: Some(nz_qty(150)),
                new_limit_px: terms.limit_px,
                new_stop_px: terms.stop_px,
                new_display_qty: FieldUpdate::Keep,
                new_min_qty: FieldUpdate::Keep,
                new_price_spec: FieldUpdate::Keep,
                reported_status: Some(ReportedStatus::new(b'0')),
                ts: Timestamp(10),
            },
            &mut cbuf,
        )
        .expect("client restated trigger");
    let cv = creg.get_order(ck).expect("cv");
    let vv = vreg.get_order(vk).expect("vv");
    assert!(cv.is_triggered);
    assert_eq!(cv.is_triggered, vv.is_triggered);
    assert_eq!(cv.limit_px, vv.limit_px);
    assert_eq!(cv.stop_px, vv.stop_px);

    // 5. Client rollback guard: authoritative snapshot with is_triggered=false and no proven inclusion -> Uncertain!
    let mut snap = OrderSnapshot {
        side: Side::Sell,
        ord_type: OrdType::TrailingStopLimit,
        tif: TimeInForce::Gtc,
        ack: AckState::Acknowledged,
        closure: ClosureState::Open,
        reported_status: Some(ReportedStatus::new(b'0')),
        order_qty: nz_qty(150),
        limit_px: None,
        stop_px: Some(px(10500)),
        expire_at: None,
        is_triggered: false,
        exec_inst: ExecInstFlags::NONE,
        display_qty: None,
        min_qty: None,
        price_spec: trail_spec,
        cum_qty: qty(0),
        leaves_qty: Some(qty(150)),
        avg_px: None,
        obs_boundary: None,
    };
    let rb = creg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(ck),
                cl_ord_id: None,
                venue_order_id: None,
                snapshot: snap,
                authoritative: true,
                cutover_proven: false,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(15),
            },
            &mut cbuf,
        )
        .expect("rollback snapshot");
    assert_eq!(
        rb.outcome,
        Outcome::Uncertain(UncertainReason::UnorderedSnapshotRollback)
    );
    assert!(creg.get_order(ck).expect("still triggered").is_triggered);

    // With cutover_proven=true (and unknown exec_inst bit to test UnknownExecInst), converges cleanly.
    snap.exec_inst = ExecInstFlags::from_bits(1 << 20);
    let conv = creg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(ck),
                cl_ord_id: None,
                venue_order_id: None,
                snapshot: snap,
                authoritative: true,
                cutover_proven: true,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(16),
            },
            &mut cbuf,
        )
        .expect("proven snapshot");
    assert_eq!(conv.outcome, Outcome::Applied);
    assert!(!creg.get_order(ck).expect("converged").is_triggered);
    assert!(
        cbuf[..conv.outputs_written]
            .iter()
            .flatten()
            .any(|o| matches!(o, ClientOutput::UnknownExecInst { .. }))
    );

    // 6. Export/Import round-trip & Replay Schema v1 equivalence!
    let exported = vreg.export_order(vk).expect("export");
    assert_eq!(exported.last_restate_rev, 2);
    assert_eq!(exported.price_spec, trail_spec);
    assert!(exported.is_triggered);

    let mut replayed = VenueRegistry::try_new(cfg).expect("replayed");
    for rec in &replay_log {
        let rr = replayed.replay_record(rec, &mut vbuf).expect("replay");
        for out in vbuf[..rr.outputs_written].iter().flatten() {
            assert!(!out.is_side_effect());
        }
    }
    assert_eq!(
        vreg.export_order(vk).expect("live exp"),
        replayed.export_order(vk).expect("replayed exp")
    );
    vreg.check_invariants().expect("vreg inv");
    creg.check_invariants().expect("creg inv");
    replayed.check_invariants().expect("replayed inv");
}

#[test]
fn test_v02_replay_schema_v0_v1_v2_rejected_with_unsupported_schema_version() {
    let mut buf = [0u8; MAX_RECORD_BYTES];
    let len = encode_venue_input(
        &VenueInput::VenuePurge {
            key: OrderKey::try_new(0, 1).expect("k"),
            confirm_discard_history: true,
            ts: Timestamp(1),
        },
        &mut buf,
    )
    .expect("encode");
    assert_eq!(u32::from_le_bytes(buf[0..4].try_into().expect("4")), 5);
    assert_eq!(REPLAY_SCHEMA_VERSION, 5);

    // Mutate header version to v0 (0.1.0), v1 (0.2.0), v2 (0.2.1), v3 (1.0.0–1.2.1), and v4 (1.3.0) -> all must fail with UnsupportedSchemaVersion.
    for old_ver in [0u32, 1u32, 2u32, 3u32, 4u32] {
        buf[0..4].copy_from_slice(&old_ver.to_le_bytes());
        buf[4] = PERSPECTIVE_VENUE;
        assert_eq!(
            decode_venue_input(&buf[..len]),
            Err(ReplayError::UnsupportedSchemaVersion {
                found: old_ver,
                expected: 5,
            })
        );

        buf[4] = PERSPECTIVE_CLIENT;
        assert_eq!(
            decode_client_input(&buf[..len]),
            Err(ReplayError::UnsupportedSchemaVersion {
                found: old_ver,
                expected: 5,
            })
        );
    }

    // End-to-end ClientRegistry::replay_record rejects a 1.2.1 (v3) log record before mutating state.
    let cfg = RegistryConfig::for_orders(8, [0x59; 16]);
    let mut creg = ClientRegistry::try_new(cfg).expect("creg");
    let mut cbuf = [None; MAX_OUTPUTS_PER_CALL];
    let mut c_rec_buf = [0u8; MAX_RECORD_BYTES];
    let c_len = encode_client_input(
        &ClientInput::OnTradeCancel {
            target: OrderRef::Key(OrderKey::try_new(0, 1).expect("k")),
            cl_ord_id: None,
            venue_order_id: Some(vid("V3-LOG")),
            obs_boundary: ObsBoundary::try_new(1, 2).ok(),
            exec_id: ex("V3-TC1"),
            exec_ref_id: ex("V3-F1"),
            rev_num: None,
            reported_cum: Some(qty(0)),
            reported_leaves: Some(qty(0)),
            reported_status: Some(ReportedStatus::new(b'4')),
            freshness_proven: false,
            predecessor_proven: false,
            ts: Timestamp(10),
        },
        &mut c_rec_buf,
    )
    .expect("encode client trade cancel");
    c_rec_buf[0..4].copy_from_slice(&3u32.to_le_bytes());
    let err = creg
        .replay_record(&c_rec_buf[..c_len], &mut cbuf)
        .expect_err("v3 client replay record must be rejected");
    assert_eq!(
        err,
        OrdstateError::Replay(ReplayError::UnsupportedSchemaVersion {
            found: 3,
            expected: 5,
        })
    );
    assert_eq!(creg.len(), 0);
}

#[test]
fn test_v02_engine_restate_rejects_trigger_activated_reason() {
    let cfg = RegistryConfig::for_orders(8, [0x51; 16]);
    let mut vreg = VenueRegistry::try_new(cfg).expect("vreg");
    let mut vbuf = [None; MAX_OUTPUTS_PER_CALL];

    let vk = vreg
        .apply(
            VenueInput::ClientNewOrder {
                cl_ord_id: cl("RST-1"),
                report_exec_id: ex("RST-R1"),
                instrument_id: inst("NVDA"),
                side: Side::Sell,
                ord_type: OrdType::TrailingStop,
                tif: TimeInForce::Gtc,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: qty(100),
                limit_px: None,
                stop_px: None,
                expire_at: None,
                exec_inst: ExecInstFlags::NONE,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::Trail(TrailSpec {
                    offset: TrailOffset::Bps(100),
                    limit_offset: None,
                }),
                user_data: UserData(0),
                ts: Timestamp(1),
            },
            &mut vbuf,
        )
        .expect("new")
        .key
        .expect("vk");
    let _ = vreg
        .apply(
            VenueInput::EngineAcceptNew {
                key: vk,
                exec_id: ex("RST-A1"),
                venue_order_id: vid("RST-V1"),
                ts: Timestamp(2),
            },
            &mut vbuf,
        )
        .expect("ack");

    let err = vreg
        .apply(
            VenueInput::EngineRestate {
                key: vk,
                exec_id: ex("RST-RS1"),
                reason: ExecRestatementReason::TriggerActivated,
                restate_rev: 1,
                new_stop_px: px(10000),
                ts: Timestamp(3),
            },
            &mut vbuf,
        )
        .expect_err("EngineRestate must reject TriggerActivated");
    assert!(matches!(err, OrdstateError::Validation(_)));
    assert!(!vreg.get_order(vk).expect("v").is_triggered);
}

#[test]
fn test_v02_client_invalid_terms_and_snapshot_preserves_omitted_fields() {
    let cfg = RegistryConfig::for_orders(8, [0x52; 16]);
    let mut creg = ClientRegistry::try_new(cfg).expect("creg");
    let mut cbuf = [None; MAX_OUTPUTS_PER_CALL];

    // 1. Limit order receiving OnRestated with stop_px + Peg spec emits InvalidTermsForOrdType.
    let ck_lim = creg
        .apply(
            ClientInput::SendNew {
                cl_ord_id: cl("TERM-LIM"),
                instrument_id: inst("AAPL"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: nz_qty(100),
                limit_px: Some(px(15000)),
                stop_px: None,
                expire_at: None,
                exec_inst: ExecInstFlags::from_bits(ExecInstFlags::ALL_OR_NONE),
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                user_data: UserData(0),
                ts: Timestamp(1),
            },
            &mut cbuf,
        )
        .expect("new")
        .key
        .expect("ck_lim");

    let r_rest = creg
        .apply(
            ClientInput::OnRestated {
                target: OrderRef::Key(ck_lim),
                cl_ord_id: None,
                venue_order_id: Some(vid("VTERM-1")),
                obs_boundary: ObsBoundary::try_new(1, 1).ok(),
                restatement_reason: ExecRestatementReason::BrokerOption,
                triggered: false,
                new_qty: None,
                new_limit_px: None,
                new_stop_px: Some(px(14900)),
                new_display_qty: FieldUpdate::Keep,
                new_min_qty: FieldUpdate::Keep,
                new_price_spec: FieldUpdate::Set(PriceSpec::Peg(PegSpec {
                    ref_price: PegRefPrice::Midpoint,
                    offset: None,
                })),
                reported_status: None,
                ts: Timestamp(2),
            },
            &mut cbuf,
        )
        .expect("restated");
    assert!(
        cbuf[..r_rest.outputs_written]
            .iter()
            .flatten()
            .any(|o| matches!(o, ClientOutput::InvalidTermsForOrdType { .. })),
        "OnRestated with mismatched terms must emit InvalidTermsForOrdType"
    );

    // 2. Authoritative snapshot with exec_inst == NONE preserves stored ALL_OR_NONE.
    let r_snap = creg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(ck_lim),
                cl_ord_id: None,
                venue_order_id: None,
                snapshot: OrderSnapshot {
                    side: Side::Buy,
                    ord_type: OrdType::Limit,
                    tif: TimeInForce::Gtc,
                    ack: AckState::Acknowledged,
                    closure: ClosureState::Open,
                    reported_status: Some(ReportedStatus::new(b'0')),
                    order_qty: nz_qty(100),
                    limit_px: Some(px(15000)),
                    stop_px: None,
                    expire_at: None,
                    is_triggered: false,
                    exec_inst: ExecInstFlags::NONE, // broker omitted exec_inst
                    display_qty: Some(nz_qty(500)), // invalid: > order_qty
                    min_qty: None,
                    price_spec: PriceSpec::None,
                    cum_qty: qty(0),
                    leaves_qty: Some(qty(100)),
                    avg_px: None,
                    obs_boundary: ObsBoundary::try_new(1, 2).ok(),
                },
                authoritative: true,
                cutover_proven: true,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(3),
            },
            &mut cbuf,
        )
        .expect("snap");
    assert!(
        creg.get_order(ck_lim)
            .expect("v")
            .exec_inst
            .is_all_or_none(),
        "snapshot with exec_inst=0 must preserve ALL_OR_NONE"
    );
    assert!(
        cbuf[..r_snap.outputs_written]
            .iter()
            .flatten()
            .any(|o| matches!(o, ClientOutput::InvalidTermsForOrdType { .. })),
        "snapshot with display_qty > order_qty must emit InvalidTermsForOrdType"
    );

    // 3. TrailingStop + snapshot with PriceSpec::None preserves stored TrailSpec.
    let trail_spec = PriceSpec::Trail(TrailSpec {
        offset: TrailOffset::Bps(100),
        limit_offset: None,
    });
    let ck_tr = creg
        .apply(
            ClientInput::SendNew {
                cl_ord_id: cl("SNAP-TR"),
                instrument_id: inst("NVDA"),
                side: Side::Sell,
                ord_type: OrdType::TrailingStop,
                tif: TimeInForce::Gtc,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: nz_qty(50),
                limit_px: None,
                stop_px: None,
                expire_at: None,
                exec_inst: ExecInstFlags::NONE,
                display_qty: None,
                min_qty: None,
                price_spec: trail_spec,
                user_data: UserData(0),
                ts: Timestamp(4),
            },
            &mut cbuf,
        )
        .expect("new tr")
        .key
        .expect("ck_tr");

    let _ = creg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(ck_tr),
                cl_ord_id: None,
                venue_order_id: Some(vid("VSNAP-TR")),
                snapshot: OrderSnapshot {
                    side: Side::Sell,
                    ord_type: OrdType::TrailingStop,
                    tif: TimeInForce::Gtc,
                    ack: AckState::Acknowledged,
                    closure: ClosureState::Open,
                    reported_status: Some(ReportedStatus::new(b'0')),
                    order_qty: nz_qty(50),
                    limit_px: None,
                    stop_px: Some(px(12000)),
                    expire_at: None,
                    is_triggered: false,
                    exec_inst: ExecInstFlags::NONE,
                    display_qty: None,
                    min_qty: None,
                    price_spec: PriceSpec::None, // broker omitted trail spec
                    cum_qty: qty(0),
                    leaves_qty: Some(qty(50)),
                    avg_px: None,
                    obs_boundary: ObsBoundary::try_new(1, 3).ok(),
                },
                authoritative: true,
                cutover_proven: true,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(5),
            },
            &mut cbuf,
        )
        .expect("snap tr");
    assert_eq!(
        creg.get_order(ck_tr).expect("tr view").price_spec,
        trail_spec,
        "snapshot with PriceSpec::None must preserve stored TrailSpec"
    );
    creg.check_invariants().expect("creg invariants");
}

#[test]
fn test_v02_client_trade_cancel_with_canceled_status_closes_order() {
    let cfg = RegistryConfig::for_orders(8, [0x53; 16]);
    let mut creg = ClientRegistry::try_new(cfg).expect("creg");
    let mut cbuf = [None; MAX_OUTPUTS_PER_CALL];

    let ck = creg
        .apply(
            ClientInput::SendNew {
                cl_ord_id: cl("FOK-TC-1"),
                instrument_id: inst("AAPL"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Fok,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: nz_qty(100),
                limit_px: Some(px(15000)),
                stop_px: None,
                expire_at: None,
                exec_inst: ExecInstFlags::NONE,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                user_data: UserData(0),
                ts: Timestamp(1),
            },
            &mut cbuf,
        )
        .expect("new")
        .key
        .expect("ck");

    let _ = creg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(ck),
                cl_ord_id: Some(cl("FOK-TC-1")),
                venue_order_id: Some(vid("VFOK-1")),
                exec_id: ex("EX-FILL-1"),
                obs_boundary: ObsBoundary::try_new(1, 1).ok(),
                last_qty: nz_qty(100),
                last_px: px(15000),
                reported_cum: Some(qty(100)),
                reported_leaves: Some(qty(0)),
                reported_avg_px: Some(px(15000)),
                reported_status: Some(ReportedStatus::new(b'2')),
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(2),
            },
            &mut cbuf,
        )
        .expect("fill");
    let filled_view = creg.get_order(ck).expect("filled");
    assert_eq!(filled_view.closure, ClosureState::Open);
    assert_eq!(filled_view.cum_executed, qty(100));

    // Venue busts the fill and reports OrdStatus::Canceled (FIX '4') for the FOK order.
    let tc = creg
        .apply(
            ClientInput::OnTradeCancel {
                target: OrderRef::Key(ck),
                cl_ord_id: Some(cl("FOK-TC-1")),
                venue_order_id: Some(vid("VFOK-1")),
                exec_id: ex("EX-TC-1"),
                exec_ref_id: ex("EX-FILL-1"),
                rev_num: None,
                obs_boundary: ObsBoundary::try_new(1, 2).ok(),
                reported_cum: Some(qty(0)),
                reported_leaves: Some(qty(0)),
                reported_status: Some(ReportedStatus::new(b'4')),
                freshness_proven: false,
                predecessor_proven: false,
                ts: Timestamp(3),
            },
            &mut cbuf,
        )
        .expect("trade cancel");
    assert_eq!(tc.outcome, Outcome::Applied);
    assert_eq!(
        creg.get_order(ck).expect("canceled").closure,
        ClosureState::Canceled
    );
    assert!(
        cbuf[..tc.outputs_written]
            .iter()
            .flatten()
            .any(|o| matches!(o, ClientOutput::OrderClosed { .. })),
        "OnTradeCancel with Canceled reported_status must emit OrderClosed"
    );
    creg.check_invariants().expect("creg invariants");
}

#[test]
fn test_v02_client_snapshot_preserves_expire_at_for_day_and_gtd() {
    let cfg = RegistryConfig::for_orders(8, [0x54; 16]);
    let mut creg = ClientRegistry::try_new(cfg).expect("creg");
    let mut cbuf = [None; MAX_OUTPUTS_PER_CALL];

    for (idx, (id, tif)) in [
        ("SNAP-DAY", TimeInForce::Day),
        ("SNAP-GTD", TimeInForce::Gtd),
    ]
    .into_iter()
    .enumerate()
    {
        let exp = Timestamp(10_000 + idx as u64);
        let ck = creg
            .apply(
                ClientInput::SendNew {
                    cl_ord_id: cl(id),
                    instrument_id: inst("MSFT"),
                    side: Side::Buy,
                    ord_type: OrdType::Limit,
                    tif,
                    term_price_scale: 2,
                    term_qty_scale: 0,
                    qty: nz_qty(100),
                    limit_px: Some(px(20000)),
                    stop_px: None,
                    expire_at: Some(exp),
                    exec_inst: ExecInstFlags::NONE,
                    display_qty: None,
                    min_qty: None,
                    price_spec: PriceSpec::None,
                    user_data: UserData(0),
                    ts: Timestamp(1),
                },
                &mut cbuf,
            )
            .expect("new")
            .key
            .expect("ck");

        let r = creg
            .apply(
                ClientInput::OnOrderSnapshot {
                    target: OrderRef::Key(ck),
                    cl_ord_id: None,
                    venue_order_id: Some(vid(id)),
                    snapshot: OrderSnapshot {
                        side: Side::Buy,
                        ord_type: OrdType::Limit,
                        tif,
                        ack: AckState::Acknowledged,
                        closure: ClosureState::Open,
                        reported_status: Some(ReportedStatus::new(b'0')),
                        order_qty: nz_qty(100),
                        limit_px: Some(px(20000)),
                        stop_px: None,
                        expire_at: None, // broker snapshot omits expire_at
                        is_triggered: false,
                        exec_inst: ExecInstFlags::NONE,
                        display_qty: None,
                        min_qty: None,
                        price_spec: PriceSpec::None,
                        cum_qty: qty(0),
                        leaves_qty: Some(qty(100)),
                        avg_px: None,
                        obs_boundary: ObsBoundary::try_new(1, 1).ok(),
                    },
                    authoritative: true,
                    cutover_proven: true,
                    resolved_cancel_req_id: None,
                    resolved_replace_req_id: None,
                    ts: Timestamp(2),
                },
                &mut cbuf,
            )
            .expect("snap");
        assert_eq!(r.outcome, Outcome::Applied);
        assert_eq!(creg.get_order(ck).expect("view").expire_at, Some(exp));
        assert!(
            !cbuf[..r.outputs_written]
                .iter()
                .flatten()
                .any(|o| matches!(o, ClientOutput::InvalidTermsForOrdType { .. })),
            "omitted expire_at on Day/Gtd snapshot must not emit InvalidTermsForOrdType"
        );
    }
    creg.check_invariants().expect("creg invariants");
}

#[test]
fn test_v02_client_snapshot_preserves_all_or_none_on_unknown_or_conflicting_exec_inst() {
    let cfg = RegistryConfig::for_orders(8, [0x55; 16]);
    let mut creg = ClientRegistry::try_new(cfg).expect("creg");
    let mut cbuf = [None; MAX_OUTPUTS_PER_CALL];

    let ck = creg
        .apply(
            ClientInput::SendNew {
                cl_ord_id: cl("AON-SNAP-1"),
                instrument_id: inst("AAPL"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: nz_qty(100),
                limit_px: Some(px(15000)),
                stop_px: None,
                expire_at: None,
                exec_inst: ExecInstFlags::from_bits(ExecInstFlags::ALL_OR_NONE),
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                user_data: UserData(0),
                ts: Timestamp(1),
            },
            &mut cbuf,
        )
        .expect("new")
        .key
        .expect("ck");

    // Authoritative snapshot carrying only an unknown exec_inst bit (no ALL_OR_NONE bit).
    let r1 = creg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(ck),
                cl_ord_id: None,
                venue_order_id: Some(vid("VAON-1")),
                snapshot: OrderSnapshot {
                    side: Side::Buy,
                    ord_type: OrdType::Limit,
                    tif: TimeInForce::Gtc,
                    ack: AckState::Acknowledged,
                    closure: ClosureState::Open,
                    reported_status: Some(ReportedStatus::new(b'0')),
                    order_qty: nz_qty(100),
                    limit_px: Some(px(15000)),
                    stop_px: None,
                    expire_at: None,
                    is_triggered: false,
                    exec_inst: ExecInstFlags::from_bits(1 << 24),
                    display_qty: None,
                    min_qty: None,
                    price_spec: PriceSpec::None,
                    cum_qty: qty(0),
                    leaves_qty: Some(qty(100)),
                    avg_px: None,
                    obs_boundary: ObsBoundary::try_new(1, 1).ok(),
                },
                authoritative: true,
                cutover_proven: true,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(2),
            },
            &mut cbuf,
        )
        .expect("snap unknown bit");
    assert!(
        cbuf[..r1.outputs_written]
            .iter()
            .flatten()
            .any(|o| matches!(o, ClientOutput::UnknownExecInst { .. }))
    );
    assert!(
        creg.get_order(ck).expect("v1").exec_inst.is_all_or_none(),
        "unknown exec_inst bit in snapshot must not erase ALL_OR_NONE"
    );

    // Authoritative snapshot with conflicting known bit (POST_ONLY instead of ALL_OR_NONE)
    // emits InvalidTermsForOrdType and still preserves immutable ALL_OR_NONE.
    let r2 = creg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(ck),
                cl_ord_id: None,
                venue_order_id: Some(vid("VAON-1")),
                snapshot: OrderSnapshot {
                    side: Side::Buy,
                    ord_type: OrdType::Limit,
                    tif: TimeInForce::Gtc,
                    ack: AckState::Acknowledged,
                    closure: ClosureState::Open,
                    reported_status: Some(ReportedStatus::new(b'0')),
                    order_qty: nz_qty(100),
                    limit_px: Some(px(15000)),
                    stop_px: None,
                    expire_at: None,
                    is_triggered: false,
                    exec_inst: ExecInstFlags::from_bits(ExecInstFlags::POST_ONLY),
                    display_qty: None,
                    min_qty: None,
                    price_spec: PriceSpec::None,
                    cum_qty: qty(0),
                    leaves_qty: Some(qty(100)),
                    avg_px: None,
                    obs_boundary: ObsBoundary::try_new(1, 2).ok(),
                },
                authoritative: true,
                cutover_proven: true,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(3),
            },
            &mut cbuf,
        )
        .expect("snap conflicting bit");
    assert!(
        cbuf[..r2.outputs_written]
            .iter()
            .flatten()
            .any(|o| matches!(o, ClientOutput::InvalidTermsForOrdType { .. }))
    );
    assert!(creg.get_order(ck).expect("v2").exec_inst.is_all_or_none());

    // Subsequent partial fill + cancel still triggers AllOrNonePartialClosure!
    let _ = creg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(ck),
                cl_ord_id: None,
                venue_order_id: Some(vid("VAON-1")),
                exec_id: ex("AON-F1"),
                obs_boundary: ObsBoundary::try_new(1, 3).ok(),
                last_qty: nz_qty(40),
                last_px: px(15000),
                reported_cum: Some(qty(40)),
                reported_leaves: Some(qty(60)),
                reported_avg_px: Some(px(15000)),
                reported_status: Some(ReportedStatus::new(b'1')),
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(4),
            },
            &mut cbuf,
        )
        .expect("partial fill");
    let r_cxl = creg
        .apply(
            ClientInput::OnCanceled {
                target: OrderRef::Key(ck),
                cl_ord_id: None,
                venue_order_id: Some(vid("VAON-1")),
                obs_boundary: ObsBoundary::try_new(1, 4).ok(),
                reported_cum: Some(qty(40)),
                reported_leaves: Some(qty(0)),
                reported_avg_px: Some(px(15000)),
                ts: Timestamp(5),
            },
            &mut cbuf,
        )
        .expect("cancel");
    assert!(
        cbuf[..r_cxl.outputs_written]
            .iter()
            .flatten()
            .any(|o| matches!(o, ClientOutput::AllOrNonePartialClosure { .. })),
        "preserved ALL_OR_NONE must still emit AllOrNonePartialClosure"
    );
    creg.check_invariants().expect("creg invariants");
}

#[test]
fn test_v02_client_closing_correction_clears_pending_and_checks_aon() {
    let cfg = RegistryConfig::for_orders(8, [0x56; 16]);
    let mut creg = ClientRegistry::try_new(cfg).expect("creg");
    let mut cbuf = [None; MAX_OUTPUTS_PER_CALL];

    let ck = creg
        .apply(
            ClientInput::SendNew {
                cl_ord_id: cl("BUST-PEND-1"),
                instrument_id: inst("AAPL"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: nz_qty(100),
                limit_px: Some(px(15000)),
                stop_px: None,
                expire_at: None,
                exec_inst: ExecInstFlags::from_bits(ExecInstFlags::ALL_OR_NONE),
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                user_data: UserData(0),
                ts: Timestamp(1),
            },
            &mut cbuf,
        )
        .expect("new")
        .key
        .expect("ck");

    let _ = creg
        .apply(
            ClientInput::OnAckNew {
                target: OrderRef::Key(ck),
                cl_ord_id: Some(cl("BUST-PEND-1")),
                venue_order_id: Some(vid("VBP-1")),
                obs_boundary: ObsBoundary::try_new(1, 1).ok(),
                ts: Timestamp(2),
            },
            &mut cbuf,
        )
        .expect("ack");

    // Put both replace and cancel requests in flight (cancel is allowed while replace is pending).
    let _ = creg
        .apply(
            ClientInput::SendReplace {
                req_cl_ord_id: cl("BUST-RPL-1"),
                target: OrderRef::Key(ck),
                new_qty: nz_qty(100),
                new_limit_px: FieldUpdate::Set(px(15100)),
                new_stop_px: FieldUpdate::Keep,
                new_expire_at: FieldUpdate::Keep,
                new_display_qty: FieldUpdate::Keep,
                new_min_qty: FieldUpdate::Keep,
                new_price_spec: FieldUpdate::Keep,
                ts: Timestamp(3),
            },
            &mut cbuf,
        )
        .expect("send replace");
    let _ = creg
        .apply(
            ClientInput::SendCancel {
                req_cl_ord_id: cl("BUST-CXL-1"),
                target: OrderRef::Key(ck),
                ts: Timestamp(4),
            },
            &mut cbuf,
        )
        .expect("send cancel");
    assert!(creg.get_pending_cancel_id(ck).expect("pc").is_some());
    assert!(creg.get_pending_replace_id(ck).expect("pr").is_some());

    // Two fills summing to 100, then bust the second fill (leaving cum=40) with Canceled status.
    let _ = creg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(ck),
                cl_ord_id: None,
                venue_order_id: Some(vid("VBP-1")),
                obs_boundary: ObsBoundary::try_new(1, 2).ok(),
                exec_id: ex("BP-F1"),
                last_qty: nz_qty(40),
                last_px: px(15000),
                reported_cum: Some(qty(40)),
                reported_leaves: Some(qty(60)),
                reported_avg_px: Some(px(15000)),
                reported_status: Some(ReportedStatus::new(b'1')),
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(5),
            },
            &mut cbuf,
        )
        .expect("fill 1");
    let _ = creg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(ck),
                cl_ord_id: None,
                venue_order_id: Some(vid("VBP-1")),
                obs_boundary: ObsBoundary::try_new(1, 3).ok(),
                exec_id: ex("BP-F2"),
                last_qty: nz_qty(60),
                last_px: px(15000),
                reported_cum: Some(qty(100)),
                reported_leaves: Some(qty(0)),
                reported_avg_px: Some(px(15000)),
                reported_status: Some(ReportedStatus::new(b'2')),
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(6),
            },
            &mut cbuf,
        )
        .expect("fill 2");

    let tc = creg
        .apply(
            ClientInput::OnTradeCancel {
                target: OrderRef::Key(ck),
                cl_ord_id: None,
                venue_order_id: Some(vid("VBP-1")),
                obs_boundary: ObsBoundary::try_new(1, 4).ok(),
                exec_id: ex("BP-TC2"),
                exec_ref_id: ex("BP-F2"),
                rev_num: None,
                reported_cum: Some(qty(40)),
                reported_leaves: Some(qty(0)),
                reported_status: Some(ReportedStatus::new(b'4')),
                freshness_proven: false,
                predecessor_proven: false,
                ts: Timestamp(7),
            },
            &mut cbuf,
        )
        .expect("closing bust");

    assert_eq!(
        creg.get_order(ck).expect("v").closure,
        ClosureState::Canceled
    );
    assert!(
        creg.get_pending_cancel_id(ck).expect("pc").is_none(),
        "closing correction must clear pending_cancel"
    );
    assert!(
        creg.get_pending_replace_id(ck).expect("pr").is_none(),
        "closing correction must clear pending_replace"
    );
    assert!(
        cbuf[..tc.outputs_written]
            .iter()
            .flatten()
            .any(|o| matches!(o, ClientOutput::AllOrNonePartialClosure { .. })),
        "closing bust at partial qty on AON order must emit AllOrNonePartialClosure"
    );
    creg.check_invariants().expect("creg invariants");
}

#[test]
fn test_v02_client_correction_reopen_rearms_timer_and_notifies() {
    let cfg = RegistryConfig::for_orders(8, [0x57; 16]);
    let mut creg = ClientRegistry::try_new(cfg).expect("creg");
    let mut cbuf = [None; MAX_OUTPUTS_PER_CALL];

    let exp = Timestamp(50_000);
    let ck = creg
        .apply(
            ClientInput::SendNew {
                cl_ord_id: cl("DAY-REOPEN"),
                instrument_id: inst("MSFT"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Day,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: nz_qty(100),
                limit_px: Some(px(20000)),
                stop_px: None,
                expire_at: Some(exp),
                exec_inst: ExecInstFlags::NONE,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                user_data: UserData(0),
                ts: Timestamp(1),
            },
            &mut cbuf,
        )
        .expect("new")
        .key
        .expect("ck");

    let _ = creg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(ck),
                cl_ord_id: Some(cl("DAY-REOPEN")),
                venue_order_id: Some(vid("VDAY-1")),
                obs_boundary: ObsBoundary::try_new(1, 1).ok(),
                exec_id: ex("DAY-F1"),
                last_qty: nz_qty(100),
                last_px: px(20000),
                reported_cum: Some(qty(100)),
                reported_leaves: Some(qty(0)),
                reported_avg_px: Some(px(20000)),
                reported_status: Some(ReportedStatus::new(b'2')),
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(2),
            },
            &mut cbuf,
        )
        .expect("fill");

    // First correction closes the Day order (emits CancelTimer).
    let tc1 = creg
        .apply(
            ClientInput::OnTradeCancel {
                target: OrderRef::Key(ck),
                cl_ord_id: None,
                venue_order_id: Some(vid("VDAY-1")),
                obs_boundary: ObsBoundary::try_new(1, 2).ok(),
                exec_id: ex("DAY-TC1"),
                exec_ref_id: ex("DAY-F1"),
                rev_num: None,
                reported_cum: Some(qty(0)),
                reported_leaves: Some(qty(0)),
                reported_status: Some(ReportedStatus::new(b'4')),
                freshness_proven: false,
                predecessor_proven: false,
                ts: Timestamp(3),
            },
            &mut cbuf,
        )
        .expect("closing bust");
    assert!(
        cbuf[..tc1.outputs_written]
            .iter()
            .flatten()
            .any(|o| matches!(o, ClientOutput::CancelTimer { .. }))
    );
    let rev_before = creg.get_order(ck).expect("closed").deadline_rev;

    // Second fill + correction reporting PartiallyFilled with leaves > 0 reopens the Day order.
    let _ = creg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(ck),
                cl_ord_id: None,
                venue_order_id: Some(vid("VDAY-1")),
                obs_boundary: ObsBoundary::try_new(1, 3).ok(),
                exec_id: ex("DAY-F2"),
                last_qty: nz_qty(50),
                last_px: px(20000),
                reported_cum: Some(qty(50)),
                reported_leaves: Some(qty(50)),
                reported_avg_px: Some(px(20000)),
                reported_status: Some(ReportedStatus::new(b'1')),
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(4),
            },
            &mut cbuf,
        )
        .expect("fill 2");
    let corr = creg
        .apply(
            ClientInput::OnTradeCorrect {
                target: OrderRef::Key(ck),
                cl_ord_id: None,
                venue_order_id: Some(vid("VDAY-1")),
                obs_boundary: ObsBoundary::try_new(1, 4).ok(),
                exec_id: ex("DAY-CORR2"),
                exec_ref_id: ex("DAY-F2"),
                rev_num: None,
                new_qty: nz_qty(40),
                new_px: px(20010),
                reported_cum: Some(qty(40)),
                reported_leaves: Some(qty(60)),
                reported_status: Some(ReportedStatus::new(b'1')),
                freshness_proven: false,
                predecessor_proven: false,
                ts: Timestamp(5),
            },
            &mut cbuf,
        )
        .expect("reopen corr");
    let v = creg.get_order(ck).expect("reopened");
    assert_eq!(v.closure, ClosureState::Open);
    assert!(v.needs_reconciliation);
    assert!(v.deadline_rev > rev_before);
    assert!(
        cbuf[..corr.outputs_written]
            .iter()
            .flatten()
            .any(|o| matches!(
                o,
                ClientOutput::ScheduleTimer { expire_at, .. } if *expire_at == exp
            )),
        "reopened Day order must re-arm ScheduleTimer"
    );
    assert!(
        cbuf[..corr.outputs_written]
            .iter()
            .flatten()
            .any(|o| matches!(
                o,
                ClientOutput::ReconciliationRequired {
                    reason: ReconcileReason::UnexpectedFactOnClosed,
                    ..
                }
            )),
        "reopening a VenueFact-closed order via correction must emit ReconciliationRequired"
    );
    creg.check_invariants().expect("creg invariants");
}

#[test]
fn test_v02_client_bust_without_status_and_zero_leaves_flags_reconciliation() {
    let cfg = RegistryConfig::for_orders(8, [0x58; 16]);
    let mut creg = ClientRegistry::try_new(cfg).expect("creg");
    let mut cbuf = [None; MAX_OUTPUTS_PER_CALL];

    let ck = creg
        .apply(
            ClientInput::SendNew {
                cl_ord_id: cl("BUST-NOSTAT"),
                instrument_id: inst("AAPL"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Fok,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: nz_qty(100),
                limit_px: Some(px(15000)),
                stop_px: None,
                expire_at: None,
                exec_inst: ExecInstFlags::NONE,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                user_data: UserData(0),
                ts: Timestamp(1),
            },
            &mut cbuf,
        )
        .expect("new")
        .key
        .expect("ck");

    let _ = creg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(ck),
                cl_ord_id: Some(cl("BUST-NOSTAT")),
                venue_order_id: Some(vid("VNS-1")),
                obs_boundary: ObsBoundary::try_new(1, 1).ok(),
                exec_id: ex("NS-F1"),
                last_qty: nz_qty(100),
                last_px: px(15000),
                reported_cum: Some(qty(100)),
                reported_leaves: Some(qty(0)),
                reported_avg_px: Some(px(15000)),
                reported_status: Some(ReportedStatus::new(b'2')),
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(2),
            },
            &mut cbuf,
        )
        .expect("fill");

    let tc = creg
        .apply(
            ClientInput::OnTradeCancel {
                target: OrderRef::Key(ck),
                cl_ord_id: None,
                venue_order_id: Some(vid("VNS-1")),
                obs_boundary: ObsBoundary::try_new(1, 2).ok(),
                exec_id: ex("NS-TC1"),
                exec_ref_id: ex("NS-F1"),
                rev_num: None,
                reported_cum: Some(qty(0)),
                reported_leaves: Some(qty(0)),
                reported_status: None,
                freshness_proven: false,
                predecessor_proven: false,
                ts: Timestamp(3),
            },
            &mut cbuf,
        )
        .expect("bust without status");

    assert!(creg.get_order(ck).expect("v").needs_reconciliation);
    assert!(
        cbuf[..tc.outputs_written]
            .iter()
            .flatten()
            .any(|o| matches!(
                o,
                ClientOutput::ReconciliationRequired {
                    reason: ReconcileReason::ConflictingCorrection,
                    ..
                }
            )),
        "bust with leaves=0 and no reported_status on unfilled open order must flag reconciliation"
    );
    creg.check_invariants().expect("creg invariants");
}

#[test]
fn test_v02_client_snapshot_worst_case_output_bound_and_atomic_retry() {
    let cfg = RegistryConfig::for_orders(8, [0x5A; 16]);
    let mut creg = ClientRegistry::try_new(cfg).expect("creg");
    let mut full_buf = [None; MAX_OUTPUTS_PER_CALL];

    // Open Day + ALL_OR_NONE order with expire_at=50_000.
    let ck = creg
        .apply(
            ClientInput::SendNew {
                cl_ord_id: cl("BOUND-7"),
                instrument_id: inst("AAPL"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Day,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: nz_qty(100),
                limit_px: Some(px(15000)),
                stop_px: None,
                expire_at: Some(Timestamp(50_000)),
                exec_inst: ExecInstFlags::from_bits(ExecInstFlags::ALL_OR_NONE),
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                user_data: UserData(2),
                ts: Timestamp(1),
            },
            &mut full_buf,
        )
        .expect("primary")
        .key
        .expect("ck");

    // Authoritative closing snapshot triggering 7 simultaneous outputs:
    // 1. CancelTimer (Open with expire_at -> Canceled)
    // 2. OrderClosed
    // 3. UnknownExecInst (bit 24)
    // 4. InvalidTermsForOrdType (display_qty 500 > order_qty 100)
    // 5. LevelAdjusted (cum_qty 0 -> 40)
    // 6. AllOrNonePartialClosure (AON closed at 40 < 100)
    // 7. UnsupportedStatus (FIX byte 'Z')
    let snap_in = ClientInput::OnOrderSnapshot {
        target: OrderRef::Key(ck),
        cl_ord_id: None,
        venue_order_id: Some(vid("VB7-1")),
        snapshot: OrderSnapshot {
            side: Side::Buy,
            ord_type: OrdType::Limit,
            tif: TimeInForce::Day,
            ack: AckState::Acknowledged,
            closure: ClosureState::Canceled,
            reported_status: Some(ReportedStatus::new(b'Z')),
            order_qty: nz_qty(100),
            limit_px: Some(px(15000)),
            stop_px: None,
            expire_at: Some(Timestamp(50_000)),
            is_triggered: false,
            exec_inst: ExecInstFlags::from_bits(1 << 24),
            display_qty: Some(nz_qty(500)),
            min_qty: None,
            price_spec: PriceSpec::None,
            cum_qty: qty(40),
            leaves_qty: Some(qty(0)),
            avg_px: Some(px(15000)),
            obs_boundary: ObsBoundary::try_new(1, 5).ok(),
        },
        authoritative: true,
        cutover_proven: true,
        resolved_cancel_req_id: None,
        resolved_replace_req_id: None,
        ts: Timestamp(2),
    };

    // 6-slot buffer must fail atomically with BufferTooSmall { outputs_required: 7 } leaving order Open.
    let mut small_buf = [None; 6];
    let err = creg
        .apply(snap_in, &mut small_buf)
        .expect_err("6 slots must fail atomically when 7 outputs are staged");
    assert!(matches!(
        err,
        OrdstateError::Storage(StorageError::BufferTooSmall {
            outputs_required: 7,
            ..
        })
    ));
    assert_eq!(
        creg.get_order(ck).expect("unchanged").closure,
        ClosureState::Open
    );

    // Retrying with MAX_OUTPUTS_PER_CALL (8) succeeds with 7 outputs (within 8-output cap).
    let ok = creg.apply(snap_in, &mut full_buf).expect("8 slots succeed");
    assert_eq!(ok.outputs_written, 7);
    assert!(ok.outputs_written <= MAX_OUTPUTS_PER_CALL);
    assert_eq!(
        creg.get_order(ck).expect("closed").closure,
        ClosureState::Canceled
    );
    creg.check_invariants().expect("creg invariants");
}

#[test]
fn test_v10_client_local_closure_reversed_rearms_timer_on_day_order() {
    let cfg = RegistryConfig::for_orders(8, [0x5B; 16]);
    let mut creg = ClientRegistry::try_new(cfg).expect("creg");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];

    let exp = Timestamp(80_000);
    let ck = creg
        .apply(
            ClientInput::SendNew {
                cl_ord_id: cl("DAY-LCR"),
                instrument_id: inst("AAPL"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Day,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: nz_qty(100),
                limit_px: Some(px(15000)),
                stop_px: None,
                expire_at: Some(exp),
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
        .expect("ck");

    let _ = creg
        .apply(
            ClientInput::SendFailed {
                req_cl_ord_id: cl("DAY-LCR"),
                reason: LocalRejectReason::TransportDisconnected,
                ts: Timestamp(2),
            },
            &mut buf,
        )
        .expect("send failed");
    let rev_before = creg.get_order(ck).expect("closed").deadline_rev;
    assert_eq!(
        creg.get_order(ck).expect("closed").closure,
        ClosureState::Rejected
    );

    // Late OnAckNew reverses the LocalInference closure and MUST re-arm ScheduleTimer!
    let ack = creg
        .apply(
            ClientInput::OnAckNew {
                target: OrderRef::Key(ck),
                cl_ord_id: Some(cl("DAY-LCR")),
                venue_order_id: Some(vid("VLCR-1")),
                obs_boundary: ObsBoundary::try_new(1, 1).ok(),
                ts: Timestamp(3),
            },
            &mut buf,
        )
        .expect("ack reverses local close");
    let v = creg.get_order(ck).expect("reopened");
    assert_eq!(v.closure, ClosureState::Open);
    assert!(v.deadline_rev > rev_before);
    assert!(
        buf[..ack.outputs_written]
            .iter()
            .flatten()
            .any(|o| matches!(o, ClientOutput::LocalClosureReversed { .. }))
    );
    assert!(
        buf[..ack.outputs_written]
            .iter()
            .flatten()
            .any(|o| matches!(
                o,
                ClientOutput::ScheduleTimer { expire_at, .. } if *expire_at == exp
            )),
        "reversing LocalInference closure on Day order must re-arm ScheduleTimer"
    );
    creg.check_invariants().expect("creg invariants");
}
