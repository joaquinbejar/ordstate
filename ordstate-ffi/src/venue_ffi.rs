//! C ABI entry points for `VenueRegistry` (11 lifecycle/view/export/replay + 18 inputs = 29 symbols).

#![allow(non_camel_case_types)]

use ordstate_core::prelude::*;
use ordstate_core::state::order::{PendingCancel, PendingReplace};
use ordstate_core::types::fixed::{RawNotional, RawPrice, RawQty};

use crate::abi_types::{
    ordstate_config_t, ordstate_diag_t, ordstate_order_view_t, ordstate_outcome_t,
    ordstate_purge_t, ordstate_venue_accept_cancel_t, ordstate_venue_accept_new_t,
    ordstate_venue_accept_replace_t, ordstate_venue_bust_t, ordstate_venue_client_cancel_t,
    ordstate_venue_client_new_t, ordstate_venue_client_replace_t, ordstate_venue_correct_t,
    ordstate_venue_expire_t, ordstate_venue_fill_t, ordstate_venue_import_t,
    ordstate_venue_reject_cancel_t, ordstate_venue_reject_new_t, ordstate_venue_reject_replace_t,
    ordstate_venue_restate_t, ordstate_venue_snapshot_out_t, ordstate_venue_snapshot_t,
    ordstate_venue_timer_t, ordstate_venue_trigger_stop_t,
};
use crate::guard::{
    check_struct_size, copy_bytes_out, decode_bool, decode_config, decode_fu_price,
    decode_fu_price_spec, decode_fu_qty, decode_fu_ts, decode_nz_qty, decode_opt_ext_id,
    decode_opt_nz_qty, decode_opt_price, decode_opt_qty, decode_price, decode_price_spec,
    decode_qty, decode_req_ext_id, encode_fu_price_spec, encode_fu_raw_price, encode_fu_raw_qty,
    encode_fu_ts, encode_opt_price, encode_opt_qty, encode_order_view, encode_qty, guard_mut,
    ordstate_venue_t, validate_apply_outputs, write_ffi_outputs,
};
use crate::output::{ArenaWriter, encode_venue_output, ordstate_output_t, price_spec_to_c};
use crate::status::{
    ORDSTATE_STATUS_BUFFER_TOO_SMALL, ORDSTATE_STATUS_INVALID_ENUM, ORDSTATE_STATUS_NULL_POINTER,
    ORDSTATE_STATUS_OK, ORDSTATE_STATUS_POISONED, map_error, ordstate_status_t, write_diag,
};

/// Creates a new `ordstate_venue_t` handle.
///
/// # Ownership & Nullability
/// Writes an owned heap pointer into `*out_handle` on `ORDSTATE_STATUS_OK`; caller must
/// eventually free it with `ordstate_venue_free`. `config` and `out_handle` must be non-null;
/// `out_diag_opt` may be `NULL`.
///
/// # Thread Safety
/// Handles are not thread-safe (synchronize externally) and have no OS thread affinity.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_venue_create(
    config: *const ordstate_config_t,
    out_handle: *mut *mut ordstate_venue_t,
    out_diag_opt: *mut ordstate_diag_t,
) -> ordstate_status_t {
    if config.is_null() || out_handle.is_null() {
        unsafe { write_diag(out_diag_opt, ORDSTATE_STATUS_NULL_POINTER, "null pointer") };
        return ORDSTATE_STATUS_NULL_POINTER;
    }
    let cfg = match decode_config(unsafe { &*config }) {
        Ok(c) => c,
        Err(code) => {
            unsafe { write_diag(out_diag_opt, code, "invalid config") };
            return code;
        }
    };
    match VenueRegistry::try_new(cfg) {
        Ok(reg) => {
            let boxed = Box::new(ordstate_venue_t {
                inner: reg,
                poisoned: false,
            });
            unsafe { *out_handle = Box::into_raw(boxed) };
            ORDSTATE_STATUS_OK
        }
        Err(e) => {
            let code = map_error(&e);
            let msg = match &e {
                OrdstateError::Validation(
                    ordstate_core::error::ValidationError::ValidationFailed { reason },
                ) => reason,
                _ => "venue creation failed",
            };
            unsafe { write_diag(out_diag_opt, code, msg) };
            code
        }
    }
}

/// Frees an `ordstate_venue_t` handle (`NULL` is a no-op).
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_venue_free(handle: *mut ordstate_venue_t) {
    if !handle.is_null() {
        // SAFETY: Pointer was created by `ordstate_venue_create` via `Box::into_raw`.
        drop(unsafe { Box::from_raw(handle) });
    }
}

/// Writes the canonical 32-byte SHA-256 `config_digest` of a venue handle into `out_digest`.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_venue_config_digest(
    handle: *const ordstate_venue_t,
    out_digest: *mut [u8; 32],
    out_diag_opt: *mut ordstate_diag_t,
) -> ordstate_status_t {
    if handle.is_null() || out_digest.is_null() {
        unsafe { write_diag(out_diag_opt, ORDSTATE_STATUS_NULL_POINTER, "null pointer") };
        return ORDSTATE_STATUS_NULL_POINTER;
    }
    let h = unsafe { &*handle };
    if h.poisoned {
        unsafe { write_diag(out_diag_opt, ORDSTATE_STATUS_POISONED, "handle is poisoned") };
        return ORDSTATE_STATUS_POISONED;
    }
    unsafe { *out_digest = h.inner.config_digest() };
    ORDSTATE_STATUS_OK
}

/// Reads a snapshot view of the order identified by `order_key`.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_venue_get_order(
    handle: *const ordstate_venue_t,
    order_key: u64,
    out_view: *mut ordstate_order_view_t,
    out_diag_opt: *mut ordstate_diag_t,
) -> ordstate_status_t {
    if handle.is_null() || out_view.is_null() {
        unsafe { write_diag(out_diag_opt, ORDSTATE_STATUS_NULL_POINTER, "null pointer") };
        return ORDSTATE_STATUS_NULL_POINTER;
    }
    let h = unsafe { &*handle };
    if h.poisoned {
        unsafe { write_diag(out_diag_opt, ORDSTATE_STATUS_POISONED, "handle is poisoned") };
        return ORDSTATE_STATUS_POISONED;
    }
    let view_ref = unsafe { &mut *out_view };
    if let Err(code) = check_struct_size::<ordstate_order_view_t>(view_ref.struct_size) {
        unsafe { write_diag(out_diag_opt, code, "invalid struct_size") };
        return code;
    }
    let key = match OrderKey::from_raw(order_key) {
        Ok(k) => k,
        Err(e) => {
            let code = map_error(&e);
            unsafe { write_diag(out_diag_opt, code, "invalid order_key") };
            return code;
        }
    };
    match h.inner.get_order(key) {
        Ok(v) => {
            *view_ref = encode_order_view(&v);
            ORDSTATE_STATUS_OK
        }
        Err(e) => {
            let code = map_error(&e);
            unsafe { write_diag(out_diag_opt, code, "order lookup failed") };
            code
        }
    }
}

