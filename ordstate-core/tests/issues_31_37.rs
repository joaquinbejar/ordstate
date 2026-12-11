//! Regression tests for `ordstate-core` issues #31–#36.

#![cfg(all(feature = "venue", feature = "client"))]

use ordstate_core::prelude::*;

fn cid(s: &str) -> ClOrdId {
    ClOrdId::try_new(s.as_bytes()).expect("valid cl_ord_id")
}

fn vid(s: &str) -> VenueOrderId {
    VenueOrderId::try_new(s.as_bytes()).expect("valid venue_order_id")
}

fn inst(s: &str) -> InstrumentId {
    InstrumentId::try_new(s.as_bytes()).expect("valid instrument_id")
}

fn eid(s: &str) -> ExecId {
    ExecId::try_new(s.as_bytes()).expect("valid exec_id")
}

fn qty(m: i64) -> Qty {
    Qty::try_new(m, 0).expect("valid qty")
}

fn nz_qty(m: i64) -> NonZeroQty {
    NonZeroQty::try_new(m, 0).expect("valid nz_qty")
}

fn px(m: i64) -> Price {
    Price::try_new(m, 2).expect("valid px")
}

#[test]
fn test_issue31_client_buffer_too_small_does_not_mutate_aliases() {
    // Reproduction 1: 0-length buffer on OnExecution must not bind venue_order_id.
    let mut reg =
        ClientRegistry::try_new(RegistryConfig::for_orders(2, [7; 16])).expect("client reg");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];
    let k = reg
        .apply(
            ClientInput::SendNew {
                cl_ord_id: cid("C1"),
                instrument_id: inst("AAPL"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                exec_inst: ExecInstFlags::NONE,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: nz_qty(100),
                limit_px: Some(px(10000)),
                stop_px: None,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                expire_at: None,
                user_data: UserData(0),
                ts: Timestamp(1),
            },
            &mut buf,
        )
        .expect("send_new")
        .key
        .expect("key");

    let mut empty: [Option<ClientOutput>; 0] = [];
    let err = reg.apply(
        ClientInput::OnExecution {
            target: OrderRef::Key(k),
            cl_ord_id: None,
            venue_order_id: Some(vid("V1")),
            exec_id: eid("E1"),
            obs_boundary: ObsBoundary::try_new(1, 1).ok(),
            last_qty: nz_qty(10),
            last_px: px(10000),
            reported_cum: Some(qty(10)),
            reported_leaves: Some(qty(90)),
            reported_avg_px: None,
            reported_status: None,
            alias_segment: None,
            freshness_proven: true,
            ts: Timestamp(2),
        },
        &mut empty,
    );
    assert!(matches!(
        err,
        Err(OrdstateError::Storage(StorageError::BufferTooSmall { .. }))
    ));
    assert_eq!(reg.resolve_venue_order_id(&vid("V1")), None);
    assert_eq!(reg.get_venue_order_id(k).expect("vid"), None);

    // Reproduction 2: grow-and-retry must not evict V1 from the retired alias ring and lose E5.
    let _ = reg
        .apply(
            ClientInput::OnAckNew {
                target: OrderRef::Key(k),
                cl_ord_id: None,
                venue_order_id: Some(vid("V1")),
                obs_boundary: ObsBoundary::try_new(1, 2).ok(),
                ts: Timestamp(3),
            },
            &mut buf,
        )
        .expect("ack V1");

    // Fill E1 carries V2 (V1 becomes a retired alias in the 4-slot ring).
    let _ = reg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(k),
                cl_ord_id: None,
                venue_order_id: Some(vid("V2")),
                exec_id: eid("E1"),
                obs_boundary: ObsBoundary::try_new(1, 3).ok(),
                last_qty: nz_qty(10),
                last_px: px(10000),
                reported_cum: Some(qty(10)),
                reported_leaves: Some(qty(90)),
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: true,
                ts: Timestamp(4),
            },
            &mut buf,
        )
        .expect("E1");

    // Fills E2, E3, E4 carry X1, X2, X3, filling the remaining 3 slots of the 4-slot ring.
    for (i, (ex_s, x_s)) in [("E2", "X1"), ("E3", "X2"), ("E4", "X3")]
        .iter()
        .enumerate()
    {
        let seq = 4 + i as u64;
        let cum = 20 + (i as i64) * 10;
        let _ = reg
            .apply(
                ClientInput::OnExecution {
                    target: OrderRef::Key(k),
                    cl_ord_id: Some(cid(x_s)),
                    venue_order_id: None,
                    exec_id: eid(ex_s),
                    obs_boundary: ObsBoundary::try_new(1, seq).ok(),
                    last_qty: nz_qty(10),
                    last_px: px(10000),
                    reported_cum: Some(qty(cum)),
                    reported_leaves: Some(qty(100 - cum)),
                    reported_avg_px: None,
                    reported_status: None,
                    alias_segment: None,
                    freshness_proven: true,
                    ts: Timestamp(5 + i as u64),
                },
                &mut buf,
            )
            .expect("fill");
    }

    // E5 addressed by retired VenueOrderId(V1) carrying new ClOrdId(X4):
    // First attempt with 0-length buffer fails with BufferTooSmall and MUST NOT evict V1.
    let e5 = ClientInput::OnExecution {
        target: OrderRef::VenueOrderId(vid("V1")),
        cl_ord_id: Some(cid("X4")),
        venue_order_id: None,
        exec_id: eid("E5"),
        obs_boundary: ObsBoundary::try_new(1, 7).ok(),
        last_qty: nz_qty(10),
        last_px: px(10000),
        reported_cum: Some(qty(50)),
        reported_leaves: Some(qty(50)),
        reported_avg_px: None,
        reported_status: None,
        alias_segment: None,
        freshness_proven: true,
        ts: Timestamp(10),
    };
    let r_small = reg.apply(e5, &mut empty);
    assert!(matches!(
        r_small,
        Err(OrdstateError::Storage(StorageError::BufferTooSmall { .. }))
    ));
    assert_eq!(reg.resolve_venue_order_id(&vid("V1")), Some(k));
    assert_eq!(reg.resolve_cl_ord_id(&cid("X4")), None);

    // Retry with adequate buffer succeeds and records the fill (cum_executed = 50).
    let r_retry = reg.apply(e5, &mut buf).expect("retry E5");
    assert_eq!(r_retry.outcome, Outcome::Applied);
    assert_eq!(reg.get_order(k).expect("view").cum_executed.mantissa(), 50);
    assert!(reg.check_invariants().is_ok());
}

