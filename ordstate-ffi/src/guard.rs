//! Opaque handle wrappers, panic-poisoning guard, `struct_size` validation,
//! pointer non-overlap checks, and C-to-Rust value decoders.

#![allow(non_camel_case_types)]

use std::panic::{AssertUnwindSafe, catch_unwind};

use ordstate_core::client::OrderSnapshot;
use ordstate_core::prelude::*;

use crate::abi_types::{
    ORDSTATE_FIELD_UPDATE_CLEAR, ORDSTATE_FIELD_UPDATE_KEEP, ORDSTATE_FIELD_UPDATE_SET,
    ORDSTATE_PRICE_SPEC_NONE, ORDSTATE_PRICE_SPEC_PEG, ORDSTATE_PRICE_SPEC_TRAIL,
    ORDSTATE_TRAIL_OFFSET_ABSOLUTE, ORDSTATE_TRAIL_OFFSET_BPS, ordstate_bytes_t, ordstate_config_t,
    ordstate_diag_t, ordstate_field_update_price_spec_t, ordstate_field_update_price_t,
    ordstate_field_update_qty_t, ordstate_field_update_u64_t, ordstate_obs_boundary_t,
    ordstate_opt_price_t, ordstate_opt_qty_t, ordstate_order_ref_t, ordstate_order_snapshot_t,
    ordstate_order_view_t, ordstate_outcome_t, ordstate_price_spec_t, ordstate_price_t,
    ordstate_qty_t,
};
use crate::output::{ArenaWriter, ordstate_output_t, price_spec_to_c};
use crate::status::{
    ORDSTATE_STATUS_BUFFER_TOO_SMALL, ORDSTATE_STATUS_ID_TOO_LONG, ORDSTATE_STATUS_INVALID_ENUM,
    ORDSTATE_STATUS_INVALID_STRUCT_SIZE, ORDSTATE_STATUS_NULL_POINTER, ORDSTATE_STATUS_OK,
    ORDSTATE_STATUS_POISONED, ORDSTATE_STATUS_VALIDATION_FAILED, map_error, ordstate_status_t,
    write_diag,
};

/// Opaque C handle owning a [`VenueRegistry`] and its panic-poisoning flag.
pub struct ordstate_venue_t {
    pub(crate) inner: VenueRegistry,
    pub(crate) poisoned: bool,
}

/// Opaque C handle owning a [`ClientRegistry`] and its panic-poisoning flag.
pub struct ordstate_client_t {
    pub(crate) inner: ClientRegistry,
    pub(crate) poisoned: bool,
}

/// Validates `struct_size == sizeof(T)` (ABI `0.1` exact accepted prefix list).
#[inline]
pub fn check_struct_size<T>(actual: u32) -> Result<(), ordstate_status_t> {
    #[allow(clippy::cast_possible_truncation)]
    let expected = core::mem::size_of::<T>() as u32;
    if actual != expected {
        return Err(ORDSTATE_STATUS_INVALID_STRUCT_SIZE);
    }
    Ok(())
}

/// Zero-initializes `out_outcome` preserving `struct_size`.
#[inline]
pub fn reset_outcome(out: &mut ordstate_outcome_t) {
    let sz = out.struct_size;
    *out = ordstate_outcome_t {
        struct_size: sz,
        ..ordstate_outcome_t::default()
    };
}

/// Checks whether two half-open address ranges overlap.
#[inline]
pub fn ranges_overlap(a_ptr: usize, a_len: usize, b_ptr: usize, b_len: usize) -> bool {
    if a_len == 0 || b_len == 0 {
        return false;
    }
    let a_end = a_ptr.saturating_add(a_len);
    let b_end = b_ptr.saturating_add(b_len);
    a_ptr < b_end && b_ptr < a_end
}

/// Validates output buffer, byte arena, and outcome pointers (including zero-cap `NULL`
/// and pairwise non-overlap).
///
/// # Safety
/// Caller passes raw C pointers from FFI boundary.
pub unsafe fn validate_apply_outputs<'a>(
    out_buf: *mut ordstate_output_t,
    out_buf_cap: usize,
    out_elem_size: usize,
    out_arena: *mut u8,
    out_arena_cap: usize,
    out_outcome: *mut ordstate_outcome_t,
    out_diag_opt: *mut ordstate_diag_t,
) -> Result<
    (
        &'a mut [ordstate_output_t],
        &'a mut [u8],
        &'a mut ordstate_outcome_t,
    ),
    ordstate_status_t,