/// Copies the active `ClOrdId` bytes for `order_key` into `out_buf`.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_venue_get_cl_ord_id(
    handle: *const ordstate_venue_t,
    order_key: u64,
    out_buf: *mut u8,
    cap: usize,
    out_len: *mut usize,
    out_diag_opt: *mut ordstate_diag_t,
) -> ordstate_status_t {
    if handle.is_null() {
        unsafe { write_diag(out_diag_opt, ORDSTATE_STATUS_NULL_POINTER, "null handle") };
        return ORDSTATE_STATUS_NULL_POINTER;
    }
    let h = unsafe { &*handle };
    if h.poisoned {
        return ORDSTATE_STATUS_POISONED;
    }
    let key = match OrderKey::from_raw(order_key) {
        Ok(k) => k,
        Err(e) => return map_error(&e),
    };
    match h.inner.get_cl_ord_id(key) {
        Ok(id) => match unsafe { copy_bytes_out(id.as_bytes(), out_buf, cap, out_len) } {
            Ok(()) => ORDSTATE_STATUS_OK,
            Err(code) => code,
        },
        Err(e) => map_error(&e),
    }
}

/// Copies the active `VenueOrderId` bytes for `order_key` into `out_buf` (`*out_len = 0` if none).
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_venue_get_venue_order_id(
    handle: *const ordstate_venue_t,
    order_key: u64,
    out_buf: *mut u8,
    cap: usize,
    out_len: *mut usize,
    out_diag_opt: *mut ordstate_diag_t,
) -> ordstate_status_t {
    if handle.is_null() {
        unsafe { write_diag(out_diag_opt, ORDSTATE_STATUS_NULL_POINTER, "null handle") };
        return ORDSTATE_STATUS_NULL_POINTER;
    }
    let h = unsafe { &*handle };
    if h.poisoned {
        return ORDSTATE_STATUS_POISONED;
    }
    let key = match OrderKey::from_raw(order_key) {
        Ok(k) => k,
        Err(e) => return map_error(&e),
    };
    match h.inner.get_venue_order_id(key) {
        Ok(opt_id) => {
            let bytes = opt_id.as_ref().map_or(&[][..], VenueOrderId::as_bytes);
            match unsafe { copy_bytes_out(bytes, out_buf, cap, out_len) } {
                Ok(()) => ORDSTATE_STATUS_OK,
                Err(code) => code,
            }
        }
        Err(e) => map_error(&e),
    }
}

/// Copies the `InstrumentId` bytes for `order_key` into `out_buf`.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_venue_get_instrument_id(
    handle: *const ordstate_venue_t,
    order_key: u64,
    out_buf: *mut u8,
    cap: usize,
    out_len: *mut usize,
    out_diag_opt: *mut ordstate_diag_t,
) -> ordstate_status_t {
    if handle.is_null() {
        unsafe { write_diag(out_diag_opt, ORDSTATE_STATUS_NULL_POINTER, "null handle") };
        return ORDSTATE_STATUS_NULL_POINTER;
    }
    let h = unsafe { &*handle };
    if h.poisoned {
        return ORDSTATE_STATUS_POISONED;
    }
    let key = match OrderKey::from_raw(order_key) {
        Ok(k) => k,
        Err(e) => return map_error(&e),
    };
    match h.inner.get_instrument_id(key) {
        Ok(id) => match unsafe { copy_bytes_out(id.as_bytes(), out_buf, cap, out_len) } {
            Ok(()) => ORDSTATE_STATUS_OK,
            Err(code) => code,
        },
        Err(e) => map_error(&e),
    }
}