#[test]
fn test_issue32_replay_record_buffer_too_small_is_atomic() {
    // Venue side: ClientNewOrder + VenuePurge on 0-length buffer must not mutate state.
    let mut src =
        VenueRegistry::try_new(RegistryConfig::for_orders(4, [11; 16])).expect("src venue");
    let mut rep =
        VenueRegistry::try_new(RegistryConfig::for_orders(4, [11; 16])).expect("rep venue");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];
    let mut empty: [Option<VenueOutput>; 0] = [];

    let k = src
        .apply(
            VenueInput::ClientNewOrder {
                cl_ord_id: cid("V-C1"),
                instrument_id: inst("AAPL"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                exec_inst: ExecInstFlags::NONE,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: qty(100),
                limit_px: Some(px(15000)),
                stop_px: None,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                expire_at: None,
                user_data: UserData(0),
                report_exec_id: eid("REJ-1"),
                ts: Timestamp(1),
            },
            &mut buf,
        )
        .expect("new")
        .key
        .expect("key");
    let rec_new = src.last_record().to_vec();

    // 0-length buffer fails atomically without allocating the order.
    let err = rep.replay_record(&rec_new, &mut empty);
    assert!(matches!(
        err,
        Err(OrdstateError::Storage(StorageError::BufferTooSmall {
            outputs_required: 1,
            ..
        }))
    ));
    assert_eq!(rep.len(), 0);

    // Retry with adequate buffer succeeds and creates the order.
    let ok = rep.replay_record(&rec_new, &mut buf).expect("retry new");
    assert_eq!(ok.key, Some(k));
    assert_eq!(ok.outcome, Outcome::Applied);
    assert_eq!(rep.len(), 1);

    // Reject & purge: test VenuePurge replay atomicity on 0-length buffer.
    let _ = src
        .apply(
            VenueInput::EngineRejectNew {
                key: k,
                exec_id: eid("EX-REJ"),
                reason: OrdRejReason::Other,
                venue_code: 0,
                ts: Timestamp(2),
            },
            &mut buf,
        )
        .expect("reject");
    let rec_rej = src.last_record().to_vec();
    let _ = rep
        .replay_record(&rec_rej, &mut buf)
        .expect("replay reject");

    let _ = src
        .apply(
            VenueInput::VenuePurge {
                key: k,
                confirm_discard_history: true,
                ts: Timestamp(3),
            },
            &mut buf,
        )
        .expect("purge");
    let rec_purge = src.last_record().to_vec();

    let err_purge = rep.replay_record(&rec_purge, &mut empty);
    assert!(matches!(
        err_purge,
        Err(OrdstateError::Storage(StorageError::BufferTooSmall {
            outputs_required: 1,
            ..
        }))
    ));
    assert_eq!(rep.len(), 1);
    let ok_purge = rep
        .replay_record(&rec_purge, &mut buf)
        .expect("retry purge");
    assert_eq!(ok_purge.outcome, Outcome::Applied);
    assert_eq!(rep.len(), 0);

    // Client side: AdoptOrder emits OrderAdopted (non-side-effect); 0-length buffer is atomic.
    let mut csrc = ClientRegistry::try_new(RegistryConfig::for_orders(4, [12; 16])).expect("csrc");
    let mut crep = ClientRegistry::try_new(RegistryConfig::for_orders(4, [12; 16])).expect("crep");
    let mut cbuf = [None; MAX_OUTPUTS_PER_CALL];
    let mut cempty: [Option<ClientOutput>; 0] = [];
    let _ = csrc
        .apply(
            ClientInput::AdoptOrder {
                cl_ord_id: Some(cid("AD-1")),
                venue_order_id: Some(vid("VAD-1")),
                instrument_id: inst("MSFT"),
                snapshot: OrderSnapshot {
                    side: Side::Buy,
                    ord_type: OrdType::Limit,
                    tif: TimeInForce::Gtc,
                    ack: AckState::Acknowledged,
                    closure: ClosureState::Open,
                    reported_status: Some(ReportedStatus::new(b'0')),
                    order_qty: nz_qty(100),
                    limit_px: Some(px(20000)),
                    stop_px: None,
                    expire_at: None,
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
                user_data: UserData(0),
                ts: Timestamp(1),
            },
            &mut cbuf,
        )
        .expect("adopt");
    let rec_adopt = csrc.last_record().to_vec();

    let cerr = crep.replay_record(&rec_adopt, &mut cempty);
    assert!(matches!(
        cerr,
        Err(OrdstateError::Storage(StorageError::BufferTooSmall {
            outputs_required: 1,
            ..
        }))
    ));
    assert_eq!(crep.len(), 0);
    let cok = crep
        .replay_record(&rec_adopt, &mut cbuf)
        .expect("retry adopt");
    assert_eq!(cok.outcome, Outcome::Applied);
    assert_eq!(crep.len(), 1);
}

#[test]
fn test_issue33_self_eviction_preserves_history_incomplete() {
    // Venue side: allow_venue_ledger_eviction = true, max_seen_reports = 4.
    let mut vcfg = RegistryConfig::for_orders(2, [13; 16]);
    vcfg.allow_venue_ledger_eviction = true;
    vcfg.max_seen_reports = 4;
    let mut vreg = VenueRegistry::try_new(vcfg).expect("vreg");
    let mut vbuf = [None; MAX_OUTPUTS_PER_CALL];

    let vk = vreg
        .apply(
            VenueInput::ClientNewOrder {
                cl_ord_id: cid("VA"),
                instrument_id: inst("AAPL"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                exec_inst: ExecInstFlags::NONE,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: qty(100),
                limit_px: Some(px(10000)),
                stop_px: None,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                expire_at: None,
                user_data: UserData(0),
                report_exec_id: eid("REJ-VA"),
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
                exec_id: eid("ACK-VA"),
                venue_order_id: vid("VV1"),
                ts: Timestamp(2),
            },
            &mut vbuf,
        )
        .expect("ack");
    let _ = vreg
        .apply(
            VenueInput::EngineFill {
                key: vk,
                exec_id: eid("E1"),
                last_qty: nz_qty(10),
                last_px: px(10000),
                ts: Timestamp(3),
            },
            &mut vbuf,
        )
        .expect("E1");
    // C1, C2, C3 fill the 4-slot seen pool; C1 and C2 become unpinned.
    for (i, (c_id, ref_id, q)) in [("C1", "E1", 9), ("C2", "C1", 8), ("C3", "C2", 7)]
        .iter()
        .enumerate()
    {
        let _ = vreg
            .apply(
                VenueInput::EngineCorrect {
                    key: vk,
                    exec_id: eid(c_id),
                    exec_ref_id: eid(ref_id),
                    new_qty: nz_qty(*q),
                    new_px: px(10000),
                    reopen: false,
                    ts: Timestamp(4 + i as u64),
                },
                &mut vbuf,
            )
            .expect("correct");
    }
    assert!(!vreg.get_order(vk).expect("v").history_incomplete);

    // Fill E2 on the SAME order vk evicts C1 -> history_incomplete MUST latch true!
    let _ = vreg
        .apply(
            VenueInput::EngineFill {
                key: vk,
                exec_id: eid("E2"),
                last_qty: nz_qty(5),
                last_px: px(10000),
                ts: Timestamp(10),
            },
            &mut vbuf,
        )
        .expect("E2");
    assert!(
        vreg.get_order(vk).expect("v after E2").history_incomplete,
        "venue self-eviction must preserve history_incomplete = true"
    );

    // Client side: max_seen_reports = 3, chained C1 then C2, then fill E2 on SAME order evicts C1.
    let mut ccfg = RegistryConfig::for_orders(2, [14; 16]);
    ccfg.max_seen_reports = 3;
    let mut creg = ClientRegistry::try_new(ccfg).expect("creg");
    let mut cbuf = [None; MAX_OUTPUTS_PER_CALL];

    let ck = creg
        .apply(
            ClientInput::SendNew {
                cl_ord_id: cid("CA"),
                instrument_id: inst("AAPL"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                exec_inst: ExecInstFlags::NONE,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: nz_qty(100),
                limit_px: Some(px(10000)),
                stop_px: None,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                expire_at: None,
                user_data: UserData(0),
                ts: Timestamp(1),
            },
            &mut cbuf,
        )
        .expect("send")
        .key
        .expect("ck");
    let _ = creg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(ck),
                cl_ord_id: None,
                venue_order_id: Some(vid("CV1")),
                exec_id: eid("E1"),
                obs_boundary: ObsBoundary::try_new(1, 1).ok(),
                last_qty: nz_qty(10),
                last_px: px(10000),
                reported_cum: Some(qty(10)),
                reported_leaves: Some(qty(90)),
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: true,
                ts: Timestamp(2),
            },
            &mut cbuf,
        )
        .expect("E1");
    let _ = creg
        .apply(
            ClientInput::OnTradeCorrect {
                target: OrderRef::Key(ck),
                cl_ord_id: None,
                venue_order_id: None,
                exec_id: eid("C1"),
                exec_ref_id: eid("E1"),
                obs_boundary: ObsBoundary::try_new(1, 2).ok(),
                rev_num: Some(1),
                new_qty: nz_qty(9),
                new_px: px(10000),
                reported_cum: Some(qty(9)),
                reported_leaves: Some(qty(91)),
                reported_status: None,
                freshness_proven: true,
                predecessor_proven: true,
                ts: Timestamp(3),
            },
            &mut cbuf,
        )
        .expect("C1");
    let _ = creg
        .apply(
            ClientInput::OnTradeCorrect {
                target: OrderRef::Key(ck),
                cl_ord_id: None,
                venue_order_id: None,
                exec_id: eid("C2"),
                exec_ref_id: eid("C1"),
                obs_boundary: ObsBoundary::try_new(1, 3).ok(),
                rev_num: Some(2),
                new_qty: nz_qty(8),
                new_px: px(10000),
                reported_cum: Some(qty(8)),
                reported_leaves: Some(qty(92)),
                reported_status: None,
                freshness_proven: true,
                predecessor_proven: true,
                ts: Timestamp(4),
            },
            &mut cbuf,
        )
        .expect("C2");
    assert!(!creg.get_order(ck).expect("c").history_incomplete);

    // Fill E2 on the SAME order evicts C1 (unpinned) -> history_incomplete must be true!
    let _ = creg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(ck),
                cl_ord_id: None,
                venue_order_id: None,
                exec_id: eid("E2"),
                obs_boundary: ObsBoundary::try_new(1, 4).ok(),
                last_qty: nz_qty(5),
                last_px: px(10000),
                reported_cum: Some(qty(13)),
                reported_leaves: Some(qty(87)),
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: true,
                ts: Timestamp(5),
            },
            &mut cbuf,
        )
        .expect("E2");
    assert!(
        creg.get_order(ck).expect("c after E2").history_incomplete,
        "client self-eviction must preserve history_incomplete = true"
    );

    // Duplicate C1 with freshness_proven = false must now return Uncertain(EvictedLedgerUnproven).
    let r_dup = creg
        .apply(
            ClientInput::OnTradeCorrect {
                target: OrderRef::Key(ck),
                cl_ord_id: None,
                venue_order_id: None,
                exec_id: eid("C1"),
                exec_ref_id: eid("E1"),
                obs_boundary: ObsBoundary::try_new(1, 2).ok(),
                rev_num: Some(1),
                new_qty: nz_qty(9),
                new_px: px(10000),
                reported_cum: Some(qty(9)),
                reported_leaves: Some(qty(91)),
                reported_status: None,
                freshness_proven: false,
                predecessor_proven: true,
                ts: Timestamp(6),
            },
            &mut cbuf,
        )
        .expect("dup C1");
    assert_eq!(
        r_dup.outcome,
        Outcome::Uncertain(UncertainReason::EvictedLedgerUnproven)
    );
}

