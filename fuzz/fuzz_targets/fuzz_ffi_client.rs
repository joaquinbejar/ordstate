#![no_main]

mod common;

use core::mem::{size_of, zeroed};
use core::ptr;

use common::Cursor;
use libfuzzer_sys::fuzz_target;
use ordstate::*;

fn bytes_of(slice: &[u8]) -> ordstate_bytes_t {
    ordstate_bytes_t {
        ptr: if slice.is_empty() {
            ptr::null()
        } else {
            slice.as_ptr()
        },
        len: slice.len(),
    }
}

fuzz_target!(|data: &[u8]| {
    let mut cur = Cursor::new(data);
    let _ = ordstate_abi_version_major();
    let _ = ordstate_abi_version_minor();
    let _ = ordstate_abi_capabilities();

    // SAFETY: all `ordstate_*_t` C ABI structs are POD types valid when zeroed.
    unsafe {
        let mut cfg: ordstate_config_t = zeroed();
        cfg.struct_size = size_of::<ordstate_config_t>() as u32;
        cfg.max_orders = 8;
        cfg.max_aliases = 32;
        cfg.max_aliases_per_order = 4;
        cfg.max_ledger_entries = 32;
        cfg.max_execs_per_order = 8;
        cfg.max_seen_reports = 32;
        cfg.hash_seed = [0x62; 16];

        let mut diag: ordstate_diag_t = zeroed();
        diag.struct_size = size_of::<ordstate_diag_t>() as u32;
        let mut handle: *mut ordstate_client_t = ptr::null_mut();
        if ordstate_client_create(&cfg, &mut handle, &mut diag) != ORDSTATE_STATUS_OK
            || handle.is_null()
        {
            return;
        }

        let mut digest = [0u8; 32];
        let _ = ordstate_client_config_digest(handle, &mut digest, &mut diag);

        let mut out_buf = [ordstate_output_t::zeroed(); 8];
        let mut arena = [0u8; 1024];
        let mut outcome: ordstate_outcome_t = zeroed();
        outcome.struct_size = size_of::<ordstate_outcome_t>() as u32;
        let mut keys: Vec<u64> = Vec::new();
        let mut ts = 100u64;

        for _ in 0..48 {
            if cur.is_empty() {
                break;
            }
            ts = ts.saturating_add(10);
            let key = if keys.is_empty() {
                0x0001_0000_0000_0000
            } else {
                keys[usize::from(cur.u8()) % keys.len()]
            };
            let bad_sz = cur.u8() == 0;
            let out_cap = usize::from(cur.u8() % 9);
            let arena_cap = usize::from(cur.u8()) * 4;
            let cl_raw = cur.ascii_id(b'C');
            let vid_raw = cur.ascii_id(b'V');
            let eid_raw = cur.ascii_id(b'E');
            let eid2_raw = cur.ascii_id(b'E');

            let mut target: ordstate_order_ref_t = zeroed();
            target.struct_size = size_of::<ordstate_order_ref_t>() as u32;
            target.kind = cur.u8() % 3;
            target.order_key = key;
            target.ext_id = bytes_of(&cl_raw[..4]);

            let mut ob: ordstate_obs_boundary_t = zeroed();
            ob.is_some = cur.u8() & 1;
            ob.epoch = u64::from(cur.u8() % 3);
            ob.seq = u64::from((cur.u8() % 32) + 1);

            match cur.u8() % 30 {
                0 => {
                    let mut inp: ordstate_client_send_new_t = zeroed();
                    inp.struct_size = if bad_sz {
                        0
                    } else {
                        size_of::<ordstate_client_send_new_t>() as u32
                    };
                    inp.side = cur.u8() % 2;
                    inp.ord_type = cur.u8() % 8;
                    inp.tif = cur.u8() % 8;
                    inp.exec_inst = match cur.u8() % 5 {
                        0 => 0,
                        1 => 1,
                        2 => 2,
                        3 => 3,
                        _ => 1 << 20,
                    };
                    inp.price_spec.kind = cur.u8() % 3;
                    inp.price_spec.trail_offset_kind = cur.u8() & 1;
                    inp.price_spec.trail_bps = u32::from(cur.u8()) * 40;
                    inp.price_spec.peg_ref_price = cur.u8() % 4;
                    inp.term_price_scale = 2;
                    inp.has_expire_at = cur.u8() & 1;
                    inp.cl_ord_id = bytes_of(&cl_raw[..4]);
                    inp.instrument_id = bytes_of(b"AAPL");
                    inp.qty.mantissa = i64::from((cur.u8() % 20) + 1);
                    inp.limit_px.mantissa = 10000;
                    inp.limit_px.scale = 2;
                    inp.limit_px.is_some = cur.u8() & 1;
                    inp.stop_px.mantissa = 9900;
                    inp.stop_px.scale = 2;
                    inp.stop_px.is_some = cur.u8() & 1;
                    inp.display_qty.mantissa = i64::from((cur.u8() % 10) + 1);
                    inp.display_qty.is_some = cur.u8() & 1;
                    inp.min_qty.mantissa = i64::from((cur.u8() % 10) + 1);
                    inp.min_qty.is_some = cur.u8() & 1;
                    inp.expire_at = ts + 500;
                    inp.ts = ts;
                    if ordstate_client_send_new(
                        handle,
                        &inp,
                        out_buf.as_mut_ptr(),
                        out_cap,
                        size_of::<ordstate_output_t>(),
                        arena.as_mut_ptr(),
                        arena_cap,
                        &mut outcome,
                        &mut diag,
                    ) == ORDSTATE_STATUS_OK
                        && outcome.order_key != 0
                        && !keys.contains(&outcome.order_key)
                    {
                        keys.push(outcome.order_key);
                    }
                }
                1 => {
                    let mut inp: ordstate_client_send_cancel_t = zeroed();
                    inp.struct_size = size_of::<ordstate_client_send_cancel_t>() as u32;
                    inp.req_cl_ord_id = bytes_of(&cl_raw[..4]);
                    inp.target = target;
                    inp.ts = ts;
                    let _ = ordstate_client_send_cancel(
                        handle,
                        &inp,
                        out_buf.as_mut_ptr(),
                        out_cap,
                        size_of::<ordstate_output_t>(),
                        arena.as_mut_ptr(),
                        arena_cap,
                        &mut outcome,
                        &mut diag,
                    );
                }
                2 => {
                    let mut inp: ordstate_client_send_replace_t = zeroed();
                    inp.struct_size = size_of::<ordstate_client_send_replace_t>() as u32;
                    inp.req_cl_ord_id = bytes_of(&cl_raw[..4]);
                    inp.target = target;
                    inp.new_qty.mantissa = i64::from((cur.u8() % 20) + 1);
                    inp.new_limit_px.mantissa = 10100;
                    inp.new_limit_px.scale = 2;
                    inp.new_limit_px.mode = cur.u8() % 3;
                    inp.new_stop_px.mantissa = 9950;
                    inp.new_stop_px.scale = 2;
                    inp.new_stop_px.mode = cur.u8() % 3;
                    inp.new_expire_at.value = ts + 1000;
                    inp.new_expire_at.mode = cur.u8() % 3;
                    inp.new_display_qty.mantissa = i64::from((cur.u8() % 10) + 1);
                    inp.new_display_qty.mode = cur.u8() % 3;
                    inp.new_min_qty.mantissa = i64::from((cur.u8() % 10) + 1);
                    inp.new_min_qty.mode = cur.u8() % 3;
                    inp.new_price_spec.mode = cur.u8() % 3;
                    inp.new_price_spec.value.kind = cur.u8() % 3;
                    inp.new_price_spec.value.trail_offset_kind = cur.u8() & 1;
                    inp.new_price_spec.value.trail_bps = u32::from(cur.u8()) * 40;
                    inp.new_price_spec.value.peg_ref_price = cur.u8() % 4;
                    inp.ts = ts;
                    let _ = ordstate_client_send_replace(
                        handle,
                        &inp,
                        out_buf.as_mut_ptr(),
                        out_cap,
                        size_of::<ordstate_output_t>(),
                        arena.as_mut_ptr(),
                        arena_cap,
                        &mut outcome,
                        &mut diag,
                    );
                }
                3 => {
                    let mut inp: ordstate_client_send_failed_t = zeroed();
                    inp.struct_size = size_of::<ordstate_client_send_failed_t>() as u32;
                    inp.reason = cur.u8() % 4;
                    inp.req_cl_ord_id = bytes_of(&cl_raw[..4]);
                    inp.ts = ts;
                    let _ = ordstate_client_on_send_failed(
                        handle,
                        &inp,
                        out_buf.as_mut_ptr(),
                        out_cap,
                        size_of::<ordstate_output_t>(),
                        arena.as_mut_ptr(),
                        arena_cap,
                        &mut outcome,
                        &mut diag,
                    );
                }
                4 => {
                    let mut inp: ordstate_client_send_ambiguous_t = zeroed();
                    inp.struct_size = size_of::<ordstate_client_send_ambiguous_t>() as u32;
                    inp.req_cl_ord_id = bytes_of(&cl_raw[..4]);
                    inp.ts = ts;
                    let _ = ordstate_client_on_send_ambiguous(
                        handle,
                        &inp,
                        out_buf.as_mut_ptr(),
                        out_cap,
                        size_of::<ordstate_output_t>(),
                        arena.as_mut_ptr(),
                        arena_cap,
                        &mut outcome,
                        &mut diag,
                    );
                }
                5 => {
                    let mut inp: ordstate_client_not_found_t = zeroed();
                    inp.struct_size = size_of::<ordstate_client_not_found_t>() as u32;
                    inp.after_completed_send = cur.u8() & 1;
                    inp.target = target;
                    inp.req_cl_ord_id = bytes_of(&cl_raw[..4]);
                    inp.obs_boundary = ob;
                    inp.ts = ts;
                    let _ = ordstate_client_on_order_not_found(
                        handle,
                        &inp,
                        out_buf.as_mut_ptr(),
                        out_cap,
                        size_of::<ordstate_output_t>(),
                        arena.as_mut_ptr(),
                        arena_cap,
                        &mut outcome,
                        &mut diag,
                    );
                }
                6 => {
                    let mut inp: ordstate_client_ack_new_t = zeroed();
                    inp.struct_size = size_of::<ordstate_client_ack_new_t>() as u32;
                    inp.target = target;
                    inp.cl_ord_id = bytes_of(&cl_raw[..4]);
                    inp.venue_order_id = bytes_of(&vid_raw[..4]);
                    inp.obs_boundary = ob;
                    inp.ts = ts;
                    let _ = ordstate_client_on_ack_new(
                        handle,
                        &inp,
                        out_buf.as_mut_ptr(),
                        out_cap,
                        size_of::<ordstate_output_t>(),
                        arena.as_mut_ptr(),
                        arena_cap,
                        &mut outcome,
                        &mut diag,
                    );
                }
                7 => {
                    let mut inp: ordstate_client_reject_new_t = zeroed();
                    inp.struct_size = size_of::<ordstate_client_reject_new_t>() as u32;
                    inp.reason = cur.u8();
                    inp.target = target;
                    inp.cl_ord_id = bytes_of(&cl_raw[..4]);
                    inp.obs_boundary = ob;
                    inp.ts = ts;
                    let _ = ordstate_client_on_reject_new(
                        handle,
                        &inp,
                        out_buf.as_mut_ptr(),
                        out_cap,
                        size_of::<ordstate_output_t>(),
                        arena.as_mut_ptr(),
                        arena_cap,
                        &mut outcome,
                        &mut diag,
                    );
                }
                8 => {
                    let mut inp: ordstate_client_exec_t = zeroed();
                    inp.struct_size = size_of::<ordstate_client_exec_t>() as u32;
                    inp.freshness_proven = cur.u8() & 1;
                    inp.target = target;
                    inp.cl_ord_id = bytes_of(&cl_raw[..4]);
                    inp.venue_order_id = bytes_of(&vid_raw[..4]);
                    inp.obs_boundary = ob;
                    inp.exec_id = bytes_of(&eid_raw[..4]);
                    inp.last_qty.mantissa = i64::from((cur.u8() % 10) + 1);
                    inp.last_px.mantissa = 10000;
                    inp.last_px.scale = 2;
                    inp.ts = ts;
                    let _ = ordstate_client_on_execution(
                        handle,
                        &inp,
                        out_buf.as_mut_ptr(),
                        out_cap,
                        size_of::<ordstate_output_t>(),
                        arena.as_mut_ptr(),
                        arena_cap,
                        &mut outcome,
                        &mut diag,
                    );
                }
                9 => {
                    let mut inp: ordstate_client_canceled_t = zeroed();
                    inp.struct_size = size_of::<ordstate_client_canceled_t>() as u32;
                    inp.target = target;
                    inp.cl_ord_id = bytes_of(&cl_raw[..4]);
                    inp.venue_order_id = bytes_of(&vid_raw[..4]);
                    inp.obs_boundary = ob;
                    inp.ts = ts;
                    let _ = ordstate_client_on_canceled(
                        handle,
                        &inp,
                        out_buf.as_mut_ptr(),
                        out_cap,
                        size_of::<ordstate_output_t>(),
                        arena.as_mut_ptr(),
                        arena_cap,
                        &mut outcome,
                        &mut diag,
                    );
                }
                10 => {
                    let mut inp: ordstate_client_replaced_t = zeroed();
                    inp.struct_size = size_of::<ordstate_client_replaced_t>() as u32;
                    inp.unsolicited = cur.u8() & 1;
                    inp.resets_cum_baseline = cur.u8() & 1;
                    inp.target = target;
                    inp.cl_ord_id = bytes_of(&cl_raw[..4]);
                    inp.venue_order_id = bytes_of(&vid_raw[..4]);
                    inp.obs_boundary = ob;
                    inp.req_cl_ord_id = bytes_of(&cl_raw[..4]);
                    inp.new_venue_order_id = bytes_of(&vid_raw[..4]);
                    inp.new_qty.mantissa = i64::from((cur.u8() % 20) + 1);
                    inp.new_limit_px.mantissa = 10100;
                    inp.new_limit_px.scale = 2;
                    inp.new_limit_px.mode = cur.u8() % 3;
                    inp.new_stop_px.mantissa = 9950;
                    inp.new_stop_px.scale = 2;
                    inp.new_stop_px.mode = cur.u8() % 3;
                    inp.new_expire_at.value = ts + 1000;
                    inp.new_expire_at.mode = cur.u8() % 3;
                    inp.new_display_qty.mantissa = i64::from((cur.u8() % 10) + 1);
                    inp.new_display_qty.mode = cur.u8() % 3;
                    inp.new_min_qty.mantissa = i64::from((cur.u8() % 10) + 1);
                    inp.new_min_qty.mode = cur.u8() % 3;
                    inp.new_price_spec.mode = cur.u8() % 3;
                    inp.new_price_spec.value.kind = cur.u8() % 3;
                    inp.new_price_spec.value.trail_offset_kind = cur.u8() & 1;
                    inp.new_price_spec.value.trail_bps = u32::from(cur.u8()) * 40;
                    inp.new_price_spec.value.peg_ref_price = cur.u8() % 4;
                    inp.ts = ts;
                    let _ = ordstate_client_on_replaced(
                        handle,
                        &inp,
                        out_buf.as_mut_ptr(),
                        out_cap,
                        size_of::<ordstate_output_t>(),
                        arena.as_mut_ptr(),
                        arena_cap,
                        &mut outcome,
                        &mut diag,
                    );
                }
                11 => {
                    let mut inp: ordstate_client_expired_t = zeroed();
                    inp.struct_size = size_of::<ordstate_client_expired_t>() as u32;
                    inp.target = target;
                    inp.cl_ord_id = bytes_of(&cl_raw[..4]);
                    inp.venue_order_id = bytes_of(&vid_raw[..4]);
                    inp.obs_boundary = ob;
                    inp.ts = ts;
                    let _ = ordstate_client_on_expired(
                        handle,
                        &inp,
                        out_buf.as_mut_ptr(),
                        out_cap,
                        size_of::<ordstate_output_t>(),
                        arena.as_mut_ptr(),
                        arena_cap,
                        &mut outcome,
                        &mut diag,
                    );
                }
                12 => {
                    let mut inp: ordstate_client_cancel_reject_t = zeroed();
                    inp.struct_size = size_of::<ordstate_client_cancel_reject_t>() as u32;
                    inp.response_to = cur.u8() & 1;
                    inp.reason = cur.u8();
                    inp.target = target;
                    inp.cl_ord_id = bytes_of(&cl_raw[..4]);
                    inp.venue_order_id = bytes_of(&vid_raw[..4]);
                    inp.obs_boundary = ob;
                    inp.req_cl_ord_id = bytes_of(&cl_raw[..4]);
                    inp.ts = ts;
                    let _ = ordstate_client_on_cancel_reject(
                        handle,
                        &inp,
                        out_buf.as_mut_ptr(),
                        out_cap,
                        size_of::<ordstate_output_t>(),
                        arena.as_mut_ptr(),
                        arena_cap,
                        &mut outcome,
                        &mut diag,
                    );
                }
                13 => {
                    let mut inp: ordstate_client_restated_t = zeroed();
                    inp.struct_size = size_of::<ordstate_client_restated_t>() as u32;
                    inp.restatement_reason = cur.u8() % 8;
                    inp.triggered = cur.u8() & 1;
                    inp.target = target;
                    inp.cl_ord_id = bytes_of(&cl_raw[..4]);
                    inp.venue_order_id = bytes_of(&vid_raw[..4]);
                    inp.obs_boundary = ob;
                    inp.new_qty.mantissa = 10;
                    inp.new_qty.is_some = cur.u8() & 1;
                    inp.new_limit_px.mantissa = 10050;
                    inp.new_limit_px.scale = 2;
                    inp.new_limit_px.is_some = cur.u8() & 1;
                    inp.new_stop_px.mantissa = 9950;
                    inp.new_stop_px.scale = 2;
                    inp.new_stop_px.is_some = cur.u8() & 1;
                    inp.new_display_qty.mantissa = i64::from((cur.u8() % 10) + 1);
                    inp.new_display_qty.mode = cur.u8() % 3;
                    inp.new_min_qty.mantissa = i64::from((cur.u8() % 10) + 1);
                    inp.new_min_qty.mode = cur.u8() % 3;
                    inp.new_price_spec.mode = cur.u8() % 3;
                    inp.new_price_spec.value.kind = cur.u8() % 3;
                    inp.new_price_spec.value.trail_offset_kind = cur.u8() & 1;
                    inp.new_price_spec.value.trail_bps = u32::from(cur.u8()) * 40;
                    inp.new_price_spec.value.peg_ref_price = cur.u8() % 4;
                    inp.ts = ts;
                    let _ = ordstate_client_on_restated(
                        handle,
                        &inp,
                        out_buf.as_mut_ptr(),
                        out_cap,
                        size_of::<ordstate_output_t>(),
                        arena.as_mut_ptr(),
                        arena_cap,
                        &mut outcome,
                        &mut diag,
                    );
                }
                14 => {
                    let mut inp: ordstate_client_trade_cancel_t = zeroed();
                    inp.struct_size = size_of::<ordstate_client_trade_cancel_t>() as u32;
                    inp.freshness_proven = cur.u8() & 1;
                    inp.predecessor_proven = cur.u8() & 1;
                    inp.target = target;
                    inp.cl_ord_id = bytes_of(&cl_raw[..4]);
                    inp.venue_order_id = bytes_of(&vid_raw[..4]);
                    inp.obs_boundary = ob;
                    inp.exec_id = bytes_of(&eid_raw[..4]);
                    inp.exec_ref_id = bytes_of(&eid2_raw[..4]);
                    inp.ts = ts;
                    let _ = ordstate_client_on_trade_cancel(
                        handle,
                        &inp,
                        out_buf.as_mut_ptr(),
                        out_cap,
                        size_of::<ordstate_output_t>(),
                        arena.as_mut_ptr(),
                        arena_cap,
                        &mut outcome,
                        &mut diag,
                    );
                }
                15 => {
                    let mut inp: ordstate_client_trade_correct_t = zeroed();
                    inp.struct_size = size_of::<ordstate_client_trade_correct_t>() as u32;
                    inp.freshness_proven = cur.u8() & 1;
                    inp.predecessor_proven = cur.u8() & 1;
                    inp.target = target;
                    inp.cl_ord_id = bytes_of(&cl_raw[..4]);
                    inp.venue_order_id = bytes_of(&vid_raw[..4]);
                    inp.obs_boundary = ob;
                    inp.exec_id = bytes_of(&eid_raw[..4]);
                    inp.exec_ref_id = bytes_of(&eid2_raw[..4]);
                    inp.new_qty.mantissa = i64::from((cur.u8() % 10) + 1);
                    inp.new_px.mantissa = 10050;
                    inp.new_px.scale = 2;
                    inp.ts = ts;
                    let _ = ordstate_client_on_trade_correct(
                        handle,
                        &inp,
                        out_buf.as_mut_ptr(),
                        out_cap,
                        size_of::<ordstate_output_t>(),
                        arena.as_mut_ptr(),
                        arena_cap,
                        &mut outcome,
                        &mut diag,
                    );
                }
                16 => {
                    let mut inp: ordstate_client_snapshot_t = zeroed();
                    inp.struct_size = size_of::<ordstate_client_snapshot_t>() as u32;
                    inp.authoritative = cur.u8() & 1;
                    inp.cutover_proven = cur.u8() & 1;
                    inp.target = target;
                    inp.cl_ord_id = bytes_of(&cl_raw[..4]);
                    inp.venue_order_id = bytes_of(&vid_raw[..4]);
                    inp.snapshot.struct_size = size_of::<ordstate_order_snapshot_t>() as u32;
                    inp.snapshot.side = cur.u8() % 2;
                    inp.snapshot.ord_type = cur.u8() % 8;
                    inp.snapshot.tif = cur.u8() % 8;
                    inp.snapshot.ack = cur.u8() & 1;
                    inp.snapshot.closure = cur.u8() % 4;
                    inp.snapshot.is_triggered = cur.u8() & 1;
                    inp.snapshot.exec_inst = match cur.u8() % 5 {
                        0 => 0,
                        1 => 1,
                        2 => 2,
                        3 => 3,
                        _ => 1 << 20,
                    };
                    inp.snapshot.price_spec.kind = cur.u8() % 3;
                    inp.snapshot.price_spec.trail_offset_kind = cur.u8() & 1;
                    inp.snapshot.price_spec.trail_bps = u32::from(cur.u8()) * 40;
                    inp.snapshot.price_spec.peg_ref_price = cur.u8() % 4;
                    inp.snapshot.has_expire_at = cur.u8() & 1;
                    inp.snapshot.order_qty.mantissa = 10;
                    inp.snapshot.limit_px.mantissa = 10000;
                    inp.snapshot.limit_px.scale = 2;
                    inp.snapshot.limit_px.is_some = cur.u8() & 1;
                    inp.snapshot.stop_px.mantissa = 9900;
                    inp.snapshot.stop_px.scale = 2;
                    inp.snapshot.stop_px.is_some = cur.u8() & 1;
                    inp.snapshot.display_qty.mantissa = i64::from((cur.u8() % 10) + 1);
                    inp.snapshot.display_qty.is_some = cur.u8() & 1;
                    inp.snapshot.min_qty.mantissa = i64::from((cur.u8() % 10) + 1);
                    inp.snapshot.min_qty.is_some = cur.u8() & 1;
                    inp.snapshot.expire_at = ts + 500;
                    inp.snapshot.cum_qty.mantissa = i64::from(cur.u8() % 11);
                    inp.snapshot.obs_boundary = ob;
                    inp.ts = ts;
                    let _ = ordstate_client_on_order_snapshot(
                        handle,
                        &inp,
                        out_buf.as_mut_ptr(),
                        out_cap,
                        size_of::<ordstate_output_t>(),
                        arena.as_mut_ptr(),
                        arena_cap,
                        &mut outcome,
                        &mut diag,
                    );
                }
                17 => {
                    let mut inp: ordstate_client_adopt_t = zeroed();
                    inp.struct_size = size_of::<ordstate_client_adopt_t>() as u32;
                    inp.cl_ord_id = bytes_of(&cl_raw[..4]);
                    inp.venue_order_id = bytes_of(&vid_raw[..4]);
                    inp.instrument_id = bytes_of(b"MSFT");
                    inp.snapshot.struct_size = size_of::<ordstate_order_snapshot_t>() as u32;
                    inp.snapshot.side = cur.u8() % 2;
                    inp.snapshot.ord_type = cur.u8() % 8;
                    inp.snapshot.tif = cur.u8() % 8;
                    inp.snapshot.ack = 1;
                    inp.snapshot.is_triggered = cur.u8() & 1;
                    inp.snapshot.exec_inst = match cur.u8() % 5 {
                        0 => 0,
                        1 => 1,
                        2 => 2,
                        3 => 3,
                        _ => 1 << 20,
                    };
                    inp.snapshot.price_spec.kind = cur.u8() % 3;
                    inp.snapshot.price_spec.trail_offset_kind = cur.u8() & 1;
                    inp.snapshot.price_spec.trail_bps = u32::from(cur.u8()) * 40;
                    inp.snapshot.price_spec.peg_ref_price = cur.u8() % 4;
                    inp.snapshot.has_expire_at = cur.u8() & 1;
                    inp.snapshot.expire_at = ts + 500;
                    inp.snapshot.order_qty.mantissa = 10;
                    inp.snapshot.limit_px.mantissa = 10000;
                    inp.snapshot.limit_px.scale = 2;
                    inp.snapshot.limit_px.is_some = cur.u8() & 1;
                    inp.snapshot.stop_px.mantissa = 9900;
                    inp.snapshot.stop_px.scale = 2;
                    inp.snapshot.stop_px.is_some = cur.u8() & 1;
                    inp.snapshot.display_qty.mantissa = i64::from((cur.u8() % 10) + 1);
                    inp.snapshot.display_qty.is_some = cur.u8() & 1;
                    inp.snapshot.min_qty.mantissa = i64::from((cur.u8() % 10) + 1);
                    inp.snapshot.min_qty.is_some = cur.u8() & 1;
                    inp.snapshot.obs_boundary = ob;
                    inp.ts = ts;
                    if ordstate_client_adopt_order(
                        handle,
                        &inp,
                        out_buf.as_mut_ptr(),
                        out_cap,
                        size_of::<ordstate_output_t>(),
                        arena.as_mut_ptr(),
                        arena_cap,
                        &mut outcome,
                        &mut diag,
                    ) == ORDSTATE_STATUS_OK
                        && outcome.order_key != 0
                        && !keys.contains(&outcome.order_key)
                    {
                        keys.push(outcome.order_key);
                    }
                }
                18 => {
                    let mut inp: ordstate_client_timer_t = zeroed();
                    inp.struct_size = size_of::<ordstate_client_timer_t>() as u32;
                    inp.key = key;
                    inp.deadline_rev = u64::from(cur.u8() % 4);
                    inp.now = ts + 1000;
                    let _ = ordstate_client_on_timer(
                        handle,
                        &inp,
                        out_buf.as_mut_ptr(),
                        out_cap,
                        size_of::<ordstate_output_t>(),
                        arena.as_mut_ptr(),
                        arena_cap,
                        &mut outcome,
                        &mut diag,
                    );
                }
                19 => {
                    let mut inp: ordstate_purge_t = zeroed();
                    inp.struct_size = size_of::<ordstate_purge_t>() as u32;
                    inp.key = key;
                    inp.confirm_discard_history = cur.u8() & 1;
                    inp.ts = ts;
                    let _ = ordstate_client_purge(
                        handle,
                        &inp,
                        out_buf.as_mut_ptr(),
                        out_cap,
                        size_of::<ordstate_output_t>(),
                        arena.as_mut_ptr(),
                        arena_cap,
                        &mut outcome,
                        &mut diag,
                    );
                }
                20 => {
                    let mut view: ordstate_order_view_t = zeroed();
                    view.struct_size = size_of::<ordstate_order_view_t>() as u32;
                    let _ = ordstate_client_get_order(handle, key, &mut view, &mut diag);
                }
                21 => {
                    let mut id_buf = [0u8; 64];
                    let mut id_len = 0usize;
                    let _ = ordstate_client_get_cl_ord_id(
                        handle,
                        key,
                        id_buf.as_mut_ptr(),
                        id_buf.len(),
                        &mut id_len,
                        &mut diag,
                    );
                }
                22 => {
                    let mut id_buf = [0u8; 64];
                    let mut id_len = 0usize;
                    let _ = ordstate_client_get_venue_order_id(
                        handle,
                        key,
                        id_buf.as_mut_ptr(),
                        id_buf.len(),
                        &mut id_len,
                        &mut diag,
                    );
                }
                23 => {
                    let mut id_buf = [0u8; 64];
                    let mut id_len = 0usize;
                    let _ = ordstate_client_get_instrument_id(
                        handle,
                        key,
                        id_buf.as_mut_ptr(),
                        id_buf.len(),
                        &mut id_len,
                        &mut diag,
                    );
                }
                24 => {
                    let mut id_buf = [0u8; 64];
                    let mut id_len = 0usize;
                    let _ = ordstate_client_get_pending_cancel_id(
                        handle,
                        key,
                        id_buf.as_mut_ptr(),
                        id_buf.len(),
                        &mut id_len,
                        &mut diag,
                    );
                }
                25 => {
                    let mut id_buf = [0u8; 64];
                    let mut id_len = 0usize;
                    let _ = ordstate_client_get_pending_replace_id(
                        handle,
                        key,
                        id_buf.as_mut_ptr(),
                        id_buf.len(),
                        &mut id_len,
                        &mut diag,
                    );
                }
                26 => {
                    let mut snap_out: ordstate_order_snapshot_t = zeroed();
                    snap_out.struct_size = size_of::<ordstate_order_snapshot_t>() as u32;
                    let _ = ordstate_client_export_order(handle, key, &mut snap_out, &mut diag);
                }
                27 => {
                    let mut cursor = 0u32;
                    let mut out_keys = [0u64; 8];
                    let mut written = 0usize;
                    let _ = ordstate_client_iter_orders(
                        handle,
                        &mut cursor,
                        out_keys.as_mut_ptr(),
                        out_keys.len(),
                        &mut written,
                        &mut diag,
                    );
                }
                28 => {
                    let mut rec = [0u8; 1024];
                    let mut rec_len = 0usize;
                    let _ = ordstate_client_last_record(
                        handle,
                        rec.as_mut_ptr(),
                        rec.len(),
                        &mut rec_len,
                        &mut diag,
                    );
                }
                _ => {
                    let raw = cur.bytes(128);
                    let _ = ordstate_client_replay_record(
                        handle,
                        raw.as_ptr(),
                        raw.len(),
                        out_buf.as_mut_ptr(),
                        out_cap,
                        size_of::<ordstate_output_t>(),
                        arena.as_mut_ptr(),
                        arena_cap,
                        &mut outcome,
                        &mut diag,
                    );
                }
            }
        }

        ordstate_client_free(handle);
    }
});