> {
    if out_outcome.is_null() {
        return Err(ORDSTATE_STATUS_NULL_POINTER);
    }
    if out_buf_cap > 0 && out_buf.is_null() {
        return Err(ORDSTATE_STATUS_NULL_POINTER);
    }
    if out_arena_cap > 0 && out_arena.is_null() {
        return Err(ORDSTATE_STATUS_NULL_POINTER);
    }
    if out_elem_size != core::mem::size_of::<ordstate_output_t>() {
        return Err(ORDSTATE_STATUS_INVALID_STRUCT_SIZE);
    }

    let buf_bytes = out_buf_cap.saturating_mul(out_elem_size);
    let outcome_bytes = core::mem::size_of::<ordstate_outcome_t>();
    let diag_bytes = if out_diag_opt.is_null() {
        0
    } else {
        core::mem::size_of::<ordstate_diag_t>()
    };

    let ranges = [
        (out_buf as usize, buf_bytes),
        (out_arena as usize, out_arena_cap),
        (out_outcome as usize, outcome_bytes),
        (out_diag_opt as usize, diag_bytes),
    ];
    for i in 0..ranges.len() {
        for j in (i + 1)..ranges.len() {
            if ranges_overlap(ranges[i].0, ranges[i].1, ranges[j].0, ranges[j].1) {
                return Err(ORDSTATE_STATUS_NULL_POINTER);
            }
        }
    }

    // SAFETY: Non-null and non-overlapping checked above; caller guarantees valid writable memory.
    let outcome_ref = unsafe { &mut *out_outcome };
    check_struct_size::<ordstate_outcome_t>(outcome_ref.struct_size)?;
    reset_outcome(outcome_ref);

    // SAFETY: When cap == 0, `slice::from_raw_parts_mut` requires a non-null dangling pointer.
    let buf_slice = if out_buf_cap == 0 {
        &mut []
    } else {
        unsafe { core::slice::from_raw_parts_mut(out_buf, out_buf_cap) }
    };
    let arena_slice = if out_arena_cap == 0 {
        &mut []
    } else {
        unsafe { core::slice::from_raw_parts_mut(out_arena, out_arena_cap) }
    };

    Ok((buf_slice, arena_slice, outcome_ref))
}

/// Wraps a mutating FFI closure with `catch_unwind` and handle poisoning.
///
/// # Safety
/// If `out_diag_opt` is non-null, it must point to a valid, writable `ordstate_diag_t`.
pub unsafe fn guard_mut<F>(
    poisoned: &mut bool,
    out_diag_opt: *mut ordstate_diag_t,
    f: F,
) -> ordstate_status_t
where
    F: FnOnce() -> Result<(), (ordstate_status_t, &'static str)>,
{
    if *poisoned {
        // SAFETY: `out_diag_opt` is validated by caller.
        unsafe { write_diag(out_diag_opt, ORDSTATE_STATUS_POISONED, "handle is poisoned") };
        return ORDSTATE_STATUS_POISONED;
    }
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(Ok(())) => ORDSTATE_STATUS_OK,
        Ok(Err((code, msg))) => {
            // SAFETY: `out_diag_opt` is validated by caller.
            unsafe { write_diag(out_diag_opt, code, msg) };
            code
        }
        Err(_) => {
            *poisoned = true;
            // SAFETY: `out_diag_opt` is validated by caller.
            unsafe {
                write_diag(
                    out_diag_opt,
                    ORDSTATE_STATUS_POISONED,
                    "internal panic poisoned handle",
                );
            }
            ORDSTATE_STATUS_POISONED
        }
    }
}

/// Decodes a C `ordstate_bytes_t` into a Rust byte slice (`len == 0` allows `NULL`).
///
/// # Safety
/// When `b.len > 0`, `b.ptr` must point to `b.len` readable bytes.
#[inline]
pub unsafe fn decode_bytes<'a>(b: ordstate_bytes_t) -> Result<&'a [u8], ordstate_status_t> {
    if b.len == 0 {
        return Ok(&[]);
    }
    if b.ptr.is_null() {
        return Err(ORDSTATE_STATUS_NULL_POINTER);
    }
    // SAFETY: Caller guarantees `b.ptr` is valid for `b.len` readable bytes.
    Ok(unsafe { core::slice::from_raw_parts(b.ptr, b.len) })
}