/// Exports a venue order snapshot into `out_snapshot` with all IDs written into caller-owned `out_arena`.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_venue_export_order(
    handle: *const ordstate_venue_t,
    order_key: u64,
    out_snapshot: *mut ordstate_venue_snapshot_out_t,
    out_arena: *mut u8,
    out_arena_cap: usize,
    io_arena_len: *mut usize,
    out_diag_opt: *mut ordstate_diag_t,
) -> ordstate_status_t {
    if handle.is_null() || out_snapshot.is_null() || io_arena_len.is_null() {
        unsafe { write_diag(out_diag_opt, ORDSTATE_STATUS_NULL_POINTER, "null pointer") };
        return ORDSTATE_STATUS_NULL_POINTER;
    }
    if out_arena_cap > 0 && out_arena.is_null() {
        unsafe { write_diag(out_diag_opt, ORDSTATE_STATUS_NULL_POINTER, "null arena") };
        return ORDSTATE_STATUS_NULL_POINTER;
    }
    let h = unsafe { &*handle };
    if h.poisoned {
        return ORDSTATE_STATUS_POISONED;
    }
    let out_ref = unsafe { &mut *out_snapshot };
    if let Err(code) = check_struct_size::<ordstate_venue_snapshot_out_t>(out_ref.struct_size) {
        return code;
    }
    let key = match OrderKey::from_raw(order_key) {
        Ok(k) => k,
        Err(e) => return map_error(&e),
    };
    let snap = match h.inner.export_order(key) {
        Ok(s) => s,
        Err(e) => return map_error(&e),
    };

    let needed = snap.active_cl_ord_id.len()
        + snap.active_venue_order_id.map_or(0, |v| v.len())
        + snap.instrument_id.len()
        + snap.pending_cancel.map_or(0, |p| p.req_cl_ord_id.len())
        + snap.pending_replace.map_or(0, |p| p.req_cl_ord_id.len());
    unsafe { *io_arena_len = needed };
    if out_arena_cap < needed {
        return ORDSTATE_STATUS_BUFFER_TOO_SMALL;
    }

    let arena_slice = if out_arena_cap == 0 {
        &mut []
    } else {
        unsafe { core::slice::from_raw_parts_mut(out_arena, out_arena_cap) }
    };
    let mut arena = ArenaWriter::new(arena_slice);
    let Some(s_cl) = arena.push_ext_id(snap.active_cl_ord_id.as_ext_id()) else {
        return ORDSTATE_STATUS_BUFFER_TOO_SMALL;
    };
    let Some(s_ven) =
        arena.push_opt_ext_id(snap.active_venue_order_id.as_ref().map(|x| x.as_ext_id()))
    else {
        return ORDSTATE_STATUS_BUFFER_TOO_SMALL;
    };
    let Some(s_inst) = arena.push_ext_id(snap.instrument_id.as_ext_id()) else {
        return ORDSTATE_STATUS_BUFFER_TOO_SMALL;
    };
    let Some(s_pc) = arena.push_opt_ext_id(
        snap.pending_cancel
            .as_ref()
            .map(|p| p.req_cl_ord_id.as_ext_id()),
    ) else {
        return ORDSTATE_STATUS_BUFFER_TOO_SMALL;
    };
    let Some(s_pr) = arena.push_opt_ext_id(
        snap.pending_replace
            .as_ref()
            .map(|p| p.req_cl_ord_id.as_ext_id()),
    ) else {
        return ORDSTATE_STATUS_BUFFER_TOO_SMALL;
    };

    let (lo, hi) = snap.notional.to_lo_hi();
    #[allow(clippy::cast_possible_truncation)]
    let sz = core::mem::size_of::<ordstate_venue_snapshot_out_t>() as u32;
    *out_ref = ordstate_venue_snapshot_out_t {
        struct_size: sz,
        _pad0: 0,
        cl_ord_id: s_cl,
        venue_order_id: s_ven,
        instrument_id: s_inst,
        ack: snap.ack as u8,
        closure: snap.closure as u8,
        side: snap.side as u8,
        ord_type: snap.ord_type as u8,
        tif: snap.tif as u8,
        is_triggered: u8::from(snap.is_triggered),
        term_price_scale: snap.term_price_scale,
        term_qty_scale: snap.term_qty_scale,
        order_qty: encode_qty(snap.order_qty.as_qty()),
        limit_px: encode_opt_price(snap.limit_px),
        stop_px: encode_opt_price(snap.stop_px),
        cum_executed: encode_qty(snap.cum_executed),
        notional_lo: lo,
        notional_hi: hi,
        expire_at: snap.expire_at.map_or(0, Timestamp::as_nanos),
        has_expire_at: u8::from(snap.expire_at.is_some()),
        has_pending_replace_expire_at: u8::from(
            snap.pending_replace
                .is_some_and(|p| matches!(p.new_expire_at, FieldUpdate::Set(_))),
        ),
        _pad1: [0; 6],
        deadline_rev: snap.deadline_rev.get(),
        user_data: snap.user_data.get(),
        pending_cancel_id: s_pc,
        pending_replace_id: s_pr,
        pending_replace_qty: encode_opt_qty(
            snap.pending_replace
                .and_then(|p| Qty::try_new(p.new_qty.get(), snap.term_qty_scale).ok()),
        ),
        pending_replace_limit_px: encode_fu_raw_price(
            snap.pending_replace
                .map_or(FieldUpdate::Keep, |p| p.new_limit_px),
            snap.term_price_scale,
        ),
        pending_replace_stop_px: encode_fu_raw_price(
            snap.pending_replace
                .map_or(FieldUpdate::Keep, |p| p.new_stop_px),
            snap.term_price_scale,
        ),
        pending_replace_expire_at: encode_fu_ts(
            snap.pending_replace
                .map_or(FieldUpdate::Keep, |p| p.new_expire_at),
        ),
        pending_replace_display_qty: encode_fu_raw_qty(
            snap.pending_replace
                .map_or(FieldUpdate::Keep, |p| p.new_display_qty),
            snap.term_qty_scale,
        ),
        pending_replace_min_qty: encode_fu_raw_qty(
            snap.pending_replace
                .map_or(FieldUpdate::Keep, |p| p.new_min_qty),
            snap.term_qty_scale,
        ),
        pending_replace_price_spec: encode_fu_price_spec(
            snap.pending_replace
                .map_or(FieldUpdate::Keep, |p| p.new_price_spec),
        ),
        exec_inst: snap.exec_inst.bits(),
        _pad2: 0,
        display_qty: encode_opt_qty(snap.display_qty.map(NonZeroQty::as_qty)),
        min_qty: encode_opt_qty(snap.min_qty.map(NonZeroQty::as_qty)),
        price_spec: price_spec_to_c(snap.price_spec),
        last_restate_rev: snap.last_restate_rev,
    };
    ORDSTATE_STATUS_OK
}

/// Iterates live order keys in ascending `slot_index` order starting from `*io_cursor`.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_venue_iter_orders(
    handle: *const ordstate_venue_t,
    io_cursor: *mut u32,
    out_keys: *mut u64,
    cap: usize,
    out_written: *mut usize,
    out_diag_opt: *mut ordstate_diag_t,
) -> ordstate_status_t {
    if handle.is_null() || io_cursor.is_null() || out_written.is_null() {
        unsafe { write_diag(out_diag_opt, ORDSTATE_STATUS_NULL_POINTER, "null pointer") };
        return ORDSTATE_STATUS_NULL_POINTER;
    }
    if cap > 0 && out_keys.is_null() {
        return ORDSTATE_STATUS_NULL_POINTER;
    }
    let h = unsafe { &*handle };
    if h.poisoned {
        return ORDSTATE_STATUS_POISONED;
    }
    let start = unsafe { *io_cursor };
    let mut written = 0usize;
    let mut next_cursor = start;
    let dst = if cap == 0 {
        &mut []
    } else {
        unsafe { core::slice::from_raw_parts_mut(out_keys, cap) }
    };
    for key in h.inner.iter_orders_from(start) {
        if written >= cap {
            break;
        }
        dst[written] = key.to_raw();
        written += 1;
        next_cursor = key.slot_index().saturating_add(1);
    }
    unsafe {
        *io_cursor = next_cursor;
        *out_written = written;
    }
    ORDSTATE_STATUS_OK
}

/// Copies the canonical binary replay record cached by the most recent non-error venue `apply`.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_venue_last_record(
    handle: *const ordstate_venue_t,
    out_buf: *mut u8,
    cap: usize,
    out_len: *mut usize,
    out_diag_opt: *mut ordstate_diag_t,
) -> ordstate_status_t {
    if handle.is_null() {
        unsafe { write_diag(out_diag_opt, ORDSTATE_STATUS_NULL_POINTER, "null handle") };
        return ORDSTATE_STATUS_NULL_POINTER;
    }
    let h = unsafe { &*handle };
    if h.poisoned {
        return ORDSTATE_STATUS_POISONED;
    }
    match unsafe { copy_bytes_out(h.inner.last_record(), out_buf, cap, out_len) } {
        Ok(()) => ORDSTATE_STATUS_OK,
        Err(code) => code,
    }
}

