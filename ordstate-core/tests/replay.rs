//! Semantic replay equivalence and side-effect suppression tests for
//! `VenueRegistry` and `ClientRegistry`.

#![cfg(all(feature = "venue", feature = "client"))]

use ordstate_core::prelude::*;
use ordstate_core::replay::codec::{decode_client_input, decode_venue_input};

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

#[test]
fn test_venue_semantic_replay_and_effect_suppression() {
    let cfg = RegistryConfig::for_orders(4, [0x7E; 16]);
    let mut live = VenueRegistry::try_new(cfg).expect("live");
    let mut replayed = VenueRegistry::try_new(cfg).expect("replayed");
    assert_eq!(live.config_digest(), replayed.config_digest());

    let mut lbuf = [None; MAX_OUTPUTS_PER_CALL];
    let mut rbuf = [None; MAX_OUTPUTS_PER_CALL];
    let mut log: Vec<Vec<u8>> = Vec::new();

    // 1. New order + ack + partial fill + bust + cancel + purge
    let k = live
        .apply(
            VenueInput::ClientNewOrder {
                cl_ord_id: id_cl("R1"),
                report_exec_id: id_exec("RR1"),
                instrument_id: id_inst("AAPL"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Day,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: Qty::try_new(100, 0).expect("100"),
                limit_px: Some(Price::try_new(15000, 2).expect("px")),
                stop_px: None,
                expire_at: Some(Timestamp(10_000)),
                exec_inst: ExecInstFlags::NONE,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                user_data: UserData(42),
                ts: Timestamp(1),
            },
            &mut lbuf,
        )
        .expect("new")
        .key
        .expect("k");
    log.push(live.last_record().to_vec());

    let _ = live
        .apply(
            VenueInput::EngineAcceptNew {
                key: k,
                exec_id: id_exec("EA1"),
                venue_order_id: id_ven("V1"),
                ts: Timestamp(2),
            },
            &mut lbuf,
        )
        .expect("ack");
    log.push(live.last_record().to_vec());

    let _ = live
        .apply(
            VenueInput::EngineFill {
                key: k,
                exec_id: id_exec("EF1"),
                last_qty: NonZeroQty::try_new(30, 0).expect("30"),
                last_px: Price::try_new(15000, 2).expect("px"),
                ts: Timestamp(3),
            },
            &mut lbuf,
        )
        .expect("fill");
    log.push(live.last_record().to_vec());

    let _ = live
        .apply(
            VenueInput::EngineBust {
                key: k,
                exec_id: id_exec("EB1"),
                exec_ref_id: id_exec("EF1"),
                reopen: true,
                ts: Timestamp(4),
            },
            &mut lbuf,
        )
        .expect("bust");
    log.push(live.last_record().to_vec());

    // Replay into fresh registry; assert ZERO side-effect outputs emitted during replay!
    for rec in &log {
        let rr = replayed.replay_record(rec, &mut rbuf).expect("replay");
        for out in rbuf[..rr.outputs_written].iter().flatten() {
            assert!(
                !out.is_side_effect(),
                "replay_record must suppress all side-effect outputs, saw {out:?}"
            );
        }
    }

    assert_eq!(
        live.get_order(k).expect("lv"),
        replayed.get_order(k).expect("rv")
    );
    assert_eq!(
        live.get_cl_ord_id(k).expect("lcl"),
        replayed.get_cl_ord_id(k).expect("rcl")
    );
    assert_eq!(
        live.get_venue_order_id(k).expect("lv"),
        replayed.get_venue_order_id(k).expect("rv")
    );

    // Corrupt / truncated / wrong-version records fail cleanly.
    assert!(decode_venue_input(&[]).is_err());
    assert!(decode_venue_input(&[99, 0, 0, 0, 0, 0]).is_err());
    let truncated = &log[0][..log[0].len() - 1];
    assert!(replayed.replay_record(truncated, &mut rbuf).is_err());
}

#[test]
fn test_client_semantic_replay_and_effect_suppression() {
    let cfg = RegistryConfig::for_orders(4, [0x8F; 16]);
    let mut live = ClientRegistry::try_new(cfg).expect("live");
    let mut replayed = ClientRegistry::try_new(cfg).expect("replayed");
    assert_eq!(live.config_digest(), replayed.config_digest());

    let mut lbuf = [None; MAX_OUTPUTS_PER_CALL];
    let mut rbuf = [None; MAX_OUTPUTS_PER_CALL];
    let mut log: Vec<Vec<u8>> = Vec::new();

    let k = live
        .apply(
            ClientInput::SendNew {
                cl_ord_id: id_cl("CR1"),
                instrument_id: id_inst("MSFT"),
                side: Side::Sell,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Day,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: NonZeroQty::try_new(50, 0).expect("50"),
                limit_px: Some(Price::try_new(40000, 2).expect("px")),
                stop_px: None,
                expire_at: Some(Timestamp(20_000)),
                exec_inst: ExecInstFlags::NONE,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                user_data: UserData(7),
                ts: Timestamp(1),
            },
            &mut lbuf,
        )
        .expect("send new")
        .key
        .expect("k");
    log.push(live.last_record().to_vec());

    let _ = live
        .apply(
            ClientInput::OnAckNew {
                target: OrderRef::Key(k),
                cl_ord_id: None,
                venue_order_id: Some(id_ven("CV1")),
                obs_boundary: Some(ObsBoundary::try_new(1, 1).expect("ob")),
                ts: Timestamp(2),
            },
            &mut lbuf,
        )
        .expect("ack");
    log.push(live.last_record().to_vec());

    let _ = live
        .apply(
            ClientInput::OnExecution {
                target: OrderRef::Key(k),
                cl_ord_id: None,
                venue_order_id: Some(id_ven("CV1")),
                obs_boundary: Some(ObsBoundary::try_new(1, 2).expect("ob")),
                exec_id: id_exec("CE1"),
                last_qty: NonZeroQty::try_new(20, 0).expect("20"),
                last_px: Price::try_new(40000, 2).expect("px"),
                reported_cum: Some(Qty::try_new(20, 0).expect("20")),
                reported_leaves: Some(Qty::try_new(30, 0).expect("30")),
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: false,
                ts: Timestamp(3),
            },
            &mut lbuf,
        )
        .expect("exec");
    log.push(live.last_record().to_vec());

    for rec in &log {
        let rr = replayed.replay_record(rec, &mut rbuf).expect("replay");
        for out in rbuf[..rr.outputs_written].iter().flatten() {
            assert!(
                !out.is_side_effect(),
                "client replay_record must suppress all side-effect outputs, saw {out:?}"
            );
        }
    }

    assert_eq!(
        live.get_order(k).expect("lv"),
        replayed.get_order(k).expect("rv")
    );
    assert!(decode_client_input(&[]).is_err());
    assert!(decode_client_input(&[0, 0, 0, 0, 0, 0]).is_err()); // wrong perspective
}