/// Decodes a required non-empty `ExtId` newtype from `ordstate_bytes_t`.
///
/// # Safety
/// Same as [`decode_bytes`].
#[inline]
pub unsafe fn decode_req_ext_id(b: ordstate_bytes_t) -> Result<ExtId, ordstate_status_t> {
    let s = unsafe { decode_bytes(b)? };
    if s.is_empty() {
        return Err(ORDSTATE_STATUS_VALIDATION_FAILED);
    }
    ExtId::try_from_bytes(s).map_err(|_| ORDSTATE_STATUS_ID_TOO_LONG)
}

/// Decodes an optional `ExtId` (`len == 0` => `Ok(None)`).
///
/// # Safety
/// Same as [`decode_bytes`].
#[inline]
pub unsafe fn decode_opt_ext_id(b: ordstate_bytes_t) -> Result<Option<ExtId>, ordstate_status_t> {
    let s = unsafe { decode_bytes(b)? };
    if s.is_empty() {
        return Ok(None);
    }
    ExtId::try_from_bytes(s)
        .map(Some)
        .map_err(|_| ORDSTATE_STATUS_ID_TOO_LONG)
}

/// Decodes a C `u8` boolean (`0` or `1`; any other value -> `INVALID_ENUM`).
#[inline]
pub fn decode_bool(v: u8) -> Result<bool, ordstate_status_t> {
    match v {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(ORDSTATE_STATUS_INVALID_ENUM),
    }
}

/// Decodes [`ordstate_price_t`] into [`Price`].
#[inline]
pub fn decode_price(p: ordstate_price_t) -> Result<Price, ordstate_status_t> {
    Price::try_new(p.mantissa, p.scale).map_err(|e| map_error(&e.into()))
}

/// Decodes [`ordstate_opt_price_t`] into `Option<Price>`.
#[inline]
pub fn decode_opt_price(p: ordstate_opt_price_t) -> Result<Option<Price>, ordstate_status_t> {
    if decode_bool(p.is_some)? {
        Price::try_new(p.mantissa, p.scale)
            .map(Some)
            .map_err(|e| map_error(&e.into()))
    } else {
        Ok(None)
    }
}

/// Decodes [`ordstate_qty_t`] into [`Qty`].
#[inline]
pub fn decode_qty(q: ordstate_qty_t) -> Result<Qty, ordstate_status_t> {
    Qty::try_new(q.mantissa, q.scale).map_err(|e| map_error(&e))
}

/// Decodes [`ordstate_qty_t`] into [`NonZeroQty`].
#[inline]
pub fn decode_nz_qty(q: ordstate_qty_t) -> Result<NonZeroQty, ordstate_status_t> {
    NonZeroQty::try_new(q.mantissa, q.scale).map_err(|e| map_error(&e))
}

/// Decodes [`ordstate_opt_qty_t`] into `Option<Qty>`.
#[inline]
pub fn decode_opt_qty(q: ordstate_opt_qty_t) -> Result<Option<Qty>, ordstate_status_t> {
    if decode_bool(q.is_some)? {
        Qty::try_new(q.mantissa, q.scale)
            .map(Some)
            .map_err(|e| map_error(&e))
    } else {
        Ok(None)
    }
}

/// Decodes [`ordstate_opt_qty_t`] into `Option<NonZeroQty>`.
#[inline]
pub fn decode_opt_nz_qty(q: ordstate_opt_qty_t) -> Result<Option<NonZeroQty>, ordstate_status_t> {
    if decode_bool(q.is_some)? {
        NonZeroQty::try_new(q.mantissa, q.scale)
            .map(Some)
            .map_err(|e| map_error(&e))
    } else {
        Ok(None)
    }
}

/// Decodes [`ordstate_obs_boundary_t`] into `Option<ObsBoundary>`.
#[inline]
pub fn decode_obs(b: ordstate_obs_boundary_t) -> Result<Option<ObsBoundary>, ordstate_status_t> {
    if decode_bool(b.is_some)? {
        ObsBoundary::try_new(b.epoch, b.seq)
            .map(Some)
            .map_err(|e| map_error(&e))
    } else {
        Ok(None)
    }
}