/// Replays a canonical binary venue input record while suppressing all side-effect outputs.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_venue_replay_record(
    handle: *mut ordstate_venue_t,
    record: *const u8,
    record_len: usize,
    out_buf: *mut ordstate_output_t,
    out_buf_cap: usize,
    out_elem_size: usize,
    out_arena: *mut u8,
    out_arena_cap: usize,
    out_outcome: *mut ordstate_outcome_t,
    out_diag_opt: *mut ordstate_diag_t,
) -> ordstate_status_t {
    if handle.is_null() || (record_len > 0 && record.is_null()) {
        unsafe { write_diag(out_diag_opt, ORDSTATE_STATUS_NULL_POINTER, "null pointer") };
        return ORDSTATE_STATUS_NULL_POINTER;
    }
    let h = unsafe { &mut *handle };
    unsafe {
        guard_mut(&mut h.poisoned, out_diag_opt, || {
            let (buf_slice, arena_slice, outcome_ref) = validate_apply_outputs(
                out_buf,
                out_buf_cap,
                out_elem_size,
                out_arena,
                out_arena_cap,
                out_outcome,
                out_diag_opt,
            )
            .map_err(|c| (c, "invalid output arguments"))?;
            let rec_bytes = if record_len == 0 {
                &[]
            } else {
                core::slice::from_raw_parts(record, record_len)
            };
            let mut staged = [None; MAX_OUTPUTS_PER_CALL];
            let cap_len = buf_slice.len().min(MAX_OUTPUTS_PER_CALL);
            let res = match h.inner.replay_record_with_arena_cap(
                rec_bytes,
                &mut staged[..cap_len],
                arena_slice.len(),
            ) {
                Ok(r) => r,
                Err(OrdstateError::Storage(StorageError::BufferTooSmall {
                    outputs_required,
                    arena_required,
                })) => {
                    #[allow(clippy::cast_possible_truncation)]
                    {
                        outcome_ref.outputs_required = outputs_required as u32;
                        outcome_ref.arena_required = arena_required as u32;
                    }
                    return Err((ORDSTATE_STATUS_BUFFER_TOO_SMALL, "output buffer too small"));
                }
                Err(e) => return Err((map_error(&e), "venue replay failed")),
            };
            write_ffi_outputs(
                res,
                &staged,
                VenueOutput::arena_bytes,
                encode_venue_output,
                buf_slice,
                arena_slice,
                outcome_ref,
            )
            .map_err(|c| (c, "output buffer too small"))?;
            Ok(())
        })
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn apply_venue_ffi<T, F>(
    handle: *mut ordstate_venue_t,
    input_ptr: *const T,
    out_buf: *mut ordstate_output_t,
    out_buf_cap: usize,
    out_elem_size: usize,
    out_arena: *mut u8,
    out_arena_cap: usize,
    out_outcome: *mut ordstate_outcome_t,
    out_diag_opt: *mut ordstate_diag_t,
    decode_fn: F,
) -> ordstate_status_t
where
    F: FnOnce(&T) -> Result<VenueInput, ordstate_status_t>,
{
    if handle.is_null() || input_ptr.is_null() {
        unsafe { write_diag(out_diag_opt, ORDSTATE_STATUS_NULL_POINTER, "null pointer") };
        return ORDSTATE_STATUS_NULL_POINTER;
    }
    let h = unsafe { &mut *handle };
    unsafe {
        guard_mut(&mut h.poisoned, out_diag_opt, || {
            let (buf_slice, arena_slice, outcome_ref) = validate_apply_outputs(
                out_buf,
                out_buf_cap,
                out_elem_size,
                out_arena,
                out_arena_cap,
                out_outcome,
                out_diag_opt,
            )
            .map_err(|c| (c, "invalid output arguments"))?;
            let input = decode_fn(&*input_ptr).map_err(|c| (c, "invalid input struct"))?;
            let mut staged = [None; MAX_OUTPUTS_PER_CALL];
            let cap_len = buf_slice.len().min(MAX_OUTPUTS_PER_CALL);
            let res = match h.inner.apply_ref_with_arena_cap(
                &input,
                &mut staged[..cap_len],
                arena_slice.len(),
            ) {
                Ok(r) => r,
                Err(OrdstateError::Storage(StorageError::BufferTooSmall {
                    outputs_required,
                    arena_required,
                })) => {
                    #[allow(clippy::cast_possible_truncation)]
                    {
                        outcome_ref.outputs_required = outputs_required as u32;
                        outcome_ref.arena_required = arena_required as u32;
                    }
                    return Err((ORDSTATE_STATUS_BUFFER_TOO_SMALL, "output buffer too small"));
                }
                Err(e) => return Err((map_error(&e), "venue apply failed")),
            };
            write_ffi_outputs(
                res,
                &staged,
                VenueOutput::arena_bytes,
                encode_venue_output,
                buf_slice,
                arena_slice,
                outcome_ref,
            )
            .map_err(|c| (c, "output buffer too small"))?;
            Ok(())
        })
    }
}

/// Applies `VenueInput::ClientNewOrder`.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_venue_on_client_new(
    handle: *mut ordstate_venue_t,
    input: *const ordstate_venue_client_new_t,
    out_buf: *mut ordstate_output_t,
    out_buf_cap: usize,
    out_elem_size: usize,
    out_arena: *mut u8,
    out_arena_cap: usize,
    out_outcome: *mut ordstate_outcome_t,
    out_diag_opt: *mut ordstate_diag_t,
) -> ordstate_status_t {
    unsafe {
        apply_venue_ffi(
            handle,
            input,
            out_buf,
            out_buf_cap,
            out_elem_size,
            out_arena,
            out_arena_cap,
            out_outcome,
            out_diag_opt,
            |i| {
                check_struct_size::<ordstate_venue_client_new_t>(i.struct_size)?;
                Ok(VenueInput::ClientNewOrder {
                    cl_ord_id: ClOrdId::from_ext_id(decode_req_ext_id(i.cl_ord_id)?),
                    report_exec_id: ExecId::from_ext_id(decode_req_ext_id(i.report_exec_id)?),
                    instrument_id: InstrumentId::from_ext_id(decode_req_ext_id(i.instrument_id)?),
                    side: Side::from_u8(i.side).ok_or(ORDSTATE_STATUS_INVALID_ENUM)?,
                    ord_type: OrdType::from_u8(i.ord_type).ok_or(ORDSTATE_STATUS_INVALID_ENUM)?,
                    tif: TimeInForce::from_u8(i.tif).ok_or(ORDSTATE_STATUS_INVALID_ENUM)?,
                    term_price_scale: i.term_price_scale,
                    term_qty_scale: i.term_qty_scale,
                    qty: decode_qty(i.qty)?,
                    limit_px: decode_opt_price(i.limit_px)?,
                    stop_px: decode_opt_price(i.stop_px)?,
                    expire_at: if decode_bool(i.has_expire_at)? {
                        Some(Timestamp(i.expire_at))
                    } else {
                        None
                    },
                    exec_inst: ExecInstFlags::from_bits(i.exec_inst),
                    display_qty: decode_opt_qty(i.display_qty)?,
                    min_qty: decode_opt_qty(i.min_qty)?,
                    price_spec: decode_price_spec(i.price_spec)?,
                    user_data: UserData(i.user_data),
                    ts: Timestamp(i.ts),
                })
            },
        )
    }
}

/// Applies `VenueInput::ClientCancelRequest`.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_venue_on_client_cancel(
    handle: *mut ordstate_venue_t,
    input: *const ordstate_venue_client_cancel_t,
    out_buf: *mut ordstate_output_t,
    out_buf_cap: usize,
    out_elem_size: usize,
    out_arena: *mut u8,
    out_arena_cap: usize,
    out_outcome: *mut ordstate_outcome_t,
    out_diag_opt: *mut ordstate_diag_t,
) -> ordstate_status_t {
    unsafe {
        apply_venue_ffi(
            handle,
            input,
            out_buf,
            out_buf_cap,
            out_elem_size,
            out_arena,
            out_arena_cap,
            out_outcome,
            out_diag_opt,
            |i| {
                check_struct_size::<ordstate_venue_client_cancel_t>(i.struct_size)?;
                Ok(VenueInput::ClientCancelRequest {
                    cl_ord_id: ClOrdId::from_ext_id(decode_req_ext_id(i.cl_ord_id)?),
                    orig_cl_ord_id: ClOrdId::from_ext_id(decode_req_ext_id(i.orig_cl_ord_id)?),
                    report_exec_id: ExecId::from_ext_id(decode_req_ext_id(i.report_exec_id)?),
                    ts: Timestamp(i.ts),
                })
            },
        )
    }
}

