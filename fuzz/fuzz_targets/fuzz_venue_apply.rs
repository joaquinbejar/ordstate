#![no_main]

mod common;

use common::Cursor;
use libfuzzer_sys::fuzz_target;
use ordstate_core::prelude::*;
use ordstate_core::types::fixed::RawNotional;

fuzz_target!(|data: &[u8]| {
    let mut cur = Cursor::new(data);
    let mut reg = VenueRegistry::try_new(RegistryConfig::for_orders(8, [0xA1; 16])).expect("reg");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];
    let mut keys: Vec<OrderKey> = Vec::new();
    let mut ts_val = 100u64;

    for _ in 0..64 {
        if cur.is_empty() {
            break;
        }
        ts_val = ts_val.saturating_add(10);
        let ts = Timestamp(ts_val);
        let key = if keys.is_empty() {
            OrderKey::from_raw(0x0001_0000_0000_0000).expect("k")
        } else {
            keys[usize::from(cur.u8()) % keys.len()]
        };

        let input = match cur.u8() % 18 {
            0 => {
                let ord_type = match cur.u8() % 7 {
                    0 => OrdType::Market,
                    1 => OrdType::Limit,
                    2 => OrdType::Stop,
                    3 => OrdType::StopLimit,
                    4 => OrdType::TrailingStop,
                    5 => OrdType::TrailingStopLimit,
                    _ => OrdType::Pegged,
                };
                let tif = match cur.u8() % 7 {
                    0 => TimeInForce::Day,
                    1 => TimeInForce::Gtc,
                    2 => TimeInForce::Gtd,
                    3 => TimeInForce::Ioc,
                    4 => TimeInForce::Fok,
                    5 => TimeInForce::AtTheOpen,
                    _ => TimeInForce::AtTheClose,
                };
                let exec_inst = match cur.u8() % 4 {
                    0 => ExecInstFlags::NONE,
                    1 => ExecInstFlags::from_bits(ExecInstFlags::POST_ONLY),
                    2 => ExecInstFlags::from_bits(ExecInstFlags::ALL_OR_NONE),
                    _ => ExecInstFlags::from_bits(
                        ExecInstFlags::POST_ONLY | ExecInstFlags::ALL_OR_NONE,
                    ),
                };
                let price_spec = match cur.u8() % 4 {
                    0 => PriceSpec::None,
                    1 => PriceSpec::Trail(TrailSpec {
                        offset: TrailOffset::Bps(u32::from(cur.u8()) * 40),
                        limit_offset: cur.bool().then(|| cur.price()),
                    }),
                    2 => PriceSpec::Trail(TrailSpec {
                        offset: TrailOffset::Absolute(cur.price()),
                        limit_offset: cur.bool().then(|| cur.price()),
                    }),
                    _ => PriceSpec::Peg(PegSpec {
                        ref_price: PegRefPrice::from_u8(cur.u8() % 4)
                            .unwrap_or(PegRefPrice::Midpoint),
                        offset: cur.bool().then(|| cur.price()),
                    }),
                };
                VenueInput::ClientNewOrder {
                    cl_ord_id: cur.cl_id(),
                    report_exec_id: cur.exec_id(),
                    instrument_id: cur.inst_id(),
                    side: if cur.bool() { Side::Buy } else { Side::Sell },
                    ord_type,
                    tif,
                    term_price_scale: 2,
                    term_qty_scale: 0,
                    qty: cur.qty(),
                    limit_px: cur.bool().then(|| cur.price()),
                    stop_px: cur.bool().then(|| cur.price()),
                    expire_at: cur.bool().then(|| Timestamp(ts_val + 500)),
                    exec_inst,
                    display_qty: cur.bool().then(|| cur.qty()),
                    min_qty: cur.bool().then(|| cur.qty()),
                    price_spec,
                    user_data: UserData(cur.u64()),
                    ts,
                }
            }
            1 => VenueInput::ClientCancelRequest {
                cl_ord_id: cur.cl_id(),
                orig_cl_ord_id: cur.cl_id(),
                report_exec_id: cur.exec_id(),
                ts,
            },
            2 => VenueInput::ClientReplaceRequest {
                cl_ord_id: cur.cl_id(),
                orig_cl_ord_id: cur.cl_id(),
                report_exec_id: cur.exec_id(),
                new_qty: cur.qty(),
                new_limit_px: match cur.u8() % 3 {
                    0 => FieldUpdate::Keep,
                    1 => FieldUpdate::Set(cur.price()),
                    _ => FieldUpdate::Clear,
                },
                new_stop_px: match cur.u8() % 3 {
                    0 => FieldUpdate::Keep,
                    1 => FieldUpdate::Set(cur.price()),
                    _ => FieldUpdate::Clear,
                },
                new_expire_at: match cur.u8() % 3 {
                    0 => FieldUpdate::Keep,
                    1 => FieldUpdate::Set(Timestamp(ts_val + 1000)),
                    _ => FieldUpdate::Clear,
                },
                new_display_qty: match cur.u8() % 3 {
                    0 => FieldUpdate::Keep,
                    1 => FieldUpdate::Set(cur.qty()),
                    _ => FieldUpdate::Clear,
                },
                new_min_qty: match cur.u8() % 3 {
                    0 => FieldUpdate::Keep,
                    1 => FieldUpdate::Set(cur.qty()),
                    _ => FieldUpdate::Clear,
                },
                new_price_spec: match cur.u8() % 3 {
                    0 => FieldUpdate::Keep,
                    1 => FieldUpdate::Set(PriceSpec::Trail(TrailSpec {
                        offset: TrailOffset::Bps(100),
                        limit_offset: cur.bool().then(|| cur.price()),
                    })),
                    _ => FieldUpdate::Clear,
                },
                ts,
            },
            3 => VenueInput::EngineAcceptNew {
                key,
                exec_id: cur.exec_id(),
                venue_order_id: cur.ven_id(),
                ts,
            },
            4 => VenueInput::EngineRejectNew {
                key,
                exec_id: cur.exec_id(),
                reason: OrdRejReason::Other,
                venue_code: i32::from(cur.u8()),
                ts,
            },
            5 => VenueInput::EngineAcceptCancel {
                key,
                exec_id: cur.exec_id(),
                req_cl_ord_id: cur.bool().then(|| cur.cl_id()),
                ts,
            },
            6 => VenueInput::EngineRejectCancel {
                key,
                req_cl_ord_id: cur.cl_id(),
                reason: CxlRejReason::TooLateToCancel,
                venue_code: i32::from(cur.u8()),
                ts,
            },
            7 => VenueInput::EngineAcceptReplace {
                key,
                exec_id: cur.exec_id(),
                req_cl_ord_id: cur.cl_id(),
                new_venue_order_id: cur.bool().then(|| cur.ven_id()),
                ts,
            },
            8 => VenueInput::EngineRejectReplace {
                key,
                req_cl_ord_id: cur.cl_id(),
                reason: CxlRejReason::TooLateToCancel,
                venue_code: i32::from(cur.u8()),
                ts,
            },
            9 => VenueInput::EngineFill {
                key,
                exec_id: cur.exec_id(),
                last_qty: cur.nz_qty(),
                last_px: cur.price(),
                ts,
            },
            10 => VenueInput::EngineBust {
                key,
                exec_id: cur.exec_id(),
                exec_ref_id: cur.exec_id(),
                reopen: cur.bool(),
                ts,
            },
            11 => VenueInput::EngineCorrect {
                key,
                exec_id: cur.exec_id(),
                exec_ref_id: cur.exec_id(),
                new_qty: cur.nz_qty(),
                new_px: cur.price(),
                reopen: cur.bool(),
                ts,
            },
            12 => VenueInput::EngineTriggerStop {
                key,
                exec_id: cur.bool().then(|| cur.exec_id()),
                triggered_stop_px: cur.bool().then(|| cur.price()),
                activated_limit_px: cur.bool().then(|| cur.price()),
                ts,
            },
            13 => VenueInput::EngineExpire {
                key,
                exec_id: cur.exec_id(),
                expected_deadline_rev: cur
                    .bool()
                    .then(|| DeadlineRev::new(u64::from(cur.u8() % 4))),
                ts,
            },
            14 => VenueInput::VenueTimer {
                key,
                deadline_rev: DeadlineRev::new(u64::from(cur.u8() % 4)),
                now: Timestamp(ts_val + 1000),
            },
            15 => VenueInput::VenueImportOrder {
                snapshot: VenueOrderSnapshot {
                    instrument_id: cur.inst_id(),
                    active_cl_ord_id: cur.cl_id(),
                    active_venue_order_id: cur.bool().then(|| cur.ven_id()),
                    ack: AckState::Acknowledged,
                    closure: ClosureState::Open,
                    side: Side::Buy,
                    ord_type: OrdType::Limit,
                    tif: TimeInForce::Gtc,
                    is_triggered: false,
                    term_price_scale: 2,
                    term_qty_scale: 0,
                    order_qty: cur.nz_qty(),
                    limit_px: Some(cur.price()),
                    stop_px: None,
                    cum_executed: Qty::ZERO,
                    notional: RawNotional::ZERO,
                    expire_at: None,
                    deadline_rev: DeadlineRev::new(1),
                    exec_inst: ExecInstFlags::NONE,
                    display_qty: None,
                    min_qty: None,
                    price_spec: PriceSpec::None,
                    last_restate_rev: 0,
                    user_data: UserData(0),
                    pending_cancel: None,
                    pending_replace: None,
                },
                ts,
            },
            16 => VenueInput::EngineRestate {
                key,
                exec_id: cur.exec_id(),
                reason: ExecRestatementReason::from_u8(cur.u8() % 8)
                    .unwrap_or(ExecRestatementReason::BrokerOption),
                restate_rev: u64::from(cur.u8() % 6),
                new_stop_px: cur.price(),
                ts,
            },
            _ => VenueInput::VenuePurge {
                key,
                confirm_discard_history: cur.bool(),
                ts,
            },
        };

        if let Ok(r) = reg.apply(input, &mut buf) {
            assert!(r.outputs_written <= MAX_OUTPUTS_PER_CALL);
            let arena_total: usize = buf[..r.outputs_written]
                .iter()
                .flatten()
                .map(VenueOutput::arena_bytes)
                .sum();
            assert!(arena_total <= MAX_ARENA_BYTES_PER_CALL);
            if let Some(k) = r.key
                && !keys.contains(&k)
            {
                keys.push(k);
            }
        }
        reg.check_invariants().expect("venue invariants");
    }
});
