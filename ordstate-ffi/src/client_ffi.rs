//! C ABI entry points for `ClientRegistry` (13 lifecycle/view/export/pending-ID/replay + 20 inputs = 33 symbols).

#![allow(non_camel_case_types)]

use ordstate_core::prelude::*;

use crate::abi_types::{
    ordstate_client_ack_new_t, ordstate_client_adopt_t, ordstate_client_cancel_reject_t,
    ordstate_client_canceled_t, ordstate_client_exec_t, ordstate_client_expired_t,
    ordstate_client_not_found_t, ordstate_client_reject_new_t, ordstate_client_replaced_t,
    ordstate_client_restated_t, ordstate_client_send_ambiguous_t, ordstate_client_send_cancel_t,
    ordstate_client_send_failed_t, ordstate_client_send_new_t, ordstate_client_send_replace_t,
    ordstate_client_snapshot_t, ordstate_client_timer_t, ordstate_client_trade_cancel_t,
    ordstate_client_trade_correct_t, ordstate_config_t, ordstate_diag_t, ordstate_order_snapshot_t,
    ordstate_order_view_t, ordstate_outcome_t, ordstate_purge_t,
};
use crate::guard::{
    check_struct_size, copy_bytes_out, decode_bool, decode_config, decode_fu_nz_qty,
    decode_fu_price, decode_fu_price_spec, decode_fu_ts, decode_nz_qty, decode_obs,
    decode_opt_ext_id, decode_opt_nz_qty, decode_opt_price, decode_opt_qty, decode_order_ref,
    decode_order_snapshot, decode_price, decode_price_spec, decode_req_ext_id,
    encode_order_snapshot, encode_order_view, guard_mut, ordstate_client_t, validate_apply_outputs,
    write_ffi_outputs,
};
use crate::output::{encode_client_output, ordstate_output_t};
use crate::status::{
    ORDSTATE_STATUS_BUFFER_TOO_SMALL, ORDSTATE_STATUS_INVALID_ENUM, ORDSTATE_STATUS_NULL_POINTER,
    ORDSTATE_STATUS_OK, ORDSTATE_STATUS_POISONED, map_error, ordstate_status_t, write_diag,
};

/// Creates a new `ordstate_client_t` handle.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_client_create(
    config: *const ordstate_config_t,
    out_handle: *mut *mut ordstate_client_t,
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
    match ClientRegistry::try_new(cfg) {
        Ok(reg) => {
            let boxed = Box::new(ordstate_client_t {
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
                _ => "client creation failed",
            };
            unsafe { write_diag(out_diag_opt, code, msg) };
            code
        }
    }
}

/// Frees an `ordstate_client_t` handle (`NULL` is a no-op).
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_client_free(handle: *mut ordstate_client_t) {
    if !handle.is_null() {
        // SAFETY: Pointer was created by `ordstate_client_create` via `Box::into_raw`.
        drop(unsafe { Box::from_raw(handle) });
    }
}

/// Writes the canonical 32-byte SHA-256 `config_digest` of a client handle into `out_digest`.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_client_config_digest(
    handle: *const ordstate_client_t,
    out_digest: *mut [u8; 32],
    out_diag_opt: *mut ordstate_diag_t,
) -> ordstate_status_t {
    if handle.is_null() || out_digest.is_null() {
        unsafe { write_diag(out_diag_opt, ORDSTATE_STATUS_NULL_POINTER, "null pointer") };
        return ORDSTATE_STATUS_NULL_POINTER;
    }
    let h = unsafe { &*handle };
    if h.poisoned {
        return ORDSTATE_STATUS_POISONED;
    }
    unsafe { *out_digest = h.inner.config_digest() };
    ORDSTATE_STATUS_OK
}

/// Reads a snapshot view of the client order identified by `order_key`.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_client_get_order(
    handle: *const ordstate_client_t,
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
        return ORDSTATE_STATUS_POISONED;
    }
    let view_ref = unsafe { &mut *out_view };
    if let Err(code) = check_struct_size::<ordstate_order_view_t>(view_ref.struct_size) {
        return code;
    }
    let key = match OrderKey::from_raw(order_key) {
        Ok(k) => k,
        Err(e) => return map_error(&e),
    };
    match h.inner.get_order(key) {
        Ok(v) => {
            *view_ref = encode_order_view(&v);
            ORDSTATE_STATUS_OK
        }
        Err(e) => map_error(&e),
    }
}