#[test]
fn test_issue34_adopted_order_accepts_first_exec_inst_and_conflicts_reported_once() {
    let mut creg = ClientRegistry::try_new(RegistryConfig::for_orders(4, [15; 16])).expect("creg");
    let mut cbuf = [None; MAX_OUTPUTS_PER_CALL];

    // 1. Adopted order with exec_inst = NONE accepts the first reported ALL_OR_NONE cleanly.
    let k = creg
        .apply(
            ClientInput::AdoptOrder {
                cl_ord_id: Some(cid("AD-AON")),
                venue_order_id: Some(vid("VAD-AON")),
                instrument_id: inst("AAPL"),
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
                    exec_inst: ExecInstFlags::NONE,
                    display_qty: None,
                    min_qty: None,
                    price_spec: PriceSpec::None,
                    cum_qty: qty(0),
                    leaves_qty: Some(qty(100)),
                    avg_px: None,
                    obs_boundary: ObsBoundary::try_new(1, 4).ok(),
                },
                user_data: UserData(0),
                ts: Timestamp(1),
            },
            &mut cbuf,
        )
        .expect("adopt")
        .key
        .expect("k");

    for seq in 5..=8u64 {
        let r = creg
            .apply(
                ClientInput::OnOrderSnapshot {
                    target: OrderRef::Key(k),
                    cl_ord_id: None,
                    venue_order_id: Some(vid("VAD-AON")),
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
                        exec_inst: ExecInstFlags::from_bits(ExecInstFlags::ALL_OR_NONE),
                        display_qty: None,
                        min_qty: None,
                        price_spec: PriceSpec::None,
                        cum_qty: qty(0),
                        leaves_qty: Some(qty(100)),
                        avg_px: None,
                        obs_boundary: ObsBoundary::try_new(1, seq).ok(),
                    },
                    authoritative: true,
                    cutover_proven: true,
                    resolved_cancel_req_id: None,
                    resolved_replace_req_id: None,
                    ts: Timestamp(seq),
                },
                &mut cbuf,
            )
            .expect("poll");
        assert!(
            !cbuf[..r.outputs_written]
                .iter()
                .flatten()
                .any(|o| matches!(o, ClientOutput::InvalidTermsForOrdType { .. })),
            "adopted order must accept first reported exec_inst without InvalidTermsForOrdType"
        );
        assert!(creg.get_order(k).expect("v").exec_inst.is_all_or_none());
    }

    // Subsequent partial fill + cancel triggers AllOrNonePartialClosure because ALL_OR_NONE was accepted.
    let _ = creg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(k),
                cl_ord_id: None,
                venue_order_id: Some(vid("VAD-AON")),
                exec_id: eid("AON-E1"),
                obs_boundary: ObsBoundary::try_new(1, 9).ok(),
                last_qty: nz_qty(40),
                last_px: px(15000),
                reported_cum: Some(qty(40)),
                reported_leaves: Some(qty(60)),
                reported_avg_px: None,
                reported_status: Some(ReportedStatus::new(b'1')),
                alias_segment: None,
                freshness_proven: true,
                ts: Timestamp(9),
            },
            &mut cbuf,
        )
        .expect("fill");
    let r_cxl = creg
        .apply(
            ClientInput::OnCanceled {
                target: OrderRef::Key(k),
                cl_ord_id: None,
                venue_order_id: Some(vid("VAD-AON")),
                obs_boundary: ObsBoundary::try_new(1, 10).ok(),
                reported_cum: Some(qty(40)),
                reported_leaves: None,
                reported_avg_px: None,
                ts: Timestamp(10),
            },
            &mut cbuf,
        )
        .expect("cancel");
    assert!(
        cbuf[..r_cxl.outputs_written]
            .iter()
            .flatten()
            .any(|o| matches!(o, ClientOutput::AllOrNonePartialClosure { .. }))
    );

    // 2. Conflicting exec_inst on an order with established flags is reported ONCE, not on every poll.
    let k2 = creg
        .apply(
            ClientInput::SendNew {
                cl_ord_id: cid("S-AON"),
                instrument_id: inst("AAPL"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                exec_inst: ExecInstFlags::from_bits(ExecInstFlags::ALL_OR_NONE),
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: nz_qty(100),
                limit_px: Some(px(15000)),
                stop_px: None,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                expire_at: None,
                user_data: UserData(0),
                ts: Timestamp(20),
            },
            &mut cbuf,
        )
        .expect("send")
        .key
        .expect("k2");

    let mut conflict_count = 0usize;
    for seq in 21..=24u64 {
        let r = creg
            .apply(
                ClientInput::OnOrderSnapshot {
                    target: OrderRef::Key(k2),
                    cl_ord_id: None,
                    venue_order_id: Some(vid("VS-AON")),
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
                        obs_boundary: ObsBoundary::try_new(1, seq).ok(),
                    },
                    authoritative: true,
                    cutover_proven: true,
                    resolved_cancel_req_id: None,
                    resolved_replace_req_id: None,
                    ts: Timestamp(seq),
                },
                &mut cbuf,
            )
            .expect("poll conflict");
        if cbuf[..r.outputs_written]
            .iter()
            .flatten()
            .any(|o| matches!(o, ClientOutput::InvalidTermsForOrdType { .. }))
        {
            conflict_count += 1;
        }
    }
    assert_eq!(
        conflict_count, 1,
        "exec_inst conflict must be reported once"
    );
    assert!(creg.get_order(k2).expect("v2").exec_inst.is_all_or_none());
}