/// Decodes [`ordstate_price_spec_t`] into [`PriceSpec`].
#[inline]
pub fn decode_price_spec(s: ordstate_price_spec_t) -> Result<PriceSpec, ordstate_status_t> {
    match s.kind {
        ORDSTATE_PRICE_SPEC_NONE => Ok(PriceSpec::None),
        ORDSTATE_PRICE_SPEC_TRAIL => {
            let offset = match s.trail_offset_kind {
                ORDSTATE_TRAIL_OFFSET_ABSOLUTE => {
                    let p =
                        decode_opt_price(s.offset_px)?.ok_or(ORDSTATE_STATUS_VALIDATION_FAILED)?;
                    TrailOffset::Absolute(p)
                }
                ORDSTATE_TRAIL_OFFSET_BPS => TrailOffset::Bps(s.trail_bps),
                _ => return Err(ORDSTATE_STATUS_INVALID_ENUM),
            };
            let limit_offset = decode_opt_price(s.limit_offset_px)?;
            Ok(PriceSpec::Trail(TrailSpec {
                offset,
                limit_offset,
            }))
        }
        ORDSTATE_PRICE_SPEC_PEG => {
            let ref_price =
                PegRefPrice::from_u8(s.peg_ref_price).ok_or(ORDSTATE_STATUS_INVALID_ENUM)?;
            let offset = decode_opt_price(s.offset_px)?;
            Ok(PriceSpec::Peg(PegSpec { ref_price, offset }))
        }
        _ => Err(ORDSTATE_STATUS_INVALID_ENUM),
    }
}

/// Decodes [`ordstate_field_update_price_t`] into `FieldUpdate<Price>`.
#[inline]
pub fn decode_fu_price(
    u: ordstate_field_update_price_t,
) -> Result<FieldUpdate<Price>, ordstate_status_t> {
    match u.mode {
        ORDSTATE_FIELD_UPDATE_KEEP => Ok(FieldUpdate::Keep),
        ORDSTATE_FIELD_UPDATE_SET => Price::try_new(u.mantissa, u.scale)
            .map(FieldUpdate::Set)
            .map_err(|e| map_error(&e.into())),
        ORDSTATE_FIELD_UPDATE_CLEAR => Ok(FieldUpdate::Clear),
        _ => Err(ORDSTATE_STATUS_INVALID_ENUM),
    }
}

/// Decodes [`ordstate_field_update_qty_t`] into `FieldUpdate<Qty>`.
#[inline]
pub fn decode_fu_qty(
    u: ordstate_field_update_qty_t,
) -> Result<FieldUpdate<Qty>, ordstate_status_t> {
    match u.mode {
        ORDSTATE_FIELD_UPDATE_KEEP => Ok(FieldUpdate::Keep),
        ORDSTATE_FIELD_UPDATE_SET => Qty::try_new(u.mantissa, u.scale)
            .map(FieldUpdate::Set)
            .map_err(|e| map_error(&e)),
        ORDSTATE_FIELD_UPDATE_CLEAR => Ok(FieldUpdate::Clear),
        _ => Err(ORDSTATE_STATUS_INVALID_ENUM),
    }
}

/// Decodes [`ordstate_field_update_qty_t`] into `FieldUpdate<NonZeroQty>`.
#[inline]
pub fn decode_fu_nz_qty(
    u: ordstate_field_update_qty_t,
) -> Result<FieldUpdate<NonZeroQty>, ordstate_status_t> {
    match u.mode {
        ORDSTATE_FIELD_UPDATE_KEEP => Ok(FieldUpdate::Keep),
        ORDSTATE_FIELD_UPDATE_SET => NonZeroQty::try_new(u.mantissa, u.scale)
            .map(FieldUpdate::Set)
            .map_err(|e| map_error(&e)),
        ORDSTATE_FIELD_UPDATE_CLEAR => Ok(FieldUpdate::Clear),
        _ => Err(ORDSTATE_STATUS_INVALID_ENUM),
    }
}

/// Decodes [`ordstate_field_update_u64_t`] into `FieldUpdate<Timestamp>`.
#[inline]
pub fn decode_fu_ts(
    u: ordstate_field_update_u64_t,
) -> Result<FieldUpdate<Timestamp>, ordstate_status_t> {
    match u.mode {
        ORDSTATE_FIELD_UPDATE_KEEP => Ok(FieldUpdate::Keep),
        ORDSTATE_FIELD_UPDATE_SET => Ok(FieldUpdate::Set(Timestamp(u.value))),
        ORDSTATE_FIELD_UPDATE_CLEAR => Ok(FieldUpdate::Clear),
        _ => Err(ORDSTATE_STATUS_INVALID_ENUM),
    }
}