/// Applies `VenueInput::ClientReplaceRequest`.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_venue_on_client_replace(
    handle: *mut ordstate_venue_t,
    input: *const ordstate_venue_client_replace_t,
    out_buf: *mut ordstate_output_t,
    out_buf_cap: usize,
    out_elem_size: usize,
    out_arena: *mut u8,
    out_arena_cap: usize,
    out_outcome: *mut ordstate_outcome_t,
    out_diag_opt: *mut ordstate_diag_t,
) -> ordstate_status_t {
    unsafe {
        apply_venue_ffi(
            handle,
            input,
            out_buf,
            out_buf_cap,
            out_elem_size,
            out_arena,
            out_arena_cap,
            out_outcome,
            out_diag_opt,
            |i| {
                check_struct_size::<ordstate_venue_client_replace_t>(i.struct_size)?;
                Ok(VenueInput::ClientReplaceRequest {
                    cl_ord_id: ClOrdId::from_ext_id(decode_req_ext_id(i.cl_ord_id)?),
                    orig_cl_ord_id: ClOrdId::from_ext_id(decode_req_ext_id(i.orig_cl_ord_id)?),
                    report_exec_id: ExecId::from_ext_id(decode_req_ext_id(i.report_exec_id)?),
                    new_qty: decode_qty(i.new_qty)?,
                    new_limit_px: decode_fu_price(i.new_limit_px)?,
                    new_stop_px: decode_fu_price(i.new_stop_px)?,
                    new_expire_at: decode_fu_ts(i.new_expire_at)?,
                    new_display_qty: decode_fu_qty(i.new_display_qty)?,
                    new_min_qty: decode_fu_qty(i.new_min_qty)?,
                    new_price_spec: decode_fu_price_spec(i.new_price_spec)?,
                    ts: Timestamp(i.ts),
                })
            },
        )
    }
}

/// Applies `VenueInput::EngineAcceptNew`.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_venue_on_engine_accept_new(
    handle: *mut ordstate_venue_t,
    input: *const ordstate_venue_accept_new_t,
    out_buf: *mut ordstate_output_t,
    out_buf_cap: usize,
    out_elem_size: usize,
    out_arena: *mut u8,
    out_arena_cap: usize,
    out_outcome: *mut ordstate_outcome_t,
    out_diag_opt: *mut ordstate_diag_t,
) -> ordstate_status_t {
    unsafe {
        apply_venue_ffi(
            handle,
            input,
            out_buf,
            out_buf_cap,
            out_elem_size,
            out_arena,
            out_arena_cap,
            out_outcome,
            out_diag_opt,
            |i| {
                check_struct_size::<ordstate_venue_accept_new_t>(i.struct_size)?;
                Ok(VenueInput::EngineAcceptNew {
                    key: OrderKey::from_raw(i.key).map_err(|e| map_error(&e))?,
                    exec_id: ExecId::from_ext_id(decode_req_ext_id(i.exec_id)?),
                    venue_order_id: VenueOrderId::from_ext_id(decode_req_ext_id(i.venue_order_id)?),
                    ts: Timestamp(i.ts),
                })
            },
        )
    }
}

/// Applies `VenueInput::EngineRejectNew`.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_venue_on_engine_reject_new(
    handle: *mut ordstate_venue_t,
    input: *const ordstate_venue_reject_new_t,
    out_buf: *mut ordstate_output_t,
    out_buf_cap: usize,
    out_elem_size: usize,
    out_arena: *mut u8,
    out_arena_cap: usize,
    out_outcome: *mut ordstate_outcome_t,
    out_diag_opt: *mut ordstate_diag_t,
) -> ordstate_status_t {
    unsafe {
        apply_venue_ffi(
            handle,
            input,
            out_buf,
            out_buf_cap,
            out_elem_size,
            out_arena,
            out_arena_cap,
            out_outcome,
            out_diag_opt,
            |i| {
                check_struct_size::<ordstate_venue_reject_new_t>(i.struct_size)?;
                Ok(VenueInput::EngineRejectNew {
                    key: OrderKey::from_raw(i.key).map_err(|e| map_error(&e))?,
                    exec_id: ExecId::from_ext_id(decode_req_ext_id(i.exec_id)?),
                    reason: OrdRejReason::from_u8(i.reason).ok_or(ORDSTATE_STATUS_INVALID_ENUM)?,
                    venue_code: i.venue_code,
                    ts: Timestamp(i.ts),
                })
            },
        )
    }
}

/// Applies `VenueInput::EngineAcceptCancel`.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_venue_on_engine_accept_cancel(
    handle: *mut ordstate_venue_t,
    input: *const ordstate_venue_accept_cancel_t,
    out_buf: *mut ordstate_output_t,
    out_buf_cap: usize,
    out_elem_size: usize,
    out_arena: *mut u8,
    out_arena_cap: usize,
    out_outcome: *mut ordstate_outcome_t,
    out_diag_opt: *mut ordstate_diag_t,
) -> ordstate_status_t {
    unsafe {
        apply_venue_ffi(
            handle,
            input,
            out_buf,
            out_buf_cap,
            out_elem_size,
            out_arena,
            out_arena_cap,
            out_outcome,
            out_diag_opt,
            |i| {
                check_struct_size::<ordstate_venue_accept_cancel_t>(i.struct_size)?;
                Ok(VenueInput::EngineAcceptCancel {
                    key: OrderKey::from_raw(i.key).map_err(|e| map_error(&e))?,
                    exec_id: ExecId::from_ext_id(decode_req_ext_id(i.exec_id)?),
                    req_cl_ord_id: decode_opt_ext_id(i.req_cl_ord_id)?.map(ClOrdId::from_ext_id),
                    ts: Timestamp(i.ts),
                })
            },
        )
    }
}

