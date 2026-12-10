//! Regression tests for `ordstate-ffi` issues #38 and #40.

use core::mem::size_of;
use ordstate::abi_types::{
    ordstate_bytes_t, ordstate_client_ack_new_t, ordstate_client_send_new_t,
    ordstate_client_send_replace_t, ordstate_config_t, ordstate_field_update_price_t,
    ordstate_opt_price_t, ordstate_order_ref_t, ordstate_outcome_t, ordstate_price_t,
    ordstate_purge_t, ordstate_qty_t, ordstate_venue_accept_new_t, ordstate_venue_client_new_t,
    ordstate_venue_fill_t, ordstate_venue_reject_new_t,
};
use ordstate::client_ffi::{
    ordstate_client_create, ordstate_client_free, ordstate_client_iter_orders,
    ordstate_client_on_ack_new, ordstate_client_send_new, ordstate_client_send_replace,
};
use ordstate::guard::{ordstate_client_t, ordstate_venue_t};
use ordstate::output::ordstate_output_t;
use ordstate::status::ORDSTATE_STATUS_OK;
use ordstate::venue_ffi::{
    ordstate_venue_create, ordstate_venue_free, ordstate_venue_iter_orders,
    ordstate_venue_on_client_new, ordstate_venue_on_engine_accept_new,
    ordstate_venue_on_engine_fill, ordstate_venue_on_engine_reject_new, ordstate_venue_purge,
};

fn read_i64(rec: &ordstate_output_t, off: usize) -> i64 {
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(&rec.payload[off..off + 8]);
    i64::from_le_bytes(bytes)
}

fn default_cfg(max_orders: u32) -> ordstate_config_t {
    ordstate_config_t {
        struct_size: size_of::<ordstate_config_t>() as u32,
        max_orders,
        max_aliases: max_orders * 4,
        max_aliases_per_order: 4,
        max_ledger_entries: max_orders * 4,
        max_execs_per_order: 8,
        max_seen_reports: max_orders * 4,
        allow_venue_ledger_eviction: 0,
        emit_pending_cancel_report: 0,
        _reserved: [0; 6],
        hash_seed: [0x38; 16],
    }
}