/// Copies the active `ClOrdId` bytes for `order_key` into `out_buf`.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_client_get_cl_ord_id(
    handle: *const ordstate_client_t,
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
pub unsafe extern "C" fn ordstate_client_get_venue_order_id(
    handle: *const ordstate_client_t,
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
pub unsafe extern "C" fn ordstate_client_get_instrument_id(
    handle: *const ordstate_client_t,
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

/// Copies the pending cancel `ClOrdId` bytes for `order_key` into `out_buf` (`*out_len = 0` if none).
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_client_get_pending_cancel_id(
    handle: *const ordstate_client_t,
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
    match h.inner.get_pending_cancel_id(key) {
        Ok(opt_id) => {
            let bytes = opt_id.as_ref().map_or(&[][..], ClOrdId::as_bytes);
            match unsafe { copy_bytes_out(bytes, out_buf, cap, out_len) } {
                Ok(()) => ORDSTATE_STATUS_OK,
                Err(code) => code,
            }
        }
        Err(e) => map_error(&e),
    }
}

/// Copies the pending replace `ClOrdId` bytes for `order_key` into `out_buf` (`*out_len = 0` if none).
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_client_get_pending_replace_id(
    handle: *const ordstate_client_t,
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
    match h.inner.get_pending_replace_id(key) {
        Ok(opt_id) => {
            let bytes = opt_id.as_ref().map_or(&[][..], ClOrdId::as_bytes);
            match unsafe { copy_bytes_out(bytes, out_buf, cap, out_len) } {
                Ok(()) => ORDSTATE_STATUS_OK,
                Err(code) => code,
            }
        }
        Err(e) => map_error(&e),
    }
}

/// Exports a client order snapshot into `out_snapshot`.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_client_export_order(
    handle: *const ordstate_client_t,
    order_key: u64,
    out_snapshot: *mut ordstate_order_snapshot_t,
    out_diag_opt: *mut ordstate_diag_t,
) -> ordstate_status_t {
    if handle.is_null() || out_snapshot.is_null() {
        unsafe { write_diag(out_diag_opt, ORDSTATE_STATUS_NULL_POINTER, "null pointer") };
        return ORDSTATE_STATUS_NULL_POINTER;
    }
    let h = unsafe { &*handle };
    if h.poisoned {
        return ORDSTATE_STATUS_POISONED;
    }
    let out_ref = unsafe { &mut *out_snapshot };
    if let Err(code) = check_struct_size::<ordstate_order_snapshot_t>(out_ref.struct_size) {
        return code;
    }
    let key = match OrderKey::from_raw(order_key) {
        Ok(k) => k,
        Err(e) => return map_error(&e),
    };
    match h.inner.export_order(key) {
        Ok(s) => {
            *out_ref = encode_order_snapshot(&s);
            ORDSTATE_STATUS_OK
        }
        Err(e) => map_error(&e),
    }
}

/// Iterates live client order keys in ascending `slot_index` order starting from `*io_cursor`.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_client_iter_orders(
    handle: *const ordstate_client_t,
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

/// Copies the canonical binary replay record cached by the most recent non-error client `apply`.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_client_last_record(
    handle: *const ordstate_client_t,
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

/// Replays a canonical binary client input record while suppressing all side-effect outputs.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_client_replay_record(
    handle: *mut ordstate_client_t,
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
                Err(e) => return Err((map_error(&e), "client replay failed")),
            };
            write_ffi_outputs(
                res,
                &staged,
                ClientOutput::arena_bytes,
                encode_client_output,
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
unsafe fn apply_client_ffi<T, F>(
    handle: *mut ordstate_client_t,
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
    F: FnOnce(&T) -> Result<ClientInput, ordstate_status_t>,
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
                Err(e) => return Err((map_error(&e), "client apply failed")),
            };
            write_ffi_outputs(
                res,
                &staged,
                ClientOutput::arena_bytes,
                encode_client_output,
                buf_slice,
                arena_slice,
                outcome_ref,
            )
            .map_err(|c| (c, "output buffer too small"))?;
            Ok(())
        })
    }
}