/// Decodes [`ordstate_field_update_price_spec_t`] into `FieldUpdate<PriceSpec>`.
#[inline]
pub fn decode_fu_price_spec(
    u: ordstate_field_update_price_spec_t,
) -> Result<FieldUpdate<PriceSpec>, ordstate_status_t> {
    match u.mode {
        ORDSTATE_FIELD_UPDATE_KEEP => Ok(FieldUpdate::Keep),
        ORDSTATE_FIELD_UPDATE_SET => decode_price_spec(u.value).map(FieldUpdate::Set),
        ORDSTATE_FIELD_UPDATE_CLEAR => Ok(FieldUpdate::Clear),
        _ => Err(ORDSTATE_STATUS_INVALID_ENUM),
    }
}

#[inline]
pub(crate) fn encode_fu_raw_price(
    u: FieldUpdate<ordstate_core::types::fixed::RawPrice>,
    scale: u8,
) -> ordstate_field_update_price_t {
    match u {
        FieldUpdate::Keep => ordstate_field_update_price_t {
            mantissa: 0,
            scale: 0,
            mode: ORDSTATE_FIELD_UPDATE_KEEP,
            _pad: [0; 6],
        },
        FieldUpdate::Set(p) => ordstate_field_update_price_t {
            mantissa: p.get(),
            scale,
            mode: ORDSTATE_FIELD_UPDATE_SET,
            _pad: [0; 6],
        },
        FieldUpdate::Clear => ordstate_field_update_price_t {
            mantissa: 0,
            scale: 0,
            mode: ORDSTATE_FIELD_UPDATE_CLEAR,
            _pad: [0; 6],
        },
    }
}

#[inline]
pub(crate) fn encode_fu_raw_qty(
    u: FieldUpdate<ordstate_core::types::fixed::RawQty>,
    scale: u8,
) -> ordstate_field_update_qty_t {
    match u {
        FieldUpdate::Keep => ordstate_field_update_qty_t {
            mantissa: 0,
            scale: 0,
            mode: ORDSTATE_FIELD_UPDATE_KEEP,
            _pad: [0; 6],
        },
        FieldUpdate::Set(q) => ordstate_field_update_qty_t {
            mantissa: q.get(),
            scale,
            mode: ORDSTATE_FIELD_UPDATE_SET,
            _pad: [0; 6],
        },
        FieldUpdate::Clear => ordstate_field_update_qty_t {
            mantissa: 0,
            scale: 0,
            mode: ORDSTATE_FIELD_UPDATE_CLEAR,
            _pad: [0; 6],
        },
    }
}

#[inline]
pub(crate) fn encode_fu_ts(u: FieldUpdate<Timestamp>) -> ordstate_field_update_u64_t {
    match u {
        FieldUpdate::Keep => ordstate_field_update_u64_t {
            value: 0,
            mode: ORDSTATE_FIELD_UPDATE_KEEP,
            _pad: [0; 7],
        },
        FieldUpdate::Set(t) => ordstate_field_update_u64_t {
            value: t.as_nanos(),
            mode: ORDSTATE_FIELD_UPDATE_SET,
            _pad: [0; 7],
        },
        FieldUpdate::Clear => ordstate_field_update_u64_t {
            value: 0,
            mode: ORDSTATE_FIELD_UPDATE_CLEAR,
            _pad: [0; 7],
        },
    }
}

#[inline]
pub(crate) fn encode_fu_price_spec(
    u: FieldUpdate<PriceSpec>,
) -> ordstate_field_update_price_spec_t {
    match u {
        FieldUpdate::Keep => ordstate_field_update_price_spec_t {
            mode: ORDSTATE_FIELD_UPDATE_KEEP,
            _pad: [0; 7],
            value: ordstate_price_spec_t::default(),
        },
        FieldUpdate::Set(s) => ordstate_field_update_price_spec_t {
            mode: ORDSTATE_FIELD_UPDATE_SET,
            _pad: [0; 7],
            value: price_spec_to_c(s),
        },
        FieldUpdate::Clear => ordstate_field_update_price_spec_t {
            mode: ORDSTATE_FIELD_UPDATE_CLEAR,
            _pad: [0; 7],
            value: ordstate_price_spec_t::default(),
        },
    }
}