#[test]
fn test_issue38_ffi_output_records_rescale_mixed_input_scales() {
    let cfg = default_cfg(8);
    let mut vh: *mut ordstate_venue_t = core::ptr::null_mut();
    let mut ch: *mut ordstate_client_t = core::ptr::null_mut();
    let mut out_buf = [ordstate_output_t::zeroed(); 8];
    let mut arena = [0u8; 1024];
    let mut outcome = ordstate_outcome_t {
        struct_size: size_of::<ordstate_outcome_t>() as u32,
        ..Default::default()
    };

    unsafe {
        assert_eq!(
            ordstate_venue_create(&cfg, &mut vh, core::ptr::null_mut()),
            ORDSTATE_STATUS_OK
        );
        assert_eq!(
            ordstate_client_create(&cfg, &mut ch, core::ptr::null_mut()),
            ORDSTATE_STATUS_OK
        );

        // 1. Venue order of 100.00 (term_qty_scale = 2), fill with last_qty = {40, 0}:
        //    EmitExecReport must rescale last_qty to scale 2 -> mantissa 4000!
        let cl = b"V-SCALE-1";
        let inst = b"AAPL";
        let rej = b"REJ-S1";
        let mut v_new: ordstate_venue_client_new_t = core::mem::zeroed();
        v_new.struct_size = size_of::<ordstate_venue_client_new_t>() as u32;
        v_new.cl_ord_id = ordstate_bytes_t {
            ptr: cl.as_ptr(),
            len: cl.len(),
        };
        v_new.report_exec_id = ordstate_bytes_t {
            ptr: rej.as_ptr(),
            len: rej.len(),
        };
        v_new.instrument_id = ordstate_bytes_t {
            ptr: inst.as_ptr(),
            len: inst.len(),
        };
        v_new.side = 0;
        v_new.ord_type = 1;
        v_new.tif = 1;
        v_new.term_price_scale = 4;
        v_new.term_qty_scale = 2;
        v_new.qty = ordstate_qty_t {
            mantissa: 10000,
            scale: 2,
            _pad: [0; 7],
        };
        v_new.limit_px = ordstate_opt_price_t {
            mantissa: 10125,
            scale: 2,
            is_some: 1,
            _pad: [0; 6],
        };
        v_new.ts = 1;
        assert_eq!(
            ordstate_venue_on_client_new(
                vh,
                &v_new,
                out_buf.as_mut_ptr(),
                out_buf.len(),
                size_of::<ordstate_output_t>(),
                arena.as_mut_ptr(),
                arena.len(),
                &mut outcome,
                core::ptr::null_mut(),
            ),
            ORDSTATE_STATUS_OK
        );
        let key = outcome.order_key;

        let ack_id = b"ACK-S1";
        let vid = b"VID-S1";
        let mut v_ack: ordstate_venue_accept_new_t = core::mem::zeroed();
        v_ack.struct_size = size_of::<ordstate_venue_accept_new_t>() as u32;
        v_ack.key = key;
        v_ack.exec_id = ordstate_bytes_t {
            ptr: ack_id.as_ptr(),
            len: ack_id.len(),
        };
        v_ack.venue_order_id = ordstate_bytes_t {
            ptr: vid.as_ptr(),
            len: vid.len(),
        };
        v_ack.ts = 2;
        assert_eq!(
            ordstate_venue_on_engine_accept_new(
                vh,
                &v_ack,
                out_buf.as_mut_ptr(),
                out_buf.len(),
                size_of::<ordstate_output_t>(),
                arena.as_mut_ptr(),
                arena.len(),
                &mut outcome,
                core::ptr::null_mut(),
            ),
            ORDSTATE_STATUS_OK
        );

        let fill_id = b"FILL-S1";
        let mut v_fill: ordstate_venue_fill_t = core::mem::zeroed();
        v_fill.struct_size = size_of::<ordstate_venue_fill_t>() as u32;
        v_fill.key = key;
        v_fill.last_qty = ordstate_qty_t {
            mantissa: 40,
            scale: 0,
            _pad: [0; 7],
        };
        v_fill.last_px = ordstate_price_t {
            mantissa: 10125,
            scale: 2,
            _pad: [0; 7],
        };
        v_fill.exec_id = ordstate_bytes_t {
            ptr: fill_id.as_ptr(),
            len: fill_id.len(),
        };
        v_fill.ts = 3;
        assert_eq!(
            ordstate_venue_on_engine_fill(
                vh,
                &v_fill,
                out_buf.as_mut_ptr(),
                out_buf.len(),
                size_of::<ordstate_output_t>(),
                arena.as_mut_ptr(),
                arena.len(),
                &mut outcome,
                core::ptr::null_mut(),
            ),
            ORDSTATE_STATUS_OK
        );
        assert_eq!(outcome.outputs_written, 1);
        let rec = &out_buf[0];
        assert_eq!(rec.payload[80], 2, "qty scale byte must be 2");
        assert_eq!(read_i64(rec, 0), 4000, "last_qty must be rescaled to 4000");
        assert_eq!(read_i64(rec, 16), 4000, "cum_qty must be 4000");
        assert_eq!(read_i64(rec, 24), 6000, "leaves_qty must be 6000");

        // 2. Client SendNew with term_qty_scale = 2, term_price_scale = 4,
        //    qty = {100, 0}, limit_px = {10125, 2} -> record must carry 10000 and 1012500.
        let c_cl = b"C-SCALE-1";
        let mut c_new: ordstate_client_send_new_t = core::mem::zeroed();
        c_new.struct_size = size_of::<ordstate_client_send_new_t>() as u32;
        c_new.cl_ord_id = ordstate_bytes_t {
            ptr: c_cl.as_ptr(),
            len: c_cl.len(),
        };
        c_new.instrument_id = ordstate_bytes_t {
            ptr: inst.as_ptr(),
            len: inst.len(),
        };
        c_new.side = 0;
        c_new.ord_type = 1;
        c_new.tif = 1;
        c_new.term_price_scale = 4;
        c_new.term_qty_scale = 2;
        c_new.qty = ordstate_qty_t {
            mantissa: 100,
            scale: 0,
            _pad: [0; 7],
        };
        c_new.limit_px = ordstate_opt_price_t {
            mantissa: 10125,
            scale: 2,
            is_some: 1,
            _pad: [0; 6],
        };
        c_new.ts = 1;
        assert_eq!(
            ordstate_client_send_new(
                ch,
                &c_new,
                out_buf.as_mut_ptr(),
                out_buf.len(),
                size_of::<ordstate_output_t>(),
                arena.as_mut_ptr(),
                arena.len(),
                &mut outcome,
                core::ptr::null_mut(),
            ),
            ORDSTATE_STATUS_OK
        );
        let ckey = outcome.order_key;
        let crec = &out_buf[0];
        assert_eq!(crec.payload[51], 4, "term_price_scale");
        assert_eq!(crec.payload[52], 2, "term_qty_scale");
        assert_eq!(read_i64(crec, 0), 10000, "qty must be rescaled to 10000");
        assert_eq!(
            read_i64(crec, 8),
            1_012_500,
            "limit_px must be rescaled to 1012500"
        );

        // Ack the client order before sending a replace.
        let mut c_ack: ordstate_client_ack_new_t = core::mem::zeroed();
        c_ack.struct_size = size_of::<ordstate_client_ack_new_t>() as u32;
        c_ack.target = ordstate_order_ref_t {
            struct_size: size_of::<ordstate_order_ref_t>() as u32,
            kind: 0,
            _pad: [0; 3],
            order_key: ckey,
            ext_id: ordstate_bytes_t {
                ptr: core::ptr::null(),
                len: 0,
            },
        };
        c_ack.ts = 2;
        assert_eq!(
            ordstate_client_on_ack_new(
                ch,
                &c_ack,
                out_buf.as_mut_ptr(),
                out_buf.len(),
                size_of::<ordstate_output_t>(),
                arena.as_mut_ptr(),
                arena.len(),
                &mut outcome,
                core::ptr::null_mut(),
            ),
            ORDSTATE_STATUS_OK
        );

        // 3. Client SendReplace with new_qty = {200, 0}, new_limit_px = {10250, 2}:
        //    record must carry 20000 and 1025000.
        let r_cl = b"C-RPL-1";
        let mut c_rpl: ordstate_client_send_replace_t = core::mem::zeroed();
        c_rpl.struct_size = size_of::<ordstate_client_send_replace_t>() as u32;
        c_rpl.target = ordstate_order_ref_t {
            struct_size: size_of::<ordstate_order_ref_t>() as u32,
            kind: 0,
            _pad: [0; 3],
            order_key: ckey,
            ext_id: ordstate_bytes_t {
                ptr: core::ptr::null(),
                len: 0,
            },
        };
        c_rpl.req_cl_ord_id = ordstate_bytes_t {
            ptr: r_cl.as_ptr(),
            len: r_cl.len(),
        };
        c_rpl.new_qty = ordstate_qty_t {
            mantissa: 200,
            scale: 0,
            _pad: [0; 7],
        };
        c_rpl.new_limit_px = ordstate_field_update_price_t {
            mode: 1, // Set
            scale: 2,
            _pad: [0; 6],
            mantissa: 10250,
        };
        c_rpl.ts = 2;
        assert_eq!(
            ordstate_client_send_replace(
                ch,
                &c_rpl,
                out_buf.as_mut_ptr(),
                out_buf.len(),
                size_of::<ordstate_output_t>(),
                arena.as_mut_ptr(),
                arena.len(),
                &mut outcome,
                core::ptr::null_mut(),
            ),
            ORDSTATE_STATUS_OK
        );
        let rrec = &out_buf[0];
        assert_eq!(rrec.payload[56], 4, "term_price_scale");
        assert_eq!(rrec.payload[57], 2, "term_qty_scale");
        assert_eq!(read_i64(rrec, 0), 20000, "new_qty rescaled to 20000");
        assert_eq!(
            read_i64(rrec, 8),
            1_025_000,
            "new_limit_px rescaled to 1025000"
        );

        ordstate_venue_free(vh);
        ordstate_client_free(ch);
    }
}