/// Applies `ClientInput::SendNew`.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_client_send_new(
    handle: *mut ordstate_client_t,
    input: *const ordstate_client_send_new_t,
    out_buf: *mut ordstate_output_t,
    out_buf_cap: usize,
    out_elem_size: usize,
    out_arena: *mut u8,
    out_arena_cap: usize,
    out_outcome: *mut ordstate_outcome_t,
    out_diag_opt: *mut ordstate_diag_t,
) -> ordstate_status_t {
    unsafe {
        apply_client_ffi(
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
                check_struct_size::<ordstate_client_send_new_t>(i.struct_size)?;
                Ok(ClientInput::SendNew {
                    cl_ord_id: ClOrdId::from_ext_id(decode_req_ext_id(i.cl_ord_id)?),
                    instrument_id: InstrumentId::from_ext_id(decode_req_ext_id(i.instrument_id)?),
                    side: Side::from_u8(i.side).ok_or(ORDSTATE_STATUS_INVALID_ENUM)?,
                    ord_type: OrdType::from_u8(i.ord_type).ok_or(ORDSTATE_STATUS_INVALID_ENUM)?,
                    tif: TimeInForce::from_u8(i.tif).ok_or(ORDSTATE_STATUS_INVALID_ENUM)?,
                    term_price_scale: i.term_price_scale,
                    term_qty_scale: i.term_qty_scale,
                    qty: decode_nz_qty(i.qty)?,
                    limit_px: decode_opt_price(i.limit_px)?,
                    stop_px: decode_opt_price(i.stop_px)?,
                    expire_at: if decode_bool(i.has_expire_at)? {
                        Some(Timestamp(i.expire_at))
                    } else {
                        None
                    },
                    exec_inst: ExecInstFlags::from_bits(i.exec_inst),
                    display_qty: decode_opt_nz_qty(i.display_qty)?,
                    min_qty: decode_opt_nz_qty(i.min_qty)?,
                    price_spec: decode_price_spec(i.price_spec)?,
                    user_data: UserData(i.user_data),
                    ts: Timestamp(i.ts),
                })
            },
        )
    }
}

/// Applies `ClientInput::SendCancel`.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_client_send_cancel(
    handle: *mut ordstate_client_t,
    input: *const ordstate_client_send_cancel_t,
    out_buf: *mut ordstate_output_t,
    out_buf_cap: usize,
    out_elem_size: usize,
    out_arena: *mut u8,
    out_arena_cap: usize,
    out_outcome: *mut ordstate_outcome_t,
    out_diag_opt: *mut ordstate_diag_t,
) -> ordstate_status_t {
    unsafe {
        apply_client_ffi(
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
                check_struct_size::<ordstate_client_send_cancel_t>(i.struct_size)?;
                Ok(ClientInput::SendCancel {
                    req_cl_ord_id: ClOrdId::from_ext_id(decode_req_ext_id(i.req_cl_ord_id)?),
                    target: decode_order_ref(i.target)?,
                    ts: Timestamp(i.ts),
                })
            },
        )
    }
}

/// Applies `ClientInput::SendReplace`.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_client_send_replace(
    handle: *mut ordstate_client_t,
    input: *const ordstate_client_send_replace_t,
    out_buf: *mut ordstate_output_t,
    out_buf_cap: usize,
    out_elem_size: usize,
    out_arena: *mut u8,
    out_arena_cap: usize,
    out_outcome: *mut ordstate_outcome_t,
    out_diag_opt: *mut ordstate_diag_t,
) -> ordstate_status_t {
    unsafe {
        apply_client_ffi(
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
                check_struct_size::<ordstate_client_send_replace_t>(i.struct_size)?;
                Ok(ClientInput::SendReplace {
                    req_cl_ord_id: ClOrdId::from_ext_id(decode_req_ext_id(i.req_cl_ord_id)?),
                    target: decode_order_ref(i.target)?,
                    new_qty: decode_nz_qty(i.new_qty)?,
                    new_limit_px: decode_fu_price(i.new_limit_px)?,
                    new_stop_px: decode_fu_price(i.new_stop_px)?,
                    new_expire_at: decode_fu_ts(i.new_expire_at)?,
                    new_display_qty: decode_fu_nz_qty(i.new_display_qty)?,
                    new_min_qty: decode_fu_nz_qty(i.new_min_qty)?,
                    new_price_spec: decode_fu_price_spec(i.new_price_spec)?,
                    ts: Timestamp(i.ts),
                })
            },
        )
    }
}

/// Applies `ClientInput::SendFailed`.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_client_on_send_failed(
    handle: *mut ordstate_client_t,
    input: *const ordstate_client_send_failed_t,
    out_buf: *mut ordstate_output_t,
    out_buf_cap: usize,
    out_elem_size: usize,
    out_arena: *mut u8,
    out_arena_cap: usize,
    out_outcome: *mut ordstate_outcome_t,
    out_diag_opt: *mut ordstate_diag_t,
) -> ordstate_status_t {
    unsafe {
        apply_client_ffi(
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
                check_struct_size::<ordstate_client_send_failed_t>(i.struct_size)?;
                Ok(ClientInput::SendFailed {
                    req_cl_ord_id: ClOrdId::from_ext_id(decode_req_ext_id(i.req_cl_ord_id)?),
                    reason: LocalRejectReason::from_u8(i.reason)
                        .ok_or(ORDSTATE_STATUS_INVALID_ENUM)?,
                    ts: Timestamp(i.ts),
                })
            },
        )
    }
}

