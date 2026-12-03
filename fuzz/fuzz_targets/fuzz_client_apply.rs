#![no_main]

mod common;

use common::Cursor;
use libfuzzer_sys::fuzz_target;
use ordstate_core::prelude::*;

fuzz_target!(|data: &[u8]| {
    let mut cur = Cursor::new(data);
    let mut reg = ClientRegistry::try_new(RegistryConfig::for_orders(8, [0xB2; 16])).expect("reg");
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
        let target = match cur.u8() % 3 {
            0 => OrderRef::Key(key),
            1 => OrderRef::ClOrdId(cur.cl_id()),
            _ => OrderRef::VenueOrderId(cur.ven_id()),
        };

        let input = match cur.u8() % 20 {
            0 => ClientInput::SendNew {
                cl_ord_id: cur.cl_id(),
                instrument_id: cur.inst_id(),
                side: if cur.bool() { Side::Buy } else { Side::Sell },
                ord_type: cur.ord_type(),
                tif: cur.tif(),
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: cur.nz_qty(),
                limit_px: cur.bool().then(|| cur.price()),
                stop_px: cur.bool().then(|| cur.price()),
                expire_at: cur.bool().then(|| Timestamp(ts_val + 500)),
                exec_inst: cur.exec_inst(),
                display_qty: cur.bool().then(|| cur.nz_qty()),
                min_qty: cur.bool().then(|| cur.nz_qty()),
                price_spec: cur.price_spec(),
                user_data: UserData(cur.u64()),
                ts,
            },
            1 => ClientInput::SendCancel {
                req_cl_ord_id: cur.cl_id(),
                target,
                ts,
            },
            2 => ClientInput::SendReplace {
                req_cl_ord_id: cur.cl_id(),
                target,
                new_qty: cur.nz_qty(),
                new_limit_px: cur.field_update(Cursor::price),
                new_stop_px: cur.field_update(Cursor::price),
                new_expire_at: cur.field_update(|_| Timestamp(ts_val + 1000)),
                new_display_qty: cur.field_update(Cursor::nz_qty),
                new_min_qty: cur.field_update(Cursor::nz_qty),
                new_price_spec: cur.field_update(Cursor::price_spec),
                ts,
            },
            3 => ClientInput::SendFailed {
                req_cl_ord_id: cur.cl_id(),
                reason: LocalRejectReason::TransportDisconnected,
                ts,
            },
            4 => ClientInput::SendAmbiguous {
                req_cl_ord_id: cur.cl_id(),
                ts,
            },
            5 => ClientInput::OrderNotFound {
                target,
                req_cl_ord_id: cur.cl_id(),
                after_completed_send: cur.bool(),
                obs_boundary: cur.ob(),
                ts,
            },
            6 => ClientInput::OnAckNew {
                target,
                cl_ord_id: cur.bool().then(|| cur.cl_id()),
                venue_order_id: cur.bool().then(|| cur.ven_id()),
                obs_boundary: cur.ob(),
                ts,
            },
            7 => ClientInput::OnRejectNew {
                target,
                cl_ord_id: cur.bool().then(|| cur.cl_id()),
                venue_order_id: cur.bool().then(|| cur.ven_id()),
                obs_boundary: cur.ob(),
                reason: OrdRejReason::Other,
                venue_code: i32::from(cur.u8()),
                ts,
            },
            8 => ClientInput::OnExecution {
                target,
                cl_ord_id: cur.bool().then(|| cur.cl_id()),
                venue_order_id: cur.bool().then(|| cur.ven_id()),
                obs_boundary: cur.ob(),
                exec_id: cur.exec_id(),
                last_qty: cur.nz_qty(),
                last_px: cur.price(),
                reported_cum: cur.bool().then(|| cur.qty()),
                reported_leaves: cur.bool().then(|| cur.qty()),
                reported_avg_px: cur.bool().then(|| cur.price()),
                reported_status: cur.bool().then(|| ReportedStatus::new(cur.u8())),
                alias_segment: None,
                freshness_proven: cur.bool(),
                ts,
            },
            9 => ClientInput::OnCanceled {
                target,
                cl_ord_id: cur.bool().then(|| cur.cl_id()),
                venue_order_id: cur.bool().then(|| cur.ven_id()),
                obs_boundary: cur.ob(),
                reported_cum: cur.bool().then(|| cur.qty()),
                reported_leaves: cur.bool().then(|| cur.qty()),
                reported_avg_px: cur.bool().then(|| cur.price()),
                ts,
            },
            10 => ClientInput::OnReplaced {
                target,
                cl_ord_id: cur.bool().then(|| cur.cl_id()),
                venue_order_id: cur.bool().then(|| cur.ven_id()),
                obs_boundary: cur.ob(),
                req_cl_ord_id: cur.bool().then(|| cur.cl_id()),
                unsolicited: cur.bool(),
                new_venue_order_id: cur.bool().then(|| cur.ven_id()),
                new_qty: cur.nz_qty(),
                new_limit_px: cur.field_update(Cursor::price),
                new_stop_px: cur.field_update(Cursor::price),
                new_expire_at: cur.field_update(|_| Timestamp(ts_val + 1000)),
                new_display_qty: cur.field_update(Cursor::nz_qty),
                new_min_qty: cur.field_update(Cursor::nz_qty),
                new_price_spec: cur.field_update(Cursor::price_spec),
                resets_cum_baseline: cur.bool(),
                ts,
            },
            11 => ClientInput::OnExpired {
                target,
                cl_ord_id: cur.bool().then(|| cur.cl_id()),
                venue_order_id: cur.bool().then(|| cur.ven_id()),
                obs_boundary: cur.ob(),
                reported_cum: cur.bool().then(|| cur.qty()),
                ts,
            },
            12 => ClientInput::OnCancelReject {
                target,
                cl_ord_id: cur.bool().then(|| cur.cl_id()),
                venue_order_id: cur.bool().then(|| cur.ven_id()),
                obs_boundary: cur.ob(),
                req_cl_ord_id: cur.cl_id(),
                response_to: if cur.bool() {
                    CxlRejResponseTo::Cancel
                } else {
                    CxlRejResponseTo::CancelReplace
                },
                reason: CxlRejReason::TooLateToCancel,
                reported_status: cur.bool().then(|| ReportedStatus::new(cur.u8())),
                venue_code: i32::from(cur.u8()),
                ts,
            },
            13 => ClientInput::OnRestated {
                target,
                cl_ord_id: cur.bool().then(|| cur.cl_id()),
                venue_order_id: cur.bool().then(|| cur.ven_id()),
                obs_boundary: cur.ob(),
                restatement_reason: cur.restatement_reason(),
                triggered: cur.bool(),
                new_qty: cur.bool().then(|| cur.nz_qty()),
                new_limit_px: cur.bool().then(|| cur.price()),
                new_stop_px: cur.bool().then(|| cur.price()),
                new_display_qty: cur.field_update(Cursor::nz_qty),
                new_min_qty: cur.field_update(Cursor::nz_qty),
                new_price_spec: cur.field_update(Cursor::price_spec),
                reported_status: cur.bool().then(|| ReportedStatus::new(cur.u8())),
                ts,
            },
            14 => ClientInput::OnTradeCancel {
                target,
                cl_ord_id: cur.bool().then(|| cur.cl_id()),
                venue_order_id: cur.bool().then(|| cur.ven_id()),
                obs_boundary: cur.ob(),
                exec_id: cur.exec_id(),
                exec_ref_id: cur.exec_id(),
                rev_num: cur.bool().then(|| cur.u64()),
                reported_cum: cur.bool().then(|| cur.qty()),
                reported_leaves: cur.bool().then(|| cur.qty()),
                reported_status: cur.bool().then(|| ReportedStatus::new(cur.u8())),
                freshness_proven: cur.bool(),
                predecessor_proven: cur.bool(),
                ts,
            },
            15 => ClientInput::OnTradeCorrect {
                target,
                cl_ord_id: cur.bool().then(|| cur.cl_id()),
                venue_order_id: cur.bool().then(|| cur.ven_id()),
                obs_boundary: cur.ob(),
                exec_id: cur.exec_id(),
                exec_ref_id: cur.exec_id(),
                rev_num: cur.bool().then(|| cur.u64()),
                new_qty: cur.nz_qty(),
                new_px: cur.price(),
                reported_cum: cur.bool().then(|| cur.qty()),
                reported_leaves: cur.bool().then(|| cur.qty()),
                reported_status: cur.bool().then(|| ReportedStatus::new(cur.u8())),
                freshness_proven: cur.bool(),
                predecessor_proven: cur.bool(),
                ts,
            },
            16 => ClientInput::OnOrderSnapshot {
                target,
                cl_ord_id: cur.bool().then(|| cur.cl_id()),
                venue_order_id: cur.bool().then(|| cur.ven_id()),
                snapshot: OrderSnapshot {
                    side: if cur.bool() { Side::Buy } else { Side::Sell },
                    ord_type: cur.ord_type(),
                    tif: cur.tif(),
                    ack: if cur.bool() {
                        AckState::Acknowledged
                    } else {
                        AckState::Unacknowledged
                    },
                    closure: match cur.u8() % 4 {
                        0 => ClosureState::Open,
                        1 => ClosureState::Canceled,
                        2 => ClosureState::Rejected,
                        _ => ClosureState::Expired,
                    },
                    reported_status: cur.bool().then(|| ReportedStatus::new(cur.u8())),
                    order_qty: cur.nz_qty(),
                    limit_px: cur.bool().then(|| cur.price()),
                    stop_px: cur.bool().then(|| cur.price()),
                    expire_at: cur.bool().then(|| Timestamp(ts_val + 500)),
                    is_triggered: cur.bool(),
                    exec_inst: cur.exec_inst(),
                    display_qty: cur.bool().then(|| cur.nz_qty()),
                    min_qty: cur.bool().then(|| cur.nz_qty()),
                    price_spec: cur.price_spec(),
                    cum_qty: cur.qty(),
                    leaves_qty: cur.bool().then(|| cur.qty()),
                    avg_px: cur.bool().then(|| cur.price()),
                    obs_boundary: cur.ob(),
                },
                authoritative: cur.bool(),
                cutover_proven: cur.bool(),
                resolved_cancel_req_id: cur.bool().then(|| cur.cl_id()),
                resolved_replace_req_id: cur.bool().then(|| cur.cl_id()),
                ts,
            },
            17 => ClientInput::AdoptOrder {
                cl_ord_id: Some(cur.cl_id()),
                venue_order_id: cur.bool().then(|| cur.ven_id()),
                instrument_id: cur.inst_id(),
                snapshot: OrderSnapshot {
                    side: if cur.bool() { Side::Buy } else { Side::Sell },
                    ord_type: cur.ord_type(),
                    tif: cur.tif(),
                    ack: AckState::Acknowledged,
                    closure: ClosureState::Open,
                    reported_status: None,
                    order_qty: cur.nz_qty(),
                    limit_px: cur.bool().then(|| cur.price()),
                    stop_px: cur.bool().then(|| cur.price()),
                    expire_at: cur.bool().then(|| Timestamp(ts_val + 500)),
                    is_triggered: cur.bool(),
                    exec_inst: cur.exec_inst(),
                    display_qty: cur.bool().then(|| cur.nz_qty()),
                    min_qty: cur.bool().then(|| cur.nz_qty()),
                    price_spec: cur.price_spec(),
                    cum_qty: Qty::ZERO,
                    leaves_qty: None,
                    avg_px: None,
                    obs_boundary: cur.ob(),
                },
                user_data: UserData(0),
                ts,
            },
            18 => ClientInput::ClientTimer {
                key,
                deadline_rev: DeadlineRev::new(u64::from(cur.u8() % 4)),
                now: Timestamp(ts_val + 1000),
            },
            _ => ClientInput::ClientPurge {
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
                .map(ClientOutput::arena_bytes)
                .sum();
            assert!(arena_total <= MAX_ARENA_BYTES_PER_CALL);
            if let Some(k) = r.key
                && !keys.contains(&k)
            {
                keys.push(k);
            }
        }
        reg.check_invariants().expect("client invariants");
    }
});