/// Applies `VenueInput::EngineRejectCancel`.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_venue_on_engine_reject_cancel(
    handle: *mut ordstate_venue_t,
    input: *const ordstate_venue_reject_cancel_t,
    out_buf: *mut ordstate_output_t,
    out_buf_cap: usize,
    out_elem_size: usize,
    out_arena: *mut u8,
    out_arena_cap: usize,
    out_outcome: *mut ordstate_outcome_t,
    out_diag_opt: *mut ordstate_diag_t,
) -> ordstate_status_t {
    unsafe {
        apply_venue_ffi(
            handle,
            input,
            out_buf,
            out_buf_cap,
            out_elem_size,
            out_arena,
            out_arena_cap,
            out_outcome,
            out_diag_opt,
            |i| {
                check_struct_size::<ordstate_venue_reject_cancel_t>(i.struct_size)?;
                Ok(VenueInput::EngineRejectCancel {
                    key: OrderKey::from_raw(i.key).map_err(|e| map_error(&e))?,
                    req_cl_ord_id: ClOrdId::from_ext_id(decode_req_ext_id(i.req_cl_ord_id)?),
                    reason: CxlRejReason::from_u8(i.reason).ok_or(ORDSTATE_STATUS_INVALID_ENUM)?,
                    venue_code: i.venue_code,
                    ts: Timestamp(i.ts),
                })
            },
        )
    }
}

/// Applies `VenueInput::EngineAcceptReplace`.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_venue_on_engine_accept_replace(
    handle: *mut ordstate_venue_t,
    input: *const ordstate_venue_accept_replace_t,
    out_buf: *mut ordstate_output_t,
    out_buf_cap: usize,
    out_elem_size: usize,
    out_arena: *mut u8,
    out_arena_cap: usize,
    out_outcome: *mut ordstate_outcome_t,
    out_diag_opt: *mut ordstate_diag_t,
) -> ordstate_status_t {
    unsafe {
        apply_venue_ffi(
            handle,
            input,
            out_buf,
            out_buf_cap,
            out_elem_size,
            out_arena,
            out_arena_cap,
            out_outcome,
            out_diag_opt,
            |i| {
                check_struct_size::<ordstate_venue_accept_replace_t>(i.struct_size)?;
                Ok(VenueInput::EngineAcceptReplace {
                    key: OrderKey::from_raw(i.key).map_err(|e| map_error(&e))?,
                    exec_id: ExecId::from_ext_id(decode_req_ext_id(i.exec_id)?),
                    req_cl_ord_id: ClOrdId::from_ext_id(decode_req_ext_id(i.req_cl_ord_id)?),
                    new_venue_order_id: decode_opt_ext_id(i.new_venue_order_id)?
                        .map(VenueOrderId::from_ext_id),
                    ts: Timestamp(i.ts),
                })
            },
        )
    }
}

/// Applies `VenueInput::EngineRejectReplace`.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_venue_on_engine_reject_replace(
    handle: *mut ordstate_venue_t,
    input: *const ordstate_venue_reject_replace_t,
    out_buf: *mut ordstate_output_t,
    out_buf_cap: usize,
    out_elem_size: usize,
    out_arena: *mut u8,
    out_arena_cap: usize,
    out_outcome: *mut ordstate_outcome_t,
    out_diag_opt: *mut ordstate_diag_t,
) -> ordstate_status_t {
    unsafe {
        apply_venue_ffi(
            handle,
            input,
            out_buf,
            out_buf_cap,
            out_elem_size,
            out_arena,
            out_arena_cap,
            out_outcome,
            out_diag_opt,
            |i| {
                check_struct_size::<ordstate_venue_reject_replace_t>(i.struct_size)?;
                Ok(VenueInput::EngineRejectReplace {
                    key: OrderKey::from_raw(i.key).map_err(|e| map_error(&e))?,
                    req_cl_ord_id: ClOrdId::from_ext_id(decode_req_ext_id(i.req_cl_ord_id)?),
                    reason: CxlRejReason::from_u8(i.reason).ok_or(ORDSTATE_STATUS_INVALID_ENUM)?,
                    venue_code: i.venue_code,
                    ts: Timestamp(i.ts),
                })
            },
        )
    }
}

/// Applies `VenueInput::EngineFill`.
///
/// # Fill-or-Kill (FOK) Matching-Engine Obligation
/// For multi-print Fill-or-Kill orders, the matching engine MUST verify irrevocable
/// full fillability and reserve sufficient `ledger_remaining_share` and
/// `seen_reports_remaining` capacity before submitting the first fill print.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_venue_on_engine_fill(
    handle: *mut ordstate_venue_t,
    input: *const ordstate_venue_fill_t,
    out_buf: *mut ordstate_output_t,
    out_buf_cap: usize,
    out_elem_size: usize,
    out_arena: *mut u8,
    out_arena_cap: usize,
    out_outcome: *mut ordstate_outcome_t,
    out_diag_opt: *mut ordstate_diag_t,
) -> ordstate_status_t {
    unsafe {
        apply_venue_ffi(
            handle,
            input,
            out_buf,
            out_buf_cap,
            out_elem_size,
            out_arena,
            out_arena_cap,
            out_outcome,
            out_diag_opt,
            |i| {
                check_struct_size::<ordstate_venue_fill_t>(i.struct_size)?;
                Ok(VenueInput::EngineFill {
                    key: OrderKey::from_raw(i.key).map_err(|e| map_error(&e))?,
                    exec_id: ExecId::from_ext_id(decode_req_ext_id(i.exec_id)?),
                    last_qty: decode_nz_qty(i.last_qty)?,
                    last_px: decode_price(i.last_px)?,
                    ts: Timestamp(i.ts),
                })
            },
        )
    }
}

/// Applies `VenueInput::EngineBust`.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_venue_on_engine_bust(
    handle: *mut ordstate_venue_t,
    input: *const ordstate_venue_bust_t,
    out_buf: *mut ordstate_output_t,
    out_buf_cap: usize,
    out_elem_size: usize,
    out_arena: *mut u8,
    out_arena_cap: usize,
    out_outcome: *mut ordstate_outcome_t,
    out_diag_opt: *mut ordstate_diag_t,
) -> ordstate_status_t {
    unsafe {
        apply_venue_ffi(
            handle,
            input,
            out_buf,
            out_buf_cap,
            out_elem_size,
            out_arena,
            out_arena_cap,
            out_outcome,
            out_diag_opt,
            |i| {
                check_struct_size::<ordstate_venue_bust_t>(i.struct_size)?;
                Ok(VenueInput::EngineBust {
                    key: OrderKey::from_raw(i.key).map_err(|e| map_error(&e))?,
                    exec_id: ExecId::from_ext_id(decode_req_ext_id(i.exec_id)?),
                    exec_ref_id: ExecId::from_ext_id(decode_req_ext_id(i.exec_ref_id)?),
                    reopen: decode_bool(i.reopen)?,
                    ts: Timestamp(i.ts),
                })
            },
        )
    }
}