/// Applies `ClientInput::SendAmbiguous`.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_client_on_send_ambiguous(
    handle: *mut ordstate_client_t,
    input: *const ordstate_client_send_ambiguous_t,
    out_buf: *mut ordstate_output_t,
    out_buf_cap: usize,
    out_elem_size: usize,
    out_arena: *mut u8,
    out_arena_cap: usize,
    out_outcome: *mut ordstate_outcome_t,
    out_diag_opt: *mut ordstate_diag_t,
) -> ordstate_status_t {
    unsafe {
        apply_client_ffi(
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
                check_struct_size::<ordstate_client_send_ambiguous_t>(i.struct_size)?;
                Ok(ClientInput::SendAmbiguous {
                    req_cl_ord_id: ClOrdId::from_ext_id(decode_req_ext_id(i.req_cl_ord_id)?),
                    ts: Timestamp(i.ts),
                })
            },
        )
    }
}

/// Applies `ClientInput::OrderNotFound`.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_client_on_order_not_found(
    handle: *mut ordstate_client_t,
    input: *const ordstate_client_not_found_t,
    out_buf: *mut ordstate_output_t,
    out_buf_cap: usize,
    out_elem_size: usize,
    out_arena: *mut u8,
    out_arena_cap: usize,
    out_outcome: *mut ordstate_outcome_t,
    out_diag_opt: *mut ordstate_diag_t,
) -> ordstate_status_t {
    unsafe {
        apply_client_ffi(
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
                check_struct_size::<ordstate_client_not_found_t>(i.struct_size)?;
                Ok(ClientInput::OrderNotFound {
                    target: decode_order_ref(i.target)?,
                    req_cl_ord_id: ClOrdId::from_ext_id(decode_req_ext_id(i.req_cl_ord_id)?),
                    after_completed_send: decode_bool(i.after_completed_send)?,
                    obs_boundary: decode_obs(i.obs_boundary)?,
                    ts: Timestamp(i.ts),
                })
            },
        )
    }
}

/// Applies `ClientInput::OnAckNew`.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_client_on_ack_new(
    handle: *mut ordstate_client_t,
    input: *const ordstate_client_ack_new_t,
    out_buf: *mut ordstate_output_t,
    out_buf_cap: usize,
    out_elem_size: usize,
    out_arena: *mut u8,
    out_arena_cap: usize,
    out_outcome: *mut ordstate_outcome_t,
    out_diag_opt: *mut ordstate_diag_t,
) -> ordstate_status_t {
    unsafe {
        apply_client_ffi(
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
                check_struct_size::<ordstate_client_ack_new_t>(i.struct_size)?;
                Ok(ClientInput::OnAckNew {
                    target: decode_order_ref(i.target)?,
                    cl_ord_id: decode_opt_ext_id(i.cl_ord_id)?.map(ClOrdId::from_ext_id),
                    venue_order_id: decode_opt_ext_id(i.venue_order_id)?
                        .map(VenueOrderId::from_ext_id),
                    obs_boundary: decode_obs(i.obs_boundary)?,
                    ts: Timestamp(i.ts),
                })
            },
        )
    }
}

/// Applies `ClientInput::OnRejectNew`.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_client_on_reject_new(
    handle: *mut ordstate_client_t,
    input: *const ordstate_client_reject_new_t,
    out_buf: *mut ordstate_output_t,
    out_buf_cap: usize,
    out_elem_size: usize,
    out_arena: *mut u8,
    out_arena_cap: usize,
    out_outcome: *mut ordstate_outcome_t,
    out_diag_opt: *mut ordstate_diag_t,
) -> ordstate_status_t {
    unsafe {
        apply_client_ffi(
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
                check_struct_size::<ordstate_client_reject_new_t>(i.struct_size)?;
                Ok(ClientInput::OnRejectNew {
                    target: decode_order_ref(i.target)?,
                    cl_ord_id: decode_opt_ext_id(i.cl_ord_id)?.map(ClOrdId::from_ext_id),
                    venue_order_id: decode_opt_ext_id(i.venue_order_id)?
                        .map(VenueOrderId::from_ext_id),
                    obs_boundary: decode_obs(i.obs_boundary)?,
                    reason: OrdRejReason::from_u8(i.reason).ok_or(ORDSTATE_STATUS_INVALID_ENUM)?,
                    venue_code: i.venue_code,
                    ts: Timestamp(i.ts),
                })
            },
        )
    }
}