/// Decodes [`ordstate_order_ref_t`] into [`OrderRef`].
///
/// # Safety
/// `r.ext_id` must satisfy [`decode_bytes`] preconditions when `r.kind` is `1` or `2`.
#[inline]
pub unsafe fn decode_order_ref(r: ordstate_order_ref_t) -> Result<OrderRef, ordstate_status_t> {
    check_struct_size::<ordstate_order_ref_t>(r.struct_size)?;
    match r.kind {
        0 => OrderKey::from_raw(r.order_key)
            .map(OrderRef::Key)
            .map_err(|e| map_error(&e)),
        1 => {
            let id = unsafe { decode_req_ext_id(r.ext_id)? };
            Ok(OrderRef::ClOrdId(ClOrdId::from_ext_id(id)))
        }
        2 => {
            let id = unsafe { decode_req_ext_id(r.ext_id)? };
            Ok(OrderRef::VenueOrderId(VenueOrderId::from_ext_id(id)))
        }
        _ => Err(ORDSTATE_STATUS_INVALID_ENUM),
    }
}

/// Decodes [`ordstate_config_t`] into [`RegistryConfig`].
pub fn decode_config(c: &ordstate_config_t) -> Result<RegistryConfig, ordstate_status_t> {
    check_struct_size::<ordstate_config_t>(c.struct_size)?;
    Ok(RegistryConfig {
        max_orders: c.max_orders,
        max_aliases: c.max_aliases,
        max_aliases_per_order: c.max_aliases_per_order,
        max_ledger_entries: c.max_ledger_entries,
        max_execs_per_order: c.max_execs_per_order,
        max_seen_reports: c.max_seen_reports,
        allow_venue_ledger_eviction: decode_bool(c.allow_venue_ledger_eviction)?,
        emit_pending_cancel_report: decode_bool(c.emit_pending_cancel_report)?,
        hash_seed: c.hash_seed,
    })
}

/// Decodes [`ordstate_order_snapshot_t`] into [`OrderSnapshot`].
pub fn decode_order_snapshot(
    s: &ordstate_order_snapshot_t,
) -> Result<OrderSnapshot, ordstate_status_t> {
    check_struct_size::<ordstate_order_snapshot_t>(s.struct_size)?;
    Ok(OrderSnapshot {
        side: Side::from_u8(s.side).ok_or(ORDSTATE_STATUS_INVALID_ENUM)?,
        ord_type: OrdType::from_u8(s.ord_type).ok_or(ORDSTATE_STATUS_INVALID_ENUM)?,
        tif: TimeInForce::from_u8(s.tif).ok_or(ORDSTATE_STATUS_INVALID_ENUM)?,
        ack: AckState::from_u8(s.ack).ok_or(ORDSTATE_STATUS_INVALID_ENUM)?,
        closure: ClosureState::from_u8(s.closure).ok_or(ORDSTATE_STATUS_INVALID_ENUM)?,
        reported_status: if decode_bool(s.has_reported_status)? {
            Some(ReportedStatus::new(s.reported_status))
        } else {
            None
        },
        order_qty: decode_nz_qty(s.order_qty)?,
        limit_px: decode_opt_price(s.limit_px)?,
        stop_px: decode_opt_price(s.stop_px)?,
        expire_at: if decode_bool(s.has_expire_at)? {
            Some(Timestamp(s.expire_at))
        } else {
            None
        },
        is_triggered: decode_bool(s.is_triggered)?,
        exec_inst: ExecInstFlags::from_bits(s.exec_inst),
        display_qty: decode_opt_nz_qty(s.display_qty)?,
        min_qty: decode_opt_nz_qty(s.min_qty)?,
        price_spec: decode_price_spec(s.price_spec)?,
        cum_qty: decode_qty(s.cum_qty)?,
        leaves_qty: decode_opt_qty(s.leaves_qty)?,
        avg_px: decode_opt_price(s.avg_px)?,
        obs_boundary: decode_obs(s.obs_boundary)?,
    })
}