/// Applies `VenueInput::EngineCorrect`.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_venue_on_engine_correct(
    handle: *mut ordstate_venue_t,
    input: *const ordstate_venue_correct_t,
    out_buf: *mut ordstate_output_t,
    out_buf_cap: usize,
    out_elem_size: usize,
    out_arena: *mut u8,
    out_arena_cap: usize,
    out_outcome: *mut ordstate_outcome_t,
    out_diag_opt: *mut ordstate_diag_t,
) -> ordstate_status_t {
    unsafe {
        apply_venue_ffi(
            handle,
            input,
            out_buf,
            out_buf_cap,
            out_elem_size,
            out_arena,
            out_arena_cap,
            out_outcome,
            out_diag_opt,
            |i| {
                check_struct_size::<ordstate_venue_correct_t>(i.struct_size)?;
                Ok(VenueInput::EngineCorrect {
                    key: OrderKey::from_raw(i.key).map_err(|e| map_error(&e))?,
                    exec_id: ExecId::from_ext_id(decode_req_ext_id(i.exec_id)?),
                    exec_ref_id: ExecId::from_ext_id(decode_req_ext_id(i.exec_ref_id)?),
                    new_qty: decode_nz_qty(i.new_qty)?,
                    new_px: decode_price(i.new_px)?,
                    reopen: decode_bool(i.reopen)?,
                    ts: Timestamp(i.ts),
                })
            },
        )
    }
}

/// Applies `VenueInput::EngineTriggerStop`.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_venue_on_engine_trigger_stop(
    handle: *mut ordstate_venue_t,
    input: *const ordstate_venue_trigger_stop_t,
    out_buf: *mut ordstate_output_t,
    out_buf_cap: usize,
    out_elem_size: usize,
    out_arena: *mut u8,
    out_arena_cap: usize,
    out_outcome: *mut ordstate_outcome_t,
    out_diag_opt: *mut ordstate_diag_t,
) -> ordstate_status_t {
    unsafe {
        apply_venue_ffi(
            handle,
            input,
            out_buf,
            out_buf_cap,
            out_elem_size,
            out_arena,
            out_arena_cap,
            out_outcome,
            out_diag_opt,
            |i| {
                check_struct_size::<ordstate_venue_trigger_stop_t>(i.struct_size)?;
                Ok(VenueInput::EngineTriggerStop {
                    key: OrderKey::from_raw(i.key).map_err(|e| map_error(&e))?,
                    exec_id: decode_opt_ext_id(i.exec_id)?.map(ExecId::from_ext_id),
                    triggered_stop_px: decode_opt_price(i.triggered_stop_px)?,
                    activated_limit_px: decode_opt_price(i.activated_limit_px)?,
                    ts: Timestamp(i.ts),
                })
            },
        )
    }
}

/// Applies `VenueInput::EngineRestate` (trailing stop price restatement).
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_venue_on_engine_restate(
    handle: *mut ordstate_venue_t,
    input: *const ordstate_venue_restate_t,
    out_buf: *mut ordstate_output_t,
    out_buf_cap: usize,
    out_elem_size: usize,
    out_arena: *mut u8,
    out_arena_cap: usize,
    out_outcome: *mut ordstate_outcome_t,
    out_diag_opt: *mut ordstate_diag_t,
) -> ordstate_status_t {
    unsafe {
        apply_venue_ffi(
            handle,
            input,
            out_buf,
            out_buf_cap,
            out_elem_size,
            out_arena,
            out_arena_cap,
            out_outcome,
            out_diag_opt,
            |i| {
                check_struct_size::<ordstate_venue_restate_t>(i.struct_size)?;
                Ok(VenueInput::EngineRestate {
                    key: OrderKey::from_raw(i.key).map_err(|e| map_error(&e))?,
                    exec_id: ExecId::from_ext_id(decode_req_ext_id(i.exec_id)?),
                    reason: ExecRestatementReason::from_u8(i.reason)
                        .ok_or(ORDSTATE_STATUS_INVALID_ENUM)?,
                    restate_rev: i.restate_rev,
                    new_stop_px: decode_price(i.new_stop_px)?,
                    ts: Timestamp(i.ts),
                })
            },
        )
    }
}

/// Applies `VenueInput::EngineExpire`.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_venue_on_engine_expire(
    handle: *mut ordstate_venue_t,
    input: *const ordstate_venue_expire_t,
    out_buf: *mut ordstate_output_t,
    out_buf_cap: usize,
    out_elem_size: usize,
    out_arena: *mut u8,
    out_arena_cap: usize,
    out_outcome: *mut ordstate_outcome_t,
    out_diag_opt: *mut ordstate_diag_t,
) -> ordstate_status_t {
    unsafe {
        apply_venue_ffi(
            handle,
            input,
            out_buf,
            out_buf_cap,
            out_elem_size,
            out_arena,
            out_arena_cap,
            out_outcome,
            out_diag_opt,
            |i| {
                check_struct_size::<ordstate_venue_expire_t>(i.struct_size)?;
                Ok(VenueInput::EngineExpire {
                    key: OrderKey::from_raw(i.key).map_err(|e| map_error(&e))?,
                    exec_id: ExecId::from_ext_id(decode_req_ext_id(i.exec_id)?),
                    expected_deadline_rev: if decode_bool(i.has_expected_deadline_rev)? {
                        Some(DeadlineRev::new(i.expected_deadline_rev))
                    } else {
                        None
                    },
                    ts: Timestamp(i.ts),
                })
            },
        )
    }
}

/// Applies `VenueInput::VenueTimer`.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_venue_on_timer(
    handle: *mut ordstate_venue_t,
    input: *const ordstate_venue_timer_t,
    out_buf: *mut ordstate_output_t,
    out_buf_cap: usize,
    out_elem_size: usize,
    out_arena: *mut u8,
    out_arena_cap: usize,
    out_outcome: *mut ordstate_outcome_t,
    out_diag_opt: *mut ordstate_diag_t,
) -> ordstate_status_t {
    unsafe {
        apply_venue_ffi(
            handle,
            input,
            out_buf,
            out_buf_cap,
            out_elem_size,
            out_arena,
            out_arena_cap,
            out_outcome,
            out_diag_opt,
            |i| {
                check_struct_size::<ordstate_venue_timer_t>(i.struct_size)?;
                Ok(VenueInput::VenueTimer {
                    key: OrderKey::from_raw(i.key).map_err(|e| map_error(&e))?,
                    deadline_rev: DeadlineRev::new(i.deadline_rev),
                    now: Timestamp(i.now),
                })
            },
        )
    }
}