#[test]
fn test_issue40_ffi_iter_orders_paged_cursor() {
    let cfg = default_cfg(32);
    let mut vh: *mut ordstate_venue_t = core::ptr::null_mut();
    let mut ch: *mut ordstate_client_t = core::ptr::null_mut();
    let mut out_buf = [ordstate_output_t::zeroed(); 8];
    let mut arena = [0u8; 1024];
    let mut outcome = ordstate_outcome_t {
        struct_size: size_of::<ordstate_outcome_t>() as u32,
        ..Default::default()
    };

    unsafe {
        assert_eq!(
            ordstate_venue_create(&cfg, &mut vh, core::ptr::null_mut()),
            ORDSTATE_STATUS_OK
        );
        assert_eq!(
            ordstate_client_create(&cfg, &mut ch, core::ptr::null_mut()),
            ORDSTATE_STATUS_OK
        );

        let inst = b"AAPL";
        let mut expected_vkeys = Vec::new();
        let mut expected_ckeys = Vec::new();
        for i in 0..10u32 {
            let cl = format!("O-{i}");
            let rej = format!("R-{i}");
            let mut v_in: ordstate_venue_client_new_t = core::mem::zeroed();
            v_in.struct_size = size_of::<ordstate_venue_client_new_t>() as u32;
            v_in.cl_ord_id = ordstate_bytes_t {
                ptr: cl.as_ptr(),
                len: cl.len(),
            };
            v_in.report_exec_id = ordstate_bytes_t {
                ptr: rej.as_ptr(),
                len: rej.len(),
            };
            v_in.instrument_id = ordstate_bytes_t {
                ptr: inst.as_ptr(),
                len: inst.len(),
            };
            v_in.side = 0;
            v_in.ord_type = 1;
            v_in.tif = 1;
            v_in.term_price_scale = 2;
            v_in.term_qty_scale = 0;
            v_in.qty = ordstate_qty_t {
                mantissa: 10,
                scale: 0,
                _pad: [0; 7],
            };
            v_in.limit_px = ordstate_opt_price_t {
                mantissa: 10000,
                scale: 2,
                is_some: 1,
                _pad: [0; 6],
            };
            v_in.user_data = u64::from(i);
            v_in.ts = u64::from(i) + 1;
            assert_eq!(
                ordstate_venue_on_client_new(
                    vh,
                    &v_in,
                    out_buf.as_mut_ptr(),
                    out_buf.len(),
                    size_of::<ordstate_output_t>(),
                    arena.as_mut_ptr(),
                    arena.len(),
                    &mut outcome,
                    core::ptr::null_mut(),
                ),
                ORDSTATE_STATUS_OK
            );
            expected_vkeys.push(outcome.order_key);

            let mut c_in: ordstate_client_send_new_t = core::mem::zeroed();
            c_in.struct_size = size_of::<ordstate_client_send_new_t>() as u32;
            c_in.cl_ord_id = ordstate_bytes_t {
                ptr: cl.as_ptr(),
                len: cl.len(),
            };
            c_in.instrument_id = ordstate_bytes_t {
                ptr: inst.as_ptr(),
                len: inst.len(),
            };
            c_in.side = 0;
            c_in.ord_type = 1;
            c_in.tif = 1;
            c_in.term_price_scale = 2;
            c_in.term_qty_scale = 0;
            c_in.qty = ordstate_qty_t {
                mantissa: 10,
                scale: 0,
                _pad: [0; 7],
            };
            c_in.limit_px = ordstate_opt_price_t {
                mantissa: 10000,
                scale: 2,
                is_some: 1,
                _pad: [0; 6],
            };
            c_in.user_data = u64::from(i);
            c_in.ts = u64::from(i) + 1;
            assert_eq!(
                ordstate_client_send_new(
                    ch,
                    &c_in,
                    out_buf.as_mut_ptr(),
                    out_buf.len(),
                    size_of::<ordstate_output_t>(),
                    arena.as_mut_ptr(),
                    arena.len(),
                    &mut outcome,
                    core::ptr::null_mut(),
                ),
                ORDSTATE_STATUS_OK
            );
            expected_ckeys.push(outcome.order_key);
        }

        // Purge slots 2 and 5 on venue to create holes in the slab.
        for &slot_idx in &[2usize, 5usize] {
            let k = expected_vkeys[slot_idx];
            let ex = format!("REJ-H-{slot_idx}");
            let mut r_in: ordstate_venue_reject_new_t = core::mem::zeroed();
            r_in.struct_size = size_of::<ordstate_venue_reject_new_t>() as u32;
            r_in.key = k;
            r_in.exec_id = ordstate_bytes_t {
                ptr: ex.as_ptr(),
                len: ex.len(),
            };
            r_in.ts = 100;
            assert_eq!(
                ordstate_venue_on_engine_reject_new(
                    vh,
                    &r_in,
                    out_buf.as_mut_ptr(),
                    out_buf.len(),
                    size_of::<ordstate_output_t>(),
                    arena.as_mut_ptr(),
                    arena.len(),
                    &mut outcome,
                    core::ptr::null_mut(),
                ),
                ORDSTATE_STATUS_OK
            );
            let mut p_in: ordstate_purge_t = core::mem::zeroed();
            p_in.struct_size = size_of::<ordstate_purge_t>() as u32;
            p_in.key = k;
            p_in.confirm_discard_history = 1;
            p_in.ts = 101;
            assert_eq!(
                ordstate_venue_purge(
                    vh,
                    &p_in,
                    out_buf.as_mut_ptr(),
                    out_buf.len(),
                    size_of::<ordstate_output_t>(),
                    arena.as_mut_ptr(),
                    arena.len(),
                    &mut outcome,
                    core::ptr::null_mut(),
                ),
                ORDSTATE_STATUS_OK
            );
        }
        expected_vkeys.remove(5);
        expected_vkeys.remove(2);

        // Page through venue orders with page capacity 3.
        let mut cursor = 0u32;
        let mut got_vkeys = Vec::new();
        loop {
            let mut page = [0u64; 3];
            let mut written = 0usize;
            assert_eq!(
                ordstate_venue_iter_orders(
                    vh,
                    &mut cursor,
                    page.as_mut_ptr(),
                    page.len(),
                    &mut written,
                    core::ptr::null_mut(),
                ),
                ORDSTATE_STATUS_OK
            );
            if written == 0 {
                break;
            }
            got_vkeys.extend_from_slice(&page[..written]);
        }
        assert_eq!(got_vkeys, expected_vkeys);

        // Page through client orders with page capacity 3.
        let mut ccursor = 0u32;
        let mut got_ckeys = Vec::new();
        loop {
            let mut page = [0u64; 3];
            let mut written = 0usize;
            assert_eq!(
                ordstate_client_iter_orders(
                    ch,
                    &mut ccursor,
                    page.as_mut_ptr(),
                    page.len(),
                    &mut written,
                    core::ptr::null_mut(),
                ),
                ORDSTATE_STATUS_OK
            );
            if written == 0 {
                break;
            }
            got_ckeys.extend_from_slice(&page[..written]);
        }
        assert_eq!(got_ckeys, expected_ckeys);

        ordstate_venue_free(vh);
        ordstate_client_free(ch);
    }
}