/// Converts [`OrderSnapshot`] into [`ordstate_order_snapshot_t`].
#[must_use]
pub fn encode_order_snapshot(s: &OrderSnapshot) -> ordstate_order_snapshot_t {
    #[allow(clippy::cast_possible_truncation)]
    let sz = core::mem::size_of::<ordstate_order_snapshot_t>() as u32;
    ordstate_order_snapshot_t {
        struct_size: sz,
        _pad0: 0,
        obs_boundary: match s.obs_boundary {
            Some(b) => ordstate_obs_boundary_t {
                epoch: b.epoch(),
                seq: b.seq().get(),
                is_some: 1,
                _pad: [0; 7],
            },
            None => ordstate_obs_boundary_t::default(),
        },
        side: s.side as u8,
        ord_type: s.ord_type as u8,
        tif: s.tif as u8,
        ack: s.ack as u8,
        closure: s.closure as u8,
        reported_status: s.reported_status.map_or(0, ReportedStatus::fix_byte),
        has_reported_status: u8::from(s.reported_status.is_some()),
        has_expire_at: u8::from(s.expire_at.is_some()),
        order_qty: ordstate_qty_t {
            mantissa: s.order_qty.mantissa(),
            scale: s.order_qty.scale(),
            _pad: [0; 7],
        },
        limit_px: encode_opt_price(s.limit_px),
        stop_px: encode_opt_price(s.stop_px),
        expire_at: s.expire_at.map_or(0, Timestamp::as_nanos),
        cum_qty: ordstate_qty_t {
            mantissa: s.cum_qty.mantissa(),
            scale: s.cum_qty.scale(),
            _pad: [0; 7],
        },
        leaves_qty: encode_opt_qty(s.leaves_qty),
        avg_px: encode_opt_price(s.avg_px),
        is_triggered: u8::from(s.is_triggered),
        _pad1: [0; 3],
        exec_inst: s.exec_inst.bits(),
        display_qty: encode_opt_qty(s.display_qty.map(NonZeroQty::as_qty)),
        min_qty: encode_opt_qty(s.min_qty.map(NonZeroQty::as_qty)),
        price_spec: price_spec_to_c(s.price_spec),
    }
}

/// Converts [`OrderView`] into [`ordstate_order_view_t`].
#[must_use]
pub fn encode_order_view(v: &OrderView) -> ordstate_order_view_t {
    #[allow(clippy::cast_possible_truncation)]
    let sz = core::mem::size_of::<ordstate_order_view_t>() as u32;
    ordstate_order_view_t {
        struct_size: sz,
        _pad0: 0,
        order_key: v.order_key.to_raw(),
        ord_status: v.ord_status as u8,
        ack: v.ack as u8,
        closure: v.closure as u8,
        closure_source: ClosureSource::to_abi_u8(v.closure_source),
        side: v.side as u8,
        ord_type: v.ord_type as u8,
        tif: v.tif as u8,
        is_triggered: u8::from(v.is_triggered),
        needs_reconciliation: u8::from(v.needs_reconciliation),
        history_incomplete: u8::from(v.history_incomplete),
        has_pending_cancel: u8::from(v.has_pending_cancel),
        has_pending_replace: u8::from(v.has_pending_replace),
        term_price_scale: v.term_price_scale,
        term_qty_scale: v.term_qty_scale,
        accepted_price_scale: v.accepted_price_scale,
        accepted_qty_scale: v.accepted_qty_scale,
        acct_price_scale: v.acct_price_scale,
        acct_qty_scale: v.acct_qty_scale,
        has_expire_at: u8::from(v.expire_at.is_some()),
        _pad1: [0; 5],
        order_qty: encode_qty(v.order_qty),
        limit_px: encode_opt_price(v.limit_px),
        stop_px: encode_opt_price(v.stop_px),
        cum_executed: encode_qty(v.cum_executed),
        cum_accounted: encode_qty(v.cum_accounted),
        cum_reported: encode_qty(v.cum_reported),
        leaves_qty: encode_qty(v.leaves_qty),
        avg_px: encode_opt_price(v.avg_px),
        expire_at: v.expire_at.map_or(0, Timestamp::as_nanos),
        deadline_rev: v.deadline_rev.get(),
        ledger_remaining_share: v.ledger_remaining_share,
        seen_reports_remaining: v.seen_reports_remaining,
        user_data: v.user_data.get(),
        exec_inst: v.exec_inst.bits(),
        _pad2: 0,
        display_qty: encode_opt_qty(v.display_qty),
        min_qty: encode_opt_qty(v.min_qty),
        price_spec: price_spec_to_c(v.price_spec),
        last_restate_rev: v.last_restate_rev,
    }
}