/// Applies `ClientInput::OnExecution`.
///
/// # Adapter Warrant (`freshness_proven`)
/// Setting `freshness_proven = 1` warrants that this execution has never been applied to
/// this order and strictly follows the latest authoritative anchor/eviction boundary.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_client_on_execution(
    handle: *mut ordstate_client_t,
    input: *const ordstate_client_exec_t,
    out_buf: *mut ordstate_output_t,
    out_buf_cap: usize,
    out_elem_size: usize,
    out_arena: *mut u8,
    out_arena_cap: usize,
    out_outcome: *mut ordstate_outcome_t,
    out_diag_opt: *mut ordstate_diag_t,
) -> ordstate_status_t {
    unsafe {
        apply_client_ffi(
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
                check_struct_size::<ordstate_client_exec_t>(i.struct_size)?;
                Ok(ClientInput::OnExecution {
                    target: decode_order_ref(i.target)?,
                    cl_ord_id: decode_opt_ext_id(i.cl_ord_id)?.map(ClOrdId::from_ext_id),
                    venue_order_id: decode_opt_ext_id(i.venue_order_id)?
                        .map(VenueOrderId::from_ext_id),
                    obs_boundary: decode_obs(i.obs_boundary)?,
                    exec_id: ExecId::from_ext_id(decode_req_ext_id(i.exec_id)?),
                    last_qty: decode_nz_qty(i.last_qty)?,
                    last_px: decode_price(i.last_px)?,
                    reported_cum: decode_opt_qty(i.reported_cum)?,
                    reported_leaves: decode_opt_qty(i.reported_leaves)?,
                    reported_avg_px: decode_opt_price(i.reported_avg_px)?,
                    reported_status: if decode_bool(i.has_reported_status)? {
                        Some(ReportedStatus::new(i.reported_status))
                    } else {
                        None
                    },
                    alias_segment: decode_opt_ext_id(i.alias_segment)?,
                    freshness_proven: decode_bool(i.freshness_proven)?,
                    ts: Timestamp(i.ts),
                })
            },
        )
    }
}

/// Applies `ClientInput::OnCanceled`.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_client_on_canceled(
    handle: *mut ordstate_client_t,
    input: *const ordstate_client_canceled_t,
    out_buf: *mut ordstate_output_t,
    out_buf_cap: usize,
    out_elem_size: usize,
    out_arena: *mut u8,
    out_arena_cap: usize,
    out_outcome: *mut ordstate_outcome_t,
    out_diag_opt: *mut ordstate_diag_t,
) -> ordstate_status_t {
    unsafe {
        apply_client_ffi(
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
                check_struct_size::<ordstate_client_canceled_t>(i.struct_size)?;
                Ok(ClientInput::OnCanceled {
                    target: decode_order_ref(i.target)?,
                    cl_ord_id: decode_opt_ext_id(i.cl_ord_id)?.map(ClOrdId::from_ext_id),
                    venue_order_id: decode_opt_ext_id(i.venue_order_id)?
                        .map(VenueOrderId::from_ext_id),
                    obs_boundary: decode_obs(i.obs_boundary)?,
                    reported_cum: decode_opt_qty(i.reported_cum)?,
                    reported_leaves: decode_opt_qty(i.reported_leaves)?,
                    reported_avg_px: decode_opt_price(i.reported_avg_px)?,
                    ts: Timestamp(i.ts),
                })
            },
        )
    }
}

/// Applies `ClientInput::OnReplaced`.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_client_on_replaced(
    handle: *mut ordstate_client_t,
    input: *const ordstate_client_replaced_t,
    out_buf: *mut ordstate_output_t,
    out_buf_cap: usize,
    out_elem_size: usize,
    out_arena: *mut u8,
    out_arena_cap: usize,
    out_outcome: *mut ordstate_outcome_t,
    out_diag_opt: *mut ordstate_diag_t,
) -> ordstate_status_t {
    unsafe {
        apply_client_ffi(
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
                check_struct_size::<ordstate_client_replaced_t>(i.struct_size)?;
                Ok(ClientInput::OnReplaced {
                    target: decode_order_ref(i.target)?,
                    cl_ord_id: decode_opt_ext_id(i.cl_ord_id)?.map(ClOrdId::from_ext_id),
                    venue_order_id: decode_opt_ext_id(i.venue_order_id)?
                        .map(VenueOrderId::from_ext_id),
                    obs_boundary: decode_obs(i.obs_boundary)?,
                    req_cl_ord_id: decode_opt_ext_id(i.req_cl_ord_id)?.map(ClOrdId::from_ext_id),
                    unsolicited: decode_bool(i.unsolicited)?,
                    new_venue_order_id: decode_opt_ext_id(i.new_venue_order_id)?
                        .map(VenueOrderId::from_ext_id),
                    new_qty: decode_nz_qty(i.new_qty)?,
                    new_limit_px: decode_fu_price(i.new_limit_px)?,
                    new_stop_px: decode_fu_price(i.new_stop_px)?,
                    new_expire_at: decode_fu_ts(i.new_expire_at)?,
                    new_display_qty: decode_fu_nz_qty(i.new_display_qty)?,
                    new_min_qty: decode_fu_nz_qty(i.new_min_qty)?,
                    new_price_spec: decode_fu_price_spec(i.new_price_spec)?,
                    resets_cum_baseline: decode_bool(i.resets_cum_baseline)?,
                    ts: Timestamp(i.ts),
                })
            },
        )
    }
}

