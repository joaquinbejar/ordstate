//! Criterion benchmarks for C ABI hot-path calls, including the 144-byte
//! `ordstate_event_terms_t` arena write on every `EmitExecReport`.

use core::mem::{size_of, zeroed};
use core::ptr;

use criterion::{Criterion, black_box, criterion_group, criterion_main};
use ordstate::*;

fn bytes_of(slice: &[u8]) -> ordstate_bytes_t {
    ordstate_bytes_t {
        ptr: slice.as_ptr(),
        len: slice.len(),
    }
}

fn bench_ffi_venue_fill_event_terms(c: &mut Criterion) {
    // SAFETY: all C ABI structs are POD types valid when zeroed; handle is valid for the benchmark lifetime.
    unsafe {
        let mut cfg: ordstate_config_t = zeroed();
        cfg.struct_size = size_of::<ordstate_config_t>() as u32;
        cfg.max_orders = 64;
        cfg.max_aliases = 256;
        cfg.max_aliases_per_order = 8;
        cfg.max_ledger_entries = 256;
        cfg.max_execs_per_order = 64;
        cfg.max_seen_reports = 256;
        cfg.hash_seed = [0x21; 16];

        let mut diag: ordstate_diag_t = zeroed();
        diag.struct_size = size_of::<ordstate_diag_t>() as u32;
        let mut handle: *mut ordstate_venue_t = ptr::null_mut();
        assert_eq!(
            ordstate_venue_create(&cfg, &mut handle, &mut diag),
            ORDSTATE_STATUS_OK
        );

        let mut out_buf = [ordstate_output_t::zeroed(); 8];
        let mut arena = [0u8; 1024];
        let mut outcome: ordstate_outcome_t = zeroed();
        outcome.struct_size = size_of::<ordstate_outcome_t>() as u32;
        let mut seq = 0u64;

        c.bench_function("ffi_venue_new_ack_fill_144b_terms_purge", |b| {
            b.iter(|| {
                seq += 1;
                let id = seq.to_le_bytes();

                let mut new_inp: ordstate_venue_client_new_t = zeroed();
                new_inp.struct_size = size_of::<ordstate_venue_client_new_t>() as u32;
                new_inp.side = 0; // Buy
                new_inp.ord_type = 1; // Limit
                new_inp.tif = 1; // Gtc
                new_inp.term_price_scale = 2;
                new_inp.cl_ord_id = bytes_of(&id);
                new_inp.report_exec_id = bytes_of(&id);
                new_inp.instrument_id = bytes_of(b"AAPL");
                new_inp.qty.mantissa = 100;
                new_inp.limit_px.mantissa = 15000;
                new_inp.limit_px.scale = 2;
                new_inp.limit_px.is_some = 1;
                new_inp.ts = seq;
                assert_eq!(
                    ordstate_venue_on_client_new(
                        handle,
                        &new_inp,
                        out_buf.as_mut_ptr(),
                        out_buf.len(),
                        size_of::<ordstate_output_t>(),
                        arena.as_mut_ptr(),
                        arena.len(),
                        &mut outcome,
                        &mut diag,
                    ),
                    ORDSTATE_STATUS_OK
                );
                let key = outcome.order_key;

                let mut ack_inp: ordstate_venue_accept_new_t = zeroed();
                ack_inp.struct_size = size_of::<ordstate_venue_accept_new_t>() as u32;
                ack_inp.key = key;
                ack_inp.exec_id = bytes_of(&id);
                ack_inp.venue_order_id = bytes_of(&id);
                ack_inp.ts = seq;
                assert_eq!(
                    ordstate_venue_on_engine_accept_new(
                        handle,
                        &ack_inp,
                        out_buf.as_mut_ptr(),
                        out_buf.len(),
                        size_of::<ordstate_output_t>(),
                        arena.as_mut_ptr(),
                        arena.len(),
                        &mut outcome,
                        &mut diag,
                    ),
                    ORDSTATE_STATUS_OK
                );

                let fill_eid = (seq | (1u64 << 63)).to_le_bytes();
                let mut fill_inp: ordstate_venue_fill_t = zeroed();
                fill_inp.struct_size = size_of::<ordstate_venue_fill_t>() as u32;
                fill_inp.key = key;
                fill_inp.exec_id = bytes_of(&fill_eid);
                fill_inp.last_qty.mantissa = 100;
                fill_inp.last_px.mantissa = 15000;
                fill_inp.last_px.scale = 2;
                fill_inp.ts = seq;
                assert_eq!(
                    ordstate_venue_on_engine_fill(
                        handle,
                        &fill_inp,
                        out_buf.as_mut_ptr(),
                        out_buf.len(),
                        size_of::<ordstate_output_t>(),
                        arena.as_mut_ptr(),
                        arena.len(),
                        &mut outcome,
                        &mut diag,
                    ),
                    ORDSTATE_STATUS_OK
                );
                // Decode EmitExecReport terms_span (payload offset 88) and 144-byte ordstate_event_terms_t via memcpy.
                let mut span: ordstate_span_t = zeroed();
                ptr::copy_nonoverlapping(
                    out_buf[0].payload.as_ptr().add(88),
                    (&mut span as *mut ordstate_span_t).cast::<u8>(),
                    size_of::<ordstate_span_t>(),
                );
                let mut terms: ordstate_event_terms_t = zeroed();
                assert_eq!(span.len as usize, size_of::<ordstate_event_terms_t>());
                ptr::copy_nonoverlapping(
                    arena.as_ptr().add(span.offset as usize),
                    (&mut terms as *mut ordstate_event_terms_t).cast::<u8>(),
                    size_of::<ordstate_event_terms_t>(),
                );
                black_box(&terms);

                let mut purge_inp: ordstate_purge_t = zeroed();
                purge_inp.struct_size = size_of::<ordstate_purge_t>() as u32;
                purge_inp.key = key;
                purge_inp.confirm_discard_history = 1;
                purge_inp.ts = seq;
                assert_eq!(
                    ordstate_venue_purge(
                        handle,
                        &purge_inp,
                        out_buf.as_mut_ptr(),
                        out_buf.len(),
                        size_of::<ordstate_output_t>(),
                        arena.as_mut_ptr(),
                        arena.len(),
                        &mut outcome,
                        &mut diag,
                    ),
                    ORDSTATE_STATUS_OK
                );
            });
        });

        ordstate_venue_free(handle);
    }
}

criterion_group!(benches, bench_ffi_venue_fill_event_terms);
criterion_main!(benches);