#[inline]
pub(crate) fn encode_qty(q: Qty) -> ordstate_qty_t {
    ordstate_qty_t {
        mantissa: q.mantissa(),
        scale: q.scale(),
        _pad: [0; 7],
    }
}

#[inline]
pub(crate) fn encode_opt_qty(q: Option<Qty>) -> ordstate_opt_qty_t {
    match q {
        Some(v) => ordstate_opt_qty_t {
            mantissa: v.mantissa(),
            scale: v.scale(),
            is_some: 1,
            _pad: [0; 6],
        },
        None => ordstate_opt_qty_t::default(),
    }
}

#[inline]
pub(crate) fn encode_opt_price(p: Option<Price>) -> ordstate_opt_price_t {
    match p {
        Some(v) => ordstate_opt_price_t {
            mantissa: v.mantissa(),
            scale: v.scale(),
            is_some: 1,
            _pad: [0; 6],
        },
        None => ordstate_opt_price_t::default(),
    }
}

/// Writes `ApplyResult` and encoded outputs into C caller buffers, performing
/// atomic dual preflight (`outputs_required` and `arena_required`) before writing.
pub fn write_ffi_outputs<T: Copy>(
    res: ApplyResult,
    staged: &[Option<T>],
    arena_bytes_fn: impl Fn(&T) -> usize,
    encode_fn: impl Fn(&T, &mut ArenaWriter<'_>) -> Option<ordstate_output_t>,
    out_buf: &mut [ordstate_output_t],
    out_arena: &mut [u8],
    out_outcome: &mut ordstate_outcome_t,
) -> Result<(), ordstate_status_t> {
    let n = res.outputs_written;
    let mut arena_req = 0usize;
    for item in staged.iter().take(n).flatten() {
        arena_req = arena_req.saturating_add(arena_bytes_fn(item));
    }

    if out_buf.len() < n || out_arena.len() < arena_req {
        #[allow(clippy::cast_possible_truncation)]
        {
            out_outcome.outputs_required = n as u32;
            out_outcome.arena_required = arena_req as u32;
        }
        return Err(ORDSTATE_STATUS_BUFFER_TOO_SMALL);
    }

    let mut arena = ArenaWriter::new(out_arena);
    for (i, item) in staged.iter().take(n).flatten().enumerate() {
        let Some(rec) = encode_fn(item, &mut arena) else {
            return Err(ORDSTATE_STATUS_BUFFER_TOO_SMALL);
        };
        if let Some(dst) = out_buf.get_mut(i) {
            *dst = rec;
        }
    }

    let (kind, reason) = match res.outcome {
        Outcome::Applied => (0u8, 0u8),
        Outcome::Ignored(r) => (1u8, r as u8),
        Outcome::Uncertain(r) => (2u8, r as u8),
        _ => (0u8, 0u8),
    };

    out_outcome.kind = kind;
    out_outcome.reason = reason;
    out_outcome.order_key = res.key.map_or(0, OrderKey::to_raw);
    #[allow(clippy::cast_possible_truncation)]
    {
        out_outcome.outputs_written = n as u32;
        out_outcome.outputs_required = n as u32;
        out_outcome.arena_written = arena.written() as u32;
        out_outcome.arena_required = arena_req as u32;
    }

    Ok(())
}

/// Copies a byte slice into a caller-provided `(out_buf, cap, out_len)` triple.
///
/// # Safety
/// `out_len` must be valid; `out_buf` must be valid for `cap` bytes when `cap > 0`.
pub unsafe fn copy_bytes_out(
    src: &[u8],
    out_buf: *mut u8,
    cap: usize,
    out_len: *mut usize,
) -> Result<(), ordstate_status_t> {
    if out_len.is_null() {
        return Err(ORDSTATE_STATUS_NULL_POINTER);
    }
    if cap > 0 && out_buf.is_null() {
        return Err(ORDSTATE_STATUS_NULL_POINTER);
    }
    // SAFETY: Non-null checked above.
    unsafe { *out_len = src.len() };
    if cap < src.len() {
        return Err(ORDSTATE_STATUS_BUFFER_TOO_SMALL);
    }
    if !src.is_empty() {
        // SAFETY: `cap >= src.len() > 0` and `out_buf` is non-null.
        let dst = unsafe { core::slice::from_raw_parts_mut(out_buf, src.len()) };
        dst.copy_from_slice(src);
    }
    Ok(())
}