/// Applies `ClientInput::OnExpired`.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_client_on_expired(
    handle: *mut ordstate_client_t,
    input: *const ordstate_client_expired_t,
    out_buf: *mut ordstate_output_t,
    out_buf_cap: usize,
    out_elem_size: usize,
    out_arena: *mut u8,
    out_arena_cap: usize,
    out_outcome: *mut ordstate_outcome_t,
    out_diag_opt: *mut ordstate_diag_t,
) -> ordstate_status_t {
    unsafe {
        apply_client_ffi(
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
                check_struct_size::<ordstate_client_expired_t>(i.struct_size)?;
                Ok(ClientInput::OnExpired {
                    target: decode_order_ref(i.target)?,
                    cl_ord_id: decode_opt_ext_id(i.cl_ord_id)?.map(ClOrdId::from_ext_id),
                    venue_order_id: decode_opt_ext_id(i.venue_order_id)?
                        .map(VenueOrderId::from_ext_id),
                    obs_boundary: decode_obs(i.obs_boundary)?,
                    reported_cum: decode_opt_qty(i.reported_cum)?,
                    ts: Timestamp(i.ts),
                })
            },
        )
    }
}

/// Applies `ClientInput::OnCancelReject`.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_client_on_cancel_reject(
    handle: *mut ordstate_client_t,
    input: *const ordstate_client_cancel_reject_t,
    out_buf: *mut ordstate_output_t,
    out_buf_cap: usize,
    out_elem_size: usize,
    out_arena: *mut u8,
    out_arena_cap: usize,
    out_outcome: *mut ordstate_outcome_t,
    out_diag_opt: *mut ordstate_diag_t,
) -> ordstate_status_t {
    unsafe {
        apply_client_ffi(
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
                check_struct_size::<ordstate_client_cancel_reject_t>(i.struct_size)?;
                Ok(ClientInput::OnCancelReject {
                    target: decode_order_ref(i.target)?,
                    cl_ord_id: decode_opt_ext_id(i.cl_ord_id)?.map(ClOrdId::from_ext_id),
                    venue_order_id: decode_opt_ext_id(i.venue_order_id)?
                        .map(VenueOrderId::from_ext_id),
                    obs_boundary: decode_obs(i.obs_boundary)?,
                    req_cl_ord_id: ClOrdId::from_ext_id(decode_req_ext_id(i.req_cl_ord_id)?),
                    response_to: CxlRejResponseTo::from_u8(i.response_to)
                        .ok_or(ORDSTATE_STATUS_INVALID_ENUM)?,
                    reason: CxlRejReason::from_u8(i.reason).ok_or(ORDSTATE_STATUS_INVALID_ENUM)?,
                    reported_status: if decode_bool(i.has_reported_status)? {
                        Some(ReportedStatus::new(i.reported_status))
                    } else {
                        None
                    },
                    venue_code: i.venue_code,
                    ts: Timestamp(i.ts),
                })
            },
        )
    }
}

/// Applies `ClientInput::OnRestated`.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_client_on_restated(
    handle: *mut ordstate_client_t,
    input: *const ordstate_client_restated_t,
    out_buf: *mut ordstate_output_t,
    out_buf_cap: usize,
    out_elem_size: usize,
    out_arena: *mut u8,
    out_arena_cap: usize,
    out_outcome: *mut ordstate_outcome_t,
    out_diag_opt: *mut ordstate_diag_t,
) -> ordstate_status_t {
    unsafe {
        apply_client_ffi(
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
                check_struct_size::<ordstate_client_restated_t>(i.struct_size)?;
                Ok(ClientInput::OnRestated {
                    target: decode_order_ref(i.target)?,
                    cl_ord_id: decode_opt_ext_id(i.cl_ord_id)?.map(ClOrdId::from_ext_id),
                    venue_order_id: decode_opt_ext_id(i.venue_order_id)?
                        .map(VenueOrderId::from_ext_id),
                    obs_boundary: decode_obs(i.obs_boundary)?,
                    restatement_reason: ExecRestatementReason::from_u8(i.restatement_reason)
                        .ok_or(ORDSTATE_STATUS_INVALID_ENUM)?,
                    triggered: decode_bool(i.triggered)?,
                    new_qty: decode_opt_nz_qty(i.new_qty)?,
                    new_limit_px: decode_opt_price(i.new_limit_px)?,
                    new_stop_px: decode_opt_price(i.new_stop_px)?,
                    new_display_qty: decode_fu_nz_qty(i.new_display_qty)?,
                    new_min_qty: decode_fu_nz_qty(i.new_min_qty)?,
                    new_price_spec: decode_fu_price_spec(i.new_price_spec)?,
                    reported_status: if decode_bool(i.has_reported_status)? {
                        Some(ReportedStatus::new(i.reported_status))
                    } else {
                        None
                    },
                    ts: Timestamp(i.ts),
                })
            },
        )
    }
}