/// Applies `VenueInput::VenueImportOrder`.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_venue_import_order(
    handle: *mut ordstate_venue_t,
    input: *const ordstate_venue_import_t,
    out_buf: *mut ordstate_output_t,
    out_buf_cap: usize,
    out_elem_size: usize,
    out_arena: *mut u8,
    out_arena_cap: usize,
    out_outcome: *mut ordstate_outcome_t,
    out_diag_opt: *mut ordstate_diag_t,
) -> ordstate_status_t {
    unsafe {
        apply_venue_ffi(
            handle,
            input,
            out_buf,
            out_buf_cap,
            out_elem_size,
            out_arena,
            out_arena_cap,
            out_outcome,
            out_diag_opt,
            |i| {
                check_struct_size::<ordstate_venue_import_t>(i.struct_size)?;
                let s = &i.snapshot;
                check_struct_size::<ordstate_venue_snapshot_t>(s.struct_size)?;
                let pending_cancel =
                    decode_opt_ext_id(s.pending_cancel_id)?.map(|id| PendingCancel {
                        req_cl_ord_id: ClOrdId::from_ext_id(id),
                    });
                let pending_replace = match decode_opt_ext_id(s.pending_replace_id)? {
                    Some(id) => {
                        let q = decode_opt_qty(s.pending_replace_qty)?
                            .ok_or(ORDSTATE_STATUS_INVALID_ENUM)?;
                        let rq = q
                            .rescale_to_command_scale(s.term_qty_scale)
                            .map_err(|e| map_error(&e.into()))?;
                        let lp = match decode_fu_price(s.pending_replace_limit_px)? {
                            FieldUpdate::Keep => FieldUpdate::Keep,
                            FieldUpdate::Clear => FieldUpdate::Clear,
                            FieldUpdate::Set(p) => FieldUpdate::Set(RawPrice(
                                p.rescale_to_command_scale(s.term_price_scale)
                                    .map_err(|e| map_error(&e.into()))?
                                    .get(),
                            )),
                        };
                        let sp = match decode_fu_price(s.pending_replace_stop_px)? {
                            FieldUpdate::Keep => FieldUpdate::Keep,
                            FieldUpdate::Clear => FieldUpdate::Clear,
                            FieldUpdate::Set(p) => FieldUpdate::Set(RawPrice(
                                p.rescale_to_command_scale(s.term_price_scale)
                                    .map_err(|e| map_error(&e.into()))?
                                    .get(),
                            )),
                        };
                        let exp = decode_fu_ts(s.pending_replace_expire_at)?;
                        let dq = match decode_fu_qty(s.pending_replace_display_qty)? {
                            FieldUpdate::Keep => FieldUpdate::Keep,
                            FieldUpdate::Clear => FieldUpdate::Clear,
                            FieldUpdate::Set(v) => FieldUpdate::Set(RawQty(
                                v.rescale_to_command_scale(s.term_qty_scale)
                                    .map_err(|e| map_error(&e.into()))?
                                    .get(),
                            )),
                        };
                        let mq = match decode_fu_qty(s.pending_replace_min_qty)? {
                            FieldUpdate::Keep => FieldUpdate::Keep,
                            FieldUpdate::Clear => FieldUpdate::Clear,
                            FieldUpdate::Set(v) => FieldUpdate::Set(RawQty(
                                v.rescale_to_command_scale(s.term_qty_scale)
                                    .map_err(|e| map_error(&e.into()))?
                                    .get(),
                            )),
                        };
                        let ps = decode_fu_price_spec(s.pending_replace_price_spec)?;
                        Some(PendingReplace {
                            req_cl_ord_id: ClOrdId::from_ext_id(id),
                            new_qty: RawQty(rq.get()),
                            new_limit_px: lp,
                            new_stop_px: sp,
                            new_expire_at: exp,
                            new_display_qty: dq,
                            new_min_qty: mq,
                            new_price_spec: ps,
                        })
                    }
                    None => None,
                };
                Ok(VenueInput::VenueImportOrder {
                    snapshot: VenueOrderSnapshot {
                        instrument_id: InstrumentId::from_ext_id(decode_req_ext_id(
                            s.instrument_id,
                        )?),
                        active_cl_ord_id: ClOrdId::from_ext_id(decode_req_ext_id(s.cl_ord_id)?),
                        active_venue_order_id: decode_opt_ext_id(s.venue_order_id)?
                            .map(VenueOrderId::from_ext_id),
                        ack: AckState::from_u8(s.ack).ok_or(ORDSTATE_STATUS_INVALID_ENUM)?,
                        closure: ClosureState::from_u8(s.closure)
                            .ok_or(ORDSTATE_STATUS_INVALID_ENUM)?,
                        side: Side::from_u8(s.side).ok_or(ORDSTATE_STATUS_INVALID_ENUM)?,
                        ord_type: OrdType::from_u8(s.ord_type)
                            .ok_or(ORDSTATE_STATUS_INVALID_ENUM)?,
                        tif: TimeInForce::from_u8(s.tif).ok_or(ORDSTATE_STATUS_INVALID_ENUM)?,
                        is_triggered: decode_bool(s.is_triggered)?,
                        term_price_scale: s.term_price_scale,
                        term_qty_scale: s.term_qty_scale,
                        order_qty: decode_nz_qty(s.order_qty)?,
                        limit_px: decode_opt_price(s.limit_px)?,
                        stop_px: decode_opt_price(s.stop_px)?,
                        cum_executed: decode_qty(s.cum_executed)?,
                        notional: RawNotional::from_lo_hi(s.notional_lo, s.notional_hi),
                        expire_at: if decode_bool(s.has_expire_at)? {
                            Some(Timestamp(s.expire_at))
                        } else {
                            None
                        },
                        deadline_rev: DeadlineRev::new(s.deadline_rev),
                        exec_inst: ExecInstFlags::from_bits(s.exec_inst),
                        display_qty: decode_opt_nz_qty(s.display_qty)?,
                        min_qty: decode_opt_nz_qty(s.min_qty)?,
                        price_spec: decode_price_spec(s.price_spec)?,
                        last_restate_rev: s.last_restate_rev,
                        user_data: UserData(s.user_data),
                        pending_cancel,
                        pending_replace,
                    },
                    ts: Timestamp(i.ts),
                })
            },
        )
    }
}

/// Applies `VenueInput::VenuePurge`.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_venue_purge(
    handle: *mut ordstate_venue_t,
    input: *const ordstate_purge_t,
    out_buf: *mut ordstate_output_t,
    out_buf_cap: usize,
    out_elem_size: usize,
    out_arena: *mut u8,
    out_arena_cap: usize,
    out_outcome: *mut ordstate_outcome_t,
    out_diag_opt: *mut ordstate_diag_t,
) -> ordstate_status_t {
    unsafe {
        apply_venue_ffi(
            handle,
            input,
            out_buf,
            out_buf_cap,
            out_elem_size,
            out_arena,
            out_arena_cap,
            out_outcome,
            out_diag_opt,
            |i| {
                check_struct_size::<ordstate_purge_t>(i.struct_size)?;
                Ok(VenueInput::VenuePurge {
                    key: OrderKey::from_raw(i.key).map_err(|e| map_error(&e))?,
                    confirm_discard_history: decode_bool(i.confirm_discard_history)?,
                    ts: Timestamp(i.ts),
                })
            },
        )
    }
}