#[test]
fn test_issue35_o1_find_exec_by_ref_and_anchor_epoch_untrusted() {
    let mut cfg = RegistryConfig::for_orders(2, [16; 16]);
    cfg.max_execs_per_order = 2_000;
    cfg.max_ledger_entries = 2_500;
    cfg.max_seen_reports = 3_000;
    let mut vreg = VenueRegistry::try_new(cfg).expect("vreg");
    let mut vbuf = [None; MAX_OUTPUTS_PER_CALL];

    let vk = vreg
        .apply(
            VenueInput::ClientNewOrder {
                cl_ord_id: cid("BIG-V"),
                instrument_id: inst("ES"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                exec_inst: ExecInstFlags::NONE,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: qty(10_000),
                limit_px: Some(px(500000)),
                stop_px: None,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                expire_at: None,
                user_data: UserData(0),
                report_exec_id: eid("R-BIG"),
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
                exec_id: eid("A-BIG"),
                venue_order_id: vid("VBIG"),
                ts: Timestamp(2),
            },
            &mut vbuf,
        )
        .expect("ack");

    for i in 0..1_000u32 {
        let ex_str = format!("F-{i}");
        let _ = vreg
            .apply(
                VenueInput::EngineFill {
                    key: vk,
                    exec_id: eid(&ex_str),
                    last_qty: nz_qty(2),
                    last_px: px(500000),
                    ts: Timestamp(10 + u64::from(i)),
                },
                &mut vbuf,
            )
            .expect("fill");
    }

    // Correct both the first and the last fill in O(1) via seen_slot.exec_slot.
    let _ = vreg
        .apply(
            VenueInput::EngineCorrect {
                key: vk,
                exec_id: eid("CORR-LAST"),
                exec_ref_id: eid("F-999"),
                new_qty: nz_qty(3),
                new_px: px(500000),
                reopen: false,
                ts: Timestamp(2000),
            },
            &mut vbuf,
        )
        .expect("correct last");
    let _ = vreg
        .apply(
            VenueInput::EngineCorrect {
                key: vk,
                exec_id: eid("CORR-FIRST"),
                exec_ref_id: eid("F-0"),
                new_qty: nz_qty(1),
                new_px: px(500000),
                reopen: false,
                ts: Timestamp(2001),
            },
            &mut vbuf,
        )
        .expect("correct first");
    assert_eq!(
        vreg.get_order(vk).expect("v").cum_executed.mantissa(),
        2_000
    );
    assert!(vreg.check_invariants().is_ok());

    // Client side: O(1) anchor epoch marks pre-snapshot fills untrusted, post-snapshot fills trusted.
    let mut creg = ClientRegistry::try_new(cfg).expect("creg");
    let mut cbuf = [None; MAX_OUTPUTS_PER_CALL];
    let ck = creg
        .apply(
            ClientInput::SendNew {
                cl_ord_id: cid("BIG-C"),
                instrument_id: inst("ES"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                exec_inst: ExecInstFlags::NONE,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: nz_qty(10_000),
                limit_px: Some(px(500000)),
                stop_px: None,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                expire_at: None,
                user_data: UserData(0),
                ts: Timestamp(1),
            },
            &mut cbuf,
        )
        .expect("send")
        .key
        .expect("ck");
    for i in 1..=200u64 {
        let ex_str = format!("CF-{i}");
        let _ = creg
            .apply(
                ClientInput::OnExecution {
                    target: OrderRef::Key(ck),
                    cl_ord_id: None,
                    venue_order_id: Some(vid("CBIG")),
                    exec_id: eid(&ex_str),
                    obs_boundary: ObsBoundary::try_new(1, i).ok(),
                    last_qty: nz_qty(2),
                    last_px: px(500000),
                    reported_cum: Some(qty((i * 2) as i64)),
                    reported_leaves: Some(qty(10_000 - (i * 2) as i64)),
                    reported_avg_px: None,
                    reported_status: None,
                    alias_segment: None,
                    freshness_proven: true,
                    ts: Timestamp(10 + i),
                },
                &mut cbuf,
            )
            .expect("fill");
    }
    // Authoritative snapshot advances anchor_epoch in O(1).
    let r_snap = creg
        .apply(
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(ck),
                cl_ord_id: None,
                venue_order_id: Some(vid("CBIG")),
                snapshot: OrderSnapshot {
                    side: Side::Buy,
                    ord_type: OrdType::Limit,
                    tif: TimeInForce::Gtc,
                    ack: AckState::Acknowledged,
                    closure: ClosureState::Open,
                    reported_status: Some(ReportedStatus::new(b'1')),
                    order_qty: nz_qty(10_000),
                    limit_px: Some(px(500000)),
                    stop_px: None,
                    expire_at: None,
                    is_triggered: false,
                    exec_inst: ExecInstFlags::NONE,
                    display_qty: None,
                    min_qty: None,
                    price_spec: PriceSpec::None,
                    cum_qty: qty(400),
                    leaves_qty: Some(qty(9_600)),
                    avg_px: Some(px(500000)),
                    obs_boundary: ObsBoundary::try_new(1, 201).ok(),
                },
                authoritative: true,
                cutover_proven: true,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: Timestamp(500),
            },
            &mut cbuf,
        )
        .expect("snap");
    assert_eq!(r_snap.outcome, Outcome::Applied);

    // Pre-anchor fill CF-1 is untrusted without predecessor_proven.
    let r_untrusted = creg
        .apply(
            ClientInput::OnTradeCancel {
                target: OrderRef::Key(ck),
                cl_ord_id: None,
                venue_order_id: None,
                exec_id: eid("BUST-PRE"),
                exec_ref_id: eid("CF-1"),
                obs_boundary: ObsBoundary::try_new(1, 202).ok(),
                rev_num: Some(1),
                reported_cum: Some(qty(398)),
                reported_leaves: Some(qty(9_602)),
                reported_status: None,
                freshness_proven: true,
                predecessor_proven: false,
                ts: Timestamp(501),
            },
            &mut cbuf,
        )
        .expect("bust pre");
    assert_eq!(
        r_untrusted.outcome,
        Outcome::Uncertain(UncertainReason::UntrustedCorrectionBase)
    );

    // Post-anchor fill CF-201 IS trusted even with predecessor_proven = false!
    let _ = creg
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(ck),
                cl_ord_id: None,
                venue_order_id: None,
                exec_id: eid("CF-201"),
                obs_boundary: ObsBoundary::try_new(1, 203).ok(),
                last_qty: nz_qty(2),
                last_px: px(500000),
                reported_cum: Some(qty(402)),
                reported_leaves: Some(qty(9_598)),
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: true,
                ts: Timestamp(502),
            },
            &mut cbuf,
        )
        .expect("post fill");
    let r_trusted = creg
        .apply(
            ClientInput::OnTradeCancel {
                target: OrderRef::Key(ck),
                cl_ord_id: None,
                venue_order_id: None,
                exec_id: eid("BUST-POST"),
                exec_ref_id: eid("CF-201"),
                obs_boundary: ObsBoundary::try_new(1, 204).ok(),
                rev_num: Some(1),
                reported_cum: Some(qty(400)),
                reported_leaves: Some(qty(9_600)),
                reported_status: None,
                freshness_proven: true,
                predecessor_proven: false,
                ts: Timestamp(503),
            },
            &mut cbuf,
        )
        .expect("bust post");
    assert_eq!(r_trusted.outcome, Outcome::Applied);
    assert!(creg.check_invariants().is_ok());
}