/// Applies `ClientInput::OnTradeCancel`.
///
/// # Adapter Warrants
/// `freshness_proven = 1` warrants strict post-anchor freshness; `predecessor_proven = 1`
/// warrants that the referenced ledger entry holds the exact active revision in the snapshot.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_client_on_trade_cancel(
    handle: *mut ordstate_client_t,
    input: *const ordstate_client_trade_cancel_t,
    out_buf: *mut ordstate_output_t,
    out_buf_cap: usize,
    out_elem_size: usize,
    out_arena: *mut u8,
    out_arena_cap: usize,
    out_outcome: *mut ordstate_outcome_t,
    out_diag_opt: *mut ordstate_diag_t,
) -> ordstate_status_t {
    unsafe {
        apply_client_ffi(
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
                check_struct_size::<ordstate_client_trade_cancel_t>(i.struct_size)?;
                Ok(ClientInput::OnTradeCancel {
                    target: decode_order_ref(i.target)?,
                    cl_ord_id: decode_opt_ext_id(i.cl_ord_id)?.map(ClOrdId::from_ext_id),
                    venue_order_id: decode_opt_ext_id(i.venue_order_id)?
                        .map(VenueOrderId::from_ext_id),
                    obs_boundary: decode_obs(i.obs_boundary)?,
                    exec_id: ExecId::from_ext_id(decode_req_ext_id(i.exec_id)?),
                    exec_ref_id: ExecId::from_ext_id(decode_req_ext_id(i.exec_ref_id)?),
                    rev_num: if decode_bool(i.has_rev_num)? {
                        Some(i.rev_num)
                    } else {
                        None
                    },
                    reported_cum: decode_opt_qty(i.reported_cum)?,
                    reported_leaves: decode_opt_qty(i.reported_leaves)?,
                    reported_status: if decode_bool(i.has_reported_status)? {
                        Some(ReportedStatus::new(i.reported_status))
                    } else {
                        None
                    },
                    freshness_proven: decode_bool(i.freshness_proven)?,
                    predecessor_proven: decode_bool(i.predecessor_proven)?,
                    ts: Timestamp(i.ts),
                })
            },
        )
    }
}

/// Applies `ClientInput::OnTradeCorrect`.
///
/// # Adapter Warrants
/// `freshness_proven = 1` warrants strict post-anchor freshness; `predecessor_proven = 1`
/// warrants that the referenced ledger entry holds the exact active revision in the snapshot.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_client_on_trade_correct(
    handle: *mut ordstate_client_t,
    input: *const ordstate_client_trade_correct_t,
    out_buf: *mut ordstate_output_t,
    out_buf_cap: usize,
    out_elem_size: usize,
    out_arena: *mut u8,
    out_arena_cap: usize,
    out_outcome: *mut ordstate_outcome_t,
    out_diag_opt: *mut ordstate_diag_t,
) -> ordstate_status_t {
    unsafe {
        apply_client_ffi(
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
                check_struct_size::<ordstate_client_trade_correct_t>(i.struct_size)?;
                Ok(ClientInput::OnTradeCorrect {
                    target: decode_order_ref(i.target)?,
                    cl_ord_id: decode_opt_ext_id(i.cl_ord_id)?.map(ClOrdId::from_ext_id),
                    venue_order_id: decode_opt_ext_id(i.venue_order_id)?
                        .map(VenueOrderId::from_ext_id),
                    obs_boundary: decode_obs(i.obs_boundary)?,
                    exec_id: ExecId::from_ext_id(decode_req_ext_id(i.exec_id)?),
                    exec_ref_id: ExecId::from_ext_id(decode_req_ext_id(i.exec_ref_id)?),
                    rev_num: if decode_bool(i.has_rev_num)? {
                        Some(i.rev_num)
                    } else {
                        None
                    },
                    new_qty: decode_nz_qty(i.new_qty)?,
                    new_px: decode_price(i.new_px)?,
                    reported_cum: decode_opt_qty(i.reported_cum)?,
                    reported_leaves: decode_opt_qty(i.reported_leaves)?,
                    reported_status: if decode_bool(i.has_reported_status)? {
                        Some(ReportedStatus::new(i.reported_status))
                    } else {
                        None
                    },
                    freshness_proven: decode_bool(i.freshness_proven)?,
                    predecessor_proven: decode_bool(i.predecessor_proven)?,
                    ts: Timestamp(i.ts),
                })
            },
        )
    }
}

/// Applies `ClientInput::OnOrderSnapshot`.
///
/// # Adapter Warrant (`cutover_proven`)
/// Setting `cutover_proven = 1` warrants that this authoritative snapshot reflects a causally
/// newer observation point than all previously delivered facts/snapshots for this order.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_client_on_order_snapshot(
    handle: *mut ordstate_client_t,
    input: *const ordstate_client_snapshot_t,
    out_buf: *mut ordstate_output_t,
    out_buf_cap: usize,
    out_elem_size: usize,
    out_arena: *mut u8,
    out_arena_cap: usize,
    out_outcome: *mut ordstate_outcome_t,
    out_diag_opt: *mut ordstate_diag_t,
) -> ordstate_status_t {
    unsafe {
        apply_client_ffi(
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
                check_struct_size::<ordstate_client_snapshot_t>(i.struct_size)?;
                Ok(ClientInput::OnOrderSnapshot {
                    target: decode_order_ref(i.target)?,
                    cl_ord_id: decode_opt_ext_id(i.cl_ord_id)?.map(ClOrdId::from_ext_id),
                    venue_order_id: decode_opt_ext_id(i.venue_order_id)?
                        .map(VenueOrderId::from_ext_id),
                    snapshot: decode_order_snapshot(&i.snapshot)?,
                    authoritative: decode_bool(i.authoritative)?,
                    cutover_proven: decode_bool(i.cutover_proven)?,
                    resolved_cancel_req_id: decode_opt_ext_id(i.resolved_cancel_req_id)?
                        .map(ClOrdId::from_ext_id),
                    resolved_replace_req_id: decode_opt_ext_id(i.resolved_replace_req_id)?
                        .map(ClOrdId::from_ext_id),
                    ts: Timestamp(i.ts),
                })
            },
        )
    }
}

/// Applies `ClientInput::AdoptOrder`.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_client_adopt_order(
    handle: *mut ordstate_client_t,
    input: *const ordstate_client_adopt_t,
    out_buf: *mut ordstate_output_t,
    out_buf_cap: usize,
    out_elem_size: usize,
    out_arena: *mut u8,
    out_arena_cap: usize,
    out_outcome: *mut ordstate_outcome_t,
    out_diag_opt: *mut ordstate_diag_t,
) -> ordstate_status_t {
    unsafe {
        apply_client_ffi(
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
                check_struct_size::<ordstate_client_adopt_t>(i.struct_size)?;
                Ok(ClientInput::AdoptOrder {
                    cl_ord_id: decode_opt_ext_id(i.cl_ord_id)?.map(ClOrdId::from_ext_id),
                    venue_order_id: decode_opt_ext_id(i.venue_order_id)?
                        .map(VenueOrderId::from_ext_id),
                    instrument_id: InstrumentId::from_ext_id(decode_req_ext_id(i.instrument_id)?),
                    snapshot: decode_order_snapshot(&i.snapshot)?,
                    user_data: UserData(i.user_data),
                    ts: Timestamp(i.ts),
                })
            },
        )
    }
}

/// Applies `ClientInput::ClientTimer`.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_client_on_timer(
    handle: *mut ordstate_client_t,
    input: *const ordstate_client_timer_t,
    out_buf: *mut ordstate_output_t,
    out_buf_cap: usize,
    out_elem_size: usize,
    out_arena: *mut u8,
    out_arena_cap: usize,
    out_outcome: *mut ordstate_outcome_t,
    out_diag_opt: *mut ordstate_diag_t,
) -> ordstate_status_t {
    unsafe {
        apply_client_ffi(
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
                check_struct_size::<ordstate_client_timer_t>(i.struct_size)?;
                Ok(ClientInput::ClientTimer {
                    key: OrderKey::from_raw(i.key).map_err(|e| map_error(&e))?,
                    deadline_rev: DeadlineRev::new(i.deadline_rev),
                    now: Timestamp(i.now),
                })
            },
        )
    }
}

/// Applies `ClientInput::ClientPurge`.
///
/// # Safety
/// All non-null pointers must be valid, properly aligned, and pairwise non-overlapping.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ordstate_client_purge(
    handle: *mut ordstate_client_t,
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
        apply_client_ffi(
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
                Ok(ClientInput::ClientPurge {
                    key: OrderKey::from_raw(i.key).map_err(|e| map_error(&e))?,
                    confirm_discard_history: decode_bool(i.confirm_discard_history)?,
                    ts: Timestamp(i.ts),
                })
            },
        )
    }
}
