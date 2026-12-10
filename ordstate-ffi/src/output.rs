//! Exact 128-byte `ordstate_output_t` wire layout (34 tags) and byte-arena encoder.

#![allow(non_camel_case_types)]

use ordstate_core::client::ClientOutput;
use ordstate_core::types::fixed::{NonZeroQty, Price, Qty};
use ordstate_core::types::ids::ExtId;
use ordstate_core::types::modifiers::{
    EventTerms, FieldUpdate, PriceSpec, ReplaceTerms, TrailOffset,
};
use ordstate_core::types::time::Timestamp;
use ordstate_core::venue::VenueOutput;

use crate::abi_types::{
    ORDSTATE_FIELD_UPDATE_CLEAR, ORDSTATE_FIELD_UPDATE_KEEP, ORDSTATE_FIELD_UPDATE_SET,
    ORDSTATE_PRICE_SPEC_PEG, ORDSTATE_PRICE_SPEC_TRAIL, ORDSTATE_TRAIL_OFFSET_ABSOLUTE,
    ORDSTATE_TRAIL_OFFSET_BPS, ordstate_event_terms_t, ordstate_field_update_price_spec_t,
    ordstate_field_update_price_t, ordstate_field_update_qty_t, ordstate_field_update_u64_t,
    ordstate_opt_price_t, ordstate_opt_qty_t, ordstate_price_spec_t, ordstate_qty_t,
    ordstate_replace_terms_t, ordstate_span_t,
};

/// Output kind: Effect (`0`).
pub const ORDSTATE_OUTPUT_KIND_EFFECT: u8 = 0;
/// Output kind: Notification (`1`).
pub const ORDSTATE_OUTPUT_KIND_NOTIFICATION: u8 = 1;
/// Output kind: Anomaly (`2`).
pub const ORDSTATE_OUTPUT_KIND_ANOMALY: u8 = 2;

/// Fixed 128-byte C ABI output record (24-byte header + 104-byte zero-padded payload).
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ordstate_output_t {
    /// Must equal `128` (`sizeof(ordstate_output_t)`).
    pub struct_size: u32,
    /// `0 = EFFECT`, `1 = NOTIFICATION`, `2 = ANOMALY`.
    pub kind: u8,
    /// Sub-kind tag discriminant within `kind`.
    pub sub_kind: u8,
    /// Projected `OrdStatus` (where applicable, else `0`).
    pub ord_status: u8,
    /// `ExecType` (where applicable, else `0`).
    pub exec_type: u8,
    /// Packed `OrderKey` (`0` if unknown).
    pub order_key: u64,
    /// Venue-specific numeric code (`0` if unused).
    pub venue_code: i32,
    /// `QueryReason`, `ReconcileReason`, or `OrdRejReason` (`0` if unused).
    pub reason_code: u8,
    /// Reserved flags (`0` in ABI `0.1`).
    pub flags: u8,
    /// Explicit zero header padding.
    pub _hdr_pad: [u8; 2],
    /// Zero-padded 104-byte payload area laid out at exact per-tag offsets.
    pub payload: [u8; 104],
}

#[allow(dead_code)]
const fn _assert_output_layout() {
    const {
        assert!(core::mem::size_of::<ordstate_output_t>() == 128);
        assert!(core::mem::align_of::<ordstate_output_t>() == 8);
    }
}

impl Default for ordstate_output_t {
    #[inline]
    fn default() -> Self {
        Self::zeroed()
    }
}

impl ordstate_output_t {
    /// Creates a zero-initialized 128-byte output record with `struct_size = 128`.
    #[inline]
    #[must_use]
    pub const fn zeroed() -> Self {
        Self {
            struct_size: 128,
            kind: 0,
            sub_kind: 0,
            ord_status: 0,
            exec_type: 0,
            order_key: 0,
            venue_code: 0,
            reason_code: 0,
            flags: 0,
            _hdr_pad: [0; 2],
            payload: [0; 104],
        }
    }

    #[inline]
    fn put_i64(&mut self, offset: usize, v: i64) {
        if let Some(dst) = self.payload.get_mut(offset..offset + 8) {
            dst.copy_from_slice(&v.to_le_bytes());
        }
    }

    #[inline]
    fn put_u64(&mut self, offset: usize, v: u64) {
        if let Some(dst) = self.payload.get_mut(offset..offset + 8) {
            dst.copy_from_slice(&v.to_le_bytes());
        }
    }

    #[inline]
    fn put_u32(&mut self, offset: usize, v: u32) {
        if let Some(dst) = self.payload.get_mut(offset..offset + 4) {
            dst.copy_from_slice(&v.to_le_bytes());
        }
    }

    #[inline]
    fn put_u8(&mut self, offset: usize, v: u8) {
        if let Some(dst) = self.payload.get_mut(offset) {
            *dst = v;
        }
    }

    #[inline]
    fn put_span(&mut self, offset: usize, s: ordstate_span_t) {
        if let Some(dst) = self.payload.get_mut(offset..offset + 4) {
            dst.copy_from_slice(&s.offset.to_le_bytes());
        }
        if let Some(dst) = self.payload.get_mut(offset + 4..offset + 8) {
            dst.copy_from_slice(&s.len.to_le_bytes());
        }
    }
}

/// Writes event-scoped identifier bytes into a caller-owned byte arena.
pub struct ArenaWriter<'a> {
    buf: &'a mut [u8],
    pos: usize,
}

impl<'a> ArenaWriter<'a> {
    /// Creates an arena writer over `buf`.
    #[inline]
    pub fn new(buf: &'a mut [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    /// Returns the total bytes written so far.
    #[inline]
    #[must_use]
    pub const fn written(&self) -> usize {
        self.pos
    }

    /// Appends `bytes` and returns its [`ordstate_span_t`], or `len = 0` for empty slices.
    #[inline]
    pub fn push_bytes(&mut self, bytes: &[u8]) -> Option<ordstate_span_t> {
        if bytes.is_empty() {
            return Some(ordstate_span_t { offset: 0, len: 0 });
        }
        let end = self.pos.checked_add(bytes.len())?;
        let dst = self.buf.get_mut(self.pos..end)?;
        dst.copy_from_slice(bytes);
        #[allow(clippy::cast_possible_truncation)]
        let span = ordstate_span_t {
            offset: self.pos as u32,
            len: bytes.len() as u32,
        };
        self.pos = end;
        Some(span)
    }

    /// Appends an [`ExtId`] into the arena.
    #[inline]
    pub fn push_ext_id(&mut self, id: &ExtId) -> Option<ordstate_span_t> {
        self.push_bytes(id.as_bytes())
    }

    /// Appends an optional [`ExtId`] (`None` -> `{0, 0}`).
    #[inline]
    pub fn push_opt_ext_id(&mut self, id: Option<&ExtId>) -> Option<ordstate_span_t> {
        match id {
            Some(v) => self.push_ext_id(v),
            None => Some(ordstate_span_t { offset: 0, len: 0 }),
        }
    }

    /// Appends a fully-initialized `#[repr(C)]` struct as raw bytes into the arena.
    ///
    /// # Safety
    /// `T` must have no uninitialized padding bytes (all padding fields must be explicit
    /// and zero-initialized).
    #[inline]
    pub unsafe fn push_struct<T: Copy>(&mut self, val: &T) -> Option<ordstate_span_t> {
        let len = core::mem::size_of::<T>();
        // SAFETY: Caller guarantees `T` has no uninitialized padding bytes.
        let bytes = unsafe { core::slice::from_raw_parts((val as *const T).cast::<u8>(), len) };
        self.push_bytes(bytes)
    }
}

/// Converts a core `PriceSpec` into its C ABI representation.
#[inline]
#[must_use]
pub fn price_spec_to_c(spec: PriceSpec) -> ordstate_price_spec_t {
    match spec {
        PriceSpec::None => ordstate_price_spec_t::default(),
        PriceSpec::Trail(t) => {
            let (trail_offset_kind, trail_bps, offset_px) = match t.offset {
                TrailOffset::Absolute(p) => (
                    ORDSTATE_TRAIL_OFFSET_ABSOLUTE,
                    0,
                    ordstate_opt_price_t {
                        mantissa: p.mantissa(),
                        scale: p.scale(),
                        is_some: 1,
                        _pad: [0; 6],
                    },
                ),
                TrailOffset::Bps(bps) => (
                    ORDSTATE_TRAIL_OFFSET_BPS,
                    bps,
                    ordstate_opt_price_t::default(),
                ),
            };
            let limit_offset_px = t
                .limit_offset
                .map_or_else(ordstate_opt_price_t::default, |p| ordstate_opt_price_t {
                    mantissa: p.mantissa(),
                    scale: p.scale(),
                    is_some: 1,
                    _pad: [0; 6],
                });
            ordstate_price_spec_t {
                kind: ORDSTATE_PRICE_SPEC_TRAIL,
                trail_offset_kind,
                peg_ref_price: 0,
                _pad0: 0,
                trail_bps,
                offset_px,
                limit_offset_px,
            }
        }
        PriceSpec::Peg(p) => ordstate_price_spec_t {
            kind: ORDSTATE_PRICE_SPEC_PEG,
            trail_offset_kind: 0,
            peg_ref_price: p.ref_price as u8,
            _pad0: 0,
            trail_bps: 0,
            offset_px: p.offset.map_or_else(ordstate_opt_price_t::default, |off| {
                ordstate_opt_price_t {
                    mantissa: off.mantissa(),
                    scale: off.scale(),
                    is_some: 1,
                    _pad: [0; 6],
                }
            }),
            limit_offset_px: ordstate_opt_price_t::default(),
        },
    }
}

#[inline]
fn opt_price_to_c(p: Option<Price>) -> ordstate_opt_price_t {
    p.map_or_else(ordstate_opt_price_t::default, |v| ordstate_opt_price_t {
        mantissa: v.mantissa(),
        scale: v.scale(),
        is_some: 1,
        _pad: [0; 6],
    })
}

#[inline]
fn opt_qty_to_c(q: Option<Qty>) -> ordstate_opt_qty_t {
    q.map_or_else(ordstate_opt_qty_t::default, |v| ordstate_opt_qty_t {
        mantissa: v.mantissa(),
        scale: v.scale(),
        is_some: 1,
        _pad: [0; 6],
    })
}

/// Converts [`EventTerms`] to [`ordstate_event_terms_t`].
#[inline]
#[must_use]
pub fn event_terms_to_c(t: EventTerms) -> ordstate_event_terms_t {
    ordstate_event_terms_t {
        struct_size: core::mem::size_of::<ordstate_event_terms_t>() as u32,
        ord_type: t.ord_type as u8,
        tif: t.tif as u8,
        is_triggered: u8::from(t.is_triggered),
        has_expire_at: u8::from(t.expire_at.is_some()),
        exec_inst: t.exec_inst.bits(),
        _pad0: 0,
        order_qty: ordstate_qty_t {
            mantissa: t.order_qty.mantissa(),
            scale: t.order_qty.scale(),
            _pad: [0; 7],
        },
        limit_px: opt_price_to_c(t.limit_px),
        stop_px: opt_price_to_c(t.stop_px),
        display_qty: opt_qty_to_c(t.display_qty),
        min_qty: opt_qty_to_c(t.min_qty),
        price_spec: price_spec_to_c(t.price_spec),
        expire_at: t.expire_at.map_or(0, Timestamp::as_nanos),
    }
}

#[inline]
fn fu_price_to_c(u: FieldUpdate<Price>) -> ordstate_field_update_price_t {
    match u {
        FieldUpdate::Keep => ordstate_field_update_price_t {
            mantissa: 0,
            scale: 0,
            mode: ORDSTATE_FIELD_UPDATE_KEEP,
            _pad: [0; 6],
        },
        FieldUpdate::Set(p) => ordstate_field_update_price_t {
            mantissa: p.mantissa(),
            scale: p.scale(),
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
fn fu_nz_qty_to_c(u: FieldUpdate<NonZeroQty>) -> ordstate_field_update_qty_t {
    match u {
        FieldUpdate::Keep => ordstate_field_update_qty_t {
            mantissa: 0,
            scale: 0,
            mode: ORDSTATE_FIELD_UPDATE_KEEP,
            _pad: [0; 6],
        },
        FieldUpdate::Set(q) => ordstate_field_update_qty_t {
            mantissa: q.mantissa(),
            scale: q.scale(),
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
fn fu_ts_to_c(u: FieldUpdate<Timestamp>) -> ordstate_field_update_u64_t {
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
fn fu_price_spec_to_c(u: FieldUpdate<PriceSpec>) -> ordstate_field_update_price_spec_t {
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

/// Converts [`ReplaceTerms`] to [`ordstate_replace_terms_t`].
#[inline]
#[must_use]
pub fn replace_terms_to_c(r: ReplaceTerms) -> ordstate_replace_terms_t {
    ordstate_replace_terms_t {
        struct_size: core::mem::size_of::<ordstate_replace_terms_t>() as u32,
        _pad0: 0,
        new_qty: ordstate_qty_t {
            mantissa: r.new_qty.mantissa(),
            scale: r.new_qty.scale(),
            _pad: [0; 7],
        },
        new_limit_px: fu_price_to_c(r.new_limit_px),
        new_stop_px: fu_price_to_c(r.new_stop_px),
        new_expire_at: fu_ts_to_c(r.new_expire_at),
        new_display_qty: fu_nz_qty_to_c(r.new_display_qty),
        new_min_qty: fu_nz_qty_to_c(r.new_min_qty),
        new_price_spec: fu_price_spec_to_c(r.new_price_spec),
    }
}

/// Encodes one [`VenueOutput`] into a 128-byte [`ordstate_output_t`] and writes its IDs into `arena`.
pub fn encode_venue_output(
    out: &VenueOutput,
    arena: &mut ArenaWriter<'_>,
) -> Option<ordstate_output_t> {
    let mut rec = ordstate_output_t::zeroed();
    match *out {
        VenueOutput::EmitExecReport {
            order_key,
            ord_status,
            exec_type,
            venue_code,
            ord_rej_reason,
            restatement_reason,
            last_qty,
            last_px,
            cum_qty,
            leaves_qty,
            avg_px,
            exec_id,
            exec_ref_id,
            cl_ord_id,
            orig_cl_ord_id,
            venue_order_id,
            event_terms,
        } => {
            rec.kind = ORDSTATE_OUTPUT_KIND_EFFECT;
            rec.sub_kind = 0;
            rec.ord_status = ord_status as u8;
            rec.exec_type = exec_type as u8;
            rec.order_key = order_key.map_or(0, |k| k.to_raw());
            rec.venue_code = venue_code;
            rec.reason_code = ord_rej_reason.map_or(0, |r| r as u8);

            let s_exec = arena.push_ext_id(exec_id.as_ext_id())?;
            let s_ref = arena.push_opt_ext_id(exec_ref_id.as_ref().map(|x| x.as_ext_id()))?;
            let s_cl = arena.push_ext_id(cl_ord_id.as_ext_id())?;
            let s_orig = arena.push_opt_ext_id(orig_cl_ord_id.as_ref().map(|x| x.as_ext_id()))?;
            let s_ven = arena.push_opt_ext_id(venue_order_id.as_ref().map(|x| x.as_ext_id()))?;
            let s_terms = match event_terms {
                Some(t) => {
                    let c_terms = event_terms_to_c(t);
                    // SAFETY: `ordstate_event_terms_t` has explicit zero-initialized padding fields.
                    unsafe { arena.push_struct(&c_terms)? }
                }
                None => ordstate_span_t { offset: 0, len: 0 },
            };

            let last_qty_scaled = last_qty
                .rescale_to_command_scale(cum_qty.scale())
                .map_or(last_qty.mantissa(), |r| r.get());
            rec.put_i64(0, last_qty_scaled);
            rec.put_i64(8, last_px.mantissa());
            rec.put_i64(16, cum_qty.mantissa());
            rec.put_i64(24, leaves_qty.mantissa());
            rec.put_i64(32, avg_px.map_or(0, |p| p.mantissa()));
            rec.put_span(40, s_exec);
            rec.put_span(48, s_ref);
            rec.put_span(56, s_cl);
            rec.put_span(64, s_orig);
            rec.put_span(72, s_ven);
            rec.put_u8(80, cum_qty.scale());
            rec.put_u8(81, last_px.scale());
            rec.put_u8(82, avg_px.map_or(0, |p| p.scale()));
            rec.put_u8(83, u8::from(avg_px.is_some()));
            rec.put_u8(84, restatement_reason.map_or(0, |r| r as u8));
            rec.put_u8(85, u8::from(restatement_reason.is_some()));
            rec.put_span(88, s_terms);
        }
        VenueOutput::EmitCancelReject {
            order_key,
            ord_status,
            venue_code,
            cl_ord_id,
            orig_cl_ord_id,
            venue_order_id,
            response_to,
            cxl_rej_reason,
        } => {
            rec.kind = ORDSTATE_OUTPUT_KIND_EFFECT;
            rec.sub_kind = 1;
            rec.ord_status = ord_status as u8;
            rec.order_key = order_key.map_or(0, |k| k.to_raw());
            rec.venue_code = venue_code;

            let s_cl = arena.push_ext_id(cl_ord_id.as_ext_id())?;
            let s_orig = arena.push_ext_id(orig_cl_ord_id.as_ext_id())?;
            let s_ven = arena.push_opt_ext_id(venue_order_id.as_ref().map(|x| x.as_ext_id()))?;

            rec.put_span(0, s_cl);
            rec.put_span(8, s_orig);
            rec.put_span(16, s_ven);
            rec.put_u8(24, response_to as u8);
            rec.put_u8(25, cxl_rej_reason as u8);
        }
        VenueOutput::ScheduleTimer {
            order_key,
            deadline_rev,
            expire_at,
        } => {
            rec.kind = ORDSTATE_OUTPUT_KIND_EFFECT;
            rec.sub_kind = 2;
            rec.order_key = order_key.to_raw();
            rec.put_u64(0, deadline_rev.get());
            rec.put_u64(8, expire_at.as_nanos());
        }
        VenueOutput::CancelTimer {
            order_key,
            deadline_rev,
        } => {
            rec.kind = ORDSTATE_OUTPUT_KIND_EFFECT;
            rec.sub_kind = 3;
            rec.order_key = order_key.to_raw();
            rec.put_u64(0, deadline_rev.get());
        }
        VenueOutput::OrderStaged { order_key } => {
            rec.kind = ORDSTATE_OUTPUT_KIND_NOTIFICATION;
            rec.sub_kind = 0;
            rec.order_key = order_key.to_raw();
        }
        VenueOutput::RequestStaged {
            order_key,
            req_cl_ord_id,
            req_kind,
        } => {
            rec.kind = ORDSTATE_OUTPUT_KIND_NOTIFICATION;
            rec.sub_kind = 1;
            rec.order_key = order_key.to_raw();
            let s_req = arena.push_ext_id(req_cl_ord_id.as_ext_id())?;
            rec.put_span(0, s_req);
            rec.put_u8(8, req_kind as u8);
        }
        VenueOutput::StopTriggered { order_key } => {
            rec.kind = ORDSTATE_OUTPUT_KIND_NOTIFICATION;
            rec.sub_kind = 2;
            rec.order_key = order_key.to_raw();
        }
        VenueOutput::ExpiryDue {
            order_key,
            deadline_rev,
        } => {
            rec.kind = ORDSTATE_OUTPUT_KIND_NOTIFICATION;
            rec.sub_kind = 3;
            rec.order_key = order_key.to_raw();
            rec.put_u64(0, deadline_rev.get());
        }
        VenueOutput::OrderImported { order_key } => {
            rec.kind = ORDSTATE_OUTPUT_KIND_NOTIFICATION;
            rec.sub_kind = 13;
            rec.order_key = order_key.to_raw();
        }
        VenueOutput::OrderPurged { order_key } => {
            rec.kind = ORDSTATE_OUTPUT_KIND_NOTIFICATION;
            rec.sub_kind = 14;
            rec.order_key = order_key.to_raw();
        }
        _ => return None,
    }
    Some(rec)
}

/// Encodes one [`ClientOutput`] into a 128-byte [`ordstate_output_t`] and writes its IDs into `arena`.
pub fn encode_client_output(
    out: &ClientOutput,
    arena: &mut ArenaWriter<'_>,
) -> Option<ordstate_output_t> {
    let mut rec = ordstate_output_t::zeroed();
    match *out {
        ClientOutput::ScheduleTimer {
            order_key,
            deadline_rev,
            expire_at,
        } => {
            rec.kind = ORDSTATE_OUTPUT_KIND_EFFECT;
            rec.sub_kind = 2;
            rec.order_key = order_key.to_raw();
            rec.put_u64(0, deadline_rev.get());
            rec.put_u64(8, expire_at.as_nanos());
        }
        ClientOutput::CancelTimer {
            order_key,
            deadline_rev,
        } => {
            rec.kind = ORDSTATE_OUTPUT_KIND_EFFECT;
            rec.sub_kind = 3;
            rec.order_key = order_key.to_raw();
            rec.put_u64(0, deadline_rev.get());
        }
        ClientOutput::SendNewOrder {
            order_key,
            cl_ord_id,
            instrument_id,
            side,
            ord_type,
            tif,
            term_price_scale,
            term_qty_scale,
            qty,
            limit_px,
            stop_px,
            expire_at,
            event_terms,
        } => {
            rec.kind = ORDSTATE_OUTPUT_KIND_EFFECT;
            rec.sub_kind = 4;
            rec.order_key = order_key.to_raw();
            let s_cl = arena.push_ext_id(cl_ord_id.as_ext_id())?;
            let s_inst = arena.push_ext_id(instrument_id.as_ext_id())?;
            let c_terms = event_terms_to_c(event_terms);
            // SAFETY: `ordstate_event_terms_t` has explicit zero-initialized padding fields.
            let s_terms = unsafe { arena.push_struct(&c_terms)? };
            let qty_scaled = qty
                .rescale_to_command_scale(term_qty_scale)
                .map_or(qty.mantissa(), |r| r.get());
            let limit_px_scaled = limit_px.map_or(0, |p| {
                p.rescale_to_command_scale(term_price_scale)
                    .map_or(p.mantissa(), |r| r.get())
            });
            let stop_px_scaled = stop_px.map_or(0, |p| {
                p.rescale_to_command_scale(term_price_scale)
                    .map_or(p.mantissa(), |r| r.get())
            });
            rec.put_i64(0, qty_scaled);
            rec.put_i64(8, limit_px_scaled);
            rec.put_i64(16, stop_px_scaled);
            rec.put_u64(24, expire_at.map_or(0, |t| t.as_nanos()));
            rec.put_span(32, s_cl);
            rec.put_span(40, s_inst);
            rec.put_u8(48, side as u8);
            rec.put_u8(49, ord_type as u8);
            rec.put_u8(50, tif as u8);
            rec.put_u8(51, term_price_scale);
            rec.put_u8(52, term_qty_scale);
            rec.put_u8(53, u8::from(limit_px.is_some()));
            rec.put_u8(54, u8::from(stop_px.is_some()));
            rec.put_u8(55, u8::from(expire_at.is_some()));
            rec.put_span(56, s_terms);
        }
        ClientOutput::SendCancelRequest {
            order_key,
            req_cl_ord_id,
            orig_cl_ord_id,
            venue_order_id,
        } => {
            rec.kind = ORDSTATE_OUTPUT_KIND_EFFECT;
            rec.sub_kind = 5;
            rec.order_key = order_key.to_raw();
            let s_req = arena.push_ext_id(req_cl_ord_id.as_ext_id())?;
            let s_orig = arena.push_ext_id(orig_cl_ord_id.as_ext_id())?;
            let s_ven = arena.push_opt_ext_id(venue_order_id.as_ref().map(|x| x.as_ext_id()))?;
            rec.put_span(0, s_req);
            rec.put_span(8, s_orig);
            rec.put_span(16, s_ven);
        }
        ClientOutput::SendReplaceRequest {
            order_key,
            req_cl_ord_id,
            orig_cl_ord_id,
            venue_order_id,
            term_price_scale,
            term_qty_scale,
            new_qty,
            replace_terms,
        } => {
            rec.kind = ORDSTATE_OUTPUT_KIND_EFFECT;
            rec.sub_kind = 6;
            rec.order_key = order_key.to_raw();
            let s_req = arena.push_ext_id(req_cl_ord_id.as_ext_id())?;
            let s_orig = arena.push_ext_id(orig_cl_ord_id.as_ext_id())?;
            let s_ven = arena.push_opt_ext_id(venue_order_id.as_ref().map(|x| x.as_ext_id()))?;
            let c_rpl = replace_terms_to_c(replace_terms);
            // SAFETY: `ordstate_replace_terms_t` has explicit zero-initialized padding fields.
            let s_terms = unsafe { arena.push_struct(&c_rpl)? };
            let new_qty_scaled = new_qty
                .rescale_to_command_scale(term_qty_scale)
                .map_or(new_qty.mantissa(), |r| r.get());
            rec.put_i64(0, new_qty_scaled);
            let set_lp = match replace_terms.new_limit_px {
                FieldUpdate::Set(p) => Some(p),
                _ => None,
            };
            let set_sp = match replace_terms.new_stop_px {
                FieldUpdate::Set(p) => Some(p),
                _ => None,
            };
            let set_exp = match replace_terms.new_expire_at {
                FieldUpdate::Set(t) => Some(t),
                _ => None,
            };
            let set_lp_scaled = set_lp.map_or(0, |p| {
                p.rescale_to_command_scale(term_price_scale)
                    .map_or(p.mantissa(), |r| r.get())
            });
            let set_sp_scaled = set_sp.map_or(0, |p| {
                p.rescale_to_command_scale(term_price_scale)
                    .map_or(p.mantissa(), |r| r.get())
            });
            rec.put_i64(8, set_lp_scaled);
            rec.put_i64(16, set_sp_scaled);
            rec.put_u64(24, set_exp.map_or(0, |t| t.as_nanos()));
            rec.put_span(32, s_req);
            rec.put_span(40, s_orig);
            rec.put_span(48, s_ven);
            rec.put_u8(56, term_price_scale);
            rec.put_u8(57, term_qty_scale);
            rec.put_u8(58, u8::from(set_lp.is_some()));
            rec.put_u8(59, u8::from(set_sp.is_some()));
            rec.put_u8(60, u8::from(set_exp.is_some()));
            rec.put_span(64, s_terms);
        }
        ClientOutput::QueryOrder { order_key, reason } => {
            rec.kind = ORDSTATE_OUTPUT_KIND_EFFECT;
            rec.sub_kind = 7;
            rec.order_key = order_key.to_raw();
            rec.reason_code = reason as u8;
        }
        ClientOutput::OrderAcked {
            order_key,
            venue_order_id,
        } => {
            rec.kind = ORDSTATE_OUTPUT_KIND_NOTIFICATION;
            rec.sub_kind = 4;
            rec.order_key = order_key.to_raw();
            let s_ven = arena.push_opt_ext_id(venue_order_id.as_ref().map(|x| x.as_ext_id()))?;
            rec.put_span(0, s_ven);
        }
        ClientOutput::ExecutionApplied {
            order_key,
            exec_id,
            qty,
            px,
        } => {
            rec.kind = ORDSTATE_OUTPUT_KIND_NOTIFICATION;
            rec.sub_kind = 5;
            rec.order_key = order_key.to_raw();
            let s_exec = arena.push_ext_id(exec_id.as_ext_id())?;
            rec.put_i64(0, qty.mantissa());
            rec.put_i64(8, px.mantissa());
            rec.put_span(16, s_exec);
            rec.put_u8(24, qty.scale());
            rec.put_u8(25, px.scale());
        }
        ClientOutput::ExecutionBusted {
            order_key,
            exec_id,
            exec_ref_id,
        } => {
            rec.kind = ORDSTATE_OUTPUT_KIND_NOTIFICATION;
            rec.sub_kind = 6;
            rec.order_key = order_key.to_raw();
            let s_exec = arena.push_ext_id(exec_id.as_ext_id())?;
            let s_ref = arena.push_ext_id(exec_ref_id.as_ext_id())?;
            rec.put_span(0, s_exec);
            rec.put_span(8, s_ref);
        }
        ClientOutput::ExecutionCorrected {
            order_key,
            exec_id,
            exec_ref_id,
            new_qty,
            new_px,
        } => {
            rec.kind = ORDSTATE_OUTPUT_KIND_NOTIFICATION;
            rec.sub_kind = 7;
            rec.order_key = order_key.to_raw();
            let s_exec = arena.push_ext_id(exec_id.as_ext_id())?;
            let s_ref = arena.push_ext_id(exec_ref_id.as_ext_id())?;
            rec.put_i64(0, new_qty.mantissa());
            rec.put_i64(8, new_px.mantissa());
            rec.put_span(16, s_exec);
            rec.put_span(24, s_ref);
            rec.put_u8(32, new_qty.scale());
            rec.put_u8(33, new_px.scale());
        }
        ClientOutput::LevelAdjusted {
            order_key,
            delta_qty,
            qty_scale,
            reported_avg_px,
        } => {
            rec.kind = ORDSTATE_OUTPUT_KIND_NOTIFICATION;
            rec.sub_kind = 8;
            rec.order_key = order_key.to_raw();
            rec.put_i64(0, delta_qty);
            rec.put_i64(8, reported_avg_px.map_or(0, |p| p.mantissa()));
            rec.put_u8(16, qty_scale);
            rec.put_u8(17, reported_avg_px.map_or(0, |p| p.scale()));
            rec.put_u8(18, u8::from(reported_avg_px.is_some()));
        }
        ClientOutput::TermsConverged {
            order_key,
            order_qty,
            limit_px,
            stop_px,
            expire_at,
        } => {
            rec.kind = ORDSTATE_OUTPUT_KIND_NOTIFICATION;
            rec.sub_kind = 9;
            rec.order_key = order_key.to_raw();
            rec.put_i64(0, order_qty.mantissa());
            rec.put_i64(8, limit_px.map_or(0, |p| p.mantissa()));
            rec.put_i64(16, stop_px.map_or(0, |p| p.mantissa()));
            rec.put_u64(24, expire_at.map_or(0, |t| t.as_nanos()));
            rec.put_u8(32, order_qty.scale());
            rec.put_u8(
                33,
                limit_px
                    .map(|p| p.scale())
                    .or_else(|| stop_px.map(|p| p.scale()))
                    .unwrap_or(0),
            );
            rec.put_u8(34, u8::from(limit_px.is_some()));
            rec.put_u8(35, u8::from(stop_px.is_some()));
            rec.put_u8(36, u8::from(expire_at.is_some()));
        }
        ClientOutput::LocalClosureReversed { order_key } => {
            rec.kind = ORDSTATE_OUTPUT_KIND_NOTIFICATION;
            rec.sub_kind = 10;
            rec.order_key = order_key.to_raw();
        }
        ClientOutput::OrderClosed {
            order_key,
            closure,
            closure_source,
        } => {
            rec.kind = ORDSTATE_OUTPUT_KIND_NOTIFICATION;
            rec.sub_kind = 11;
            rec.order_key = order_key.to_raw();
            rec.put_u8(0, closure as u8);
            rec.put_u8(1, closure_source as u8);
        }
        ClientOutput::OrderAdopted { order_key } => {
            rec.kind = ORDSTATE_OUTPUT_KIND_NOTIFICATION;
            rec.sub_kind = 12;
            rec.order_key = order_key.to_raw();
        }
        ClientOutput::OrderPurged { order_key } => {
            rec.kind = ORDSTATE_OUTPUT_KIND_NOTIFICATION;
            rec.sub_kind = 14;
            rec.order_key = order_key.to_raw();
        }
        ClientOutput::Overfill {
            order_key,
            cum_qty,
            order_qty,
        } => {
            rec.kind = ORDSTATE_OUTPUT_KIND_ANOMALY;
            rec.sub_kind = 0;
            rec.order_key = order_key.to_raw();
            rec.put_i64(0, cum_qty.mantissa());
            rec.put_i64(8, order_qty.mantissa());
            rec.put_u8(16, cum_qty.scale());
            rec.put_u8(17, order_qty.scale());
        }
        ClientOutput::Gap {
            order_key,
            missing_qty,
        } => {
            rec.kind = ORDSTATE_OUTPUT_KIND_ANOMALY;
            rec.sub_kind = 1;
            rec.order_key = order_key.to_raw();
            rec.put_i64(0, missing_qty.mantissa());
            rec.put_u8(8, missing_qty.scale());
        }
        ClientOutput::UnsupportedStatus {
            order_key,
            fix_byte,
        } => {
            rec.kind = ORDSTATE_OUTPUT_KIND_ANOMALY;
            rec.sub_kind = 2;
            rec.order_key = order_key.to_raw();
            rec.put_u8(0, fix_byte);
        }
        ClientOutput::NumericOverflow { order_key } => {
            rec.kind = ORDSTATE_OUTPUT_KIND_ANOMALY;
            rec.sub_kind = 3;
            rec.order_key = order_key.to_raw();
        }
        ClientOutput::ReconciliationRequired { order_key, reason } => {
            rec.kind = ORDSTATE_OUTPUT_KIND_ANOMALY;
            rec.sub_kind = 4;
            rec.order_key = order_key.to_raw();
            rec.reason_code = reason as u8;
        }
        ClientOutput::LateFillAfterClose { order_key, exec_id } => {
            rec.kind = ORDSTATE_OUTPUT_KIND_ANOMALY;
            rec.sub_kind = 5;
            rec.order_key = order_key.to_raw();
            let s_exec = arena.push_ext_id(exec_id.as_ext_id())?;
            rec.put_span(0, s_exec);
        }
        ClientOutput::AliasCapacityExceeded { order_key } => {
            rec.kind = ORDSTATE_OUTPUT_KIND_ANOMALY;
            rec.sub_kind = 6;
            rec.order_key = order_key.to_raw();
        }
        ClientOutput::AliasCollision {
            order_key,
            colliding_order_key,
            colliding_id,
        } => {
            rec.kind = ORDSTATE_OUTPUT_KIND_ANOMALY;
            rec.sub_kind = 7;
            rec.order_key = order_key.to_raw();
            let s_id = arena.push_ext_id(&colliding_id)?;
            rec.put_u64(0, colliding_order_key.to_raw());
            rec.put_span(8, s_id);
        }
        ClientOutput::UnknownExecInst {
            order_key,
            raw_bits,
        } => {
            rec.kind = ORDSTATE_OUTPUT_KIND_ANOMALY;
            rec.sub_kind = 8;
            rec.order_key = order_key.to_raw();
            rec.put_u32(0, raw_bits);
        }
        ClientOutput::AllOrNonePartialClosure {
            order_key,
            cum_qty,
            order_qty,
        } => {
            rec.kind = ORDSTATE_OUTPUT_KIND_ANOMALY;
            rec.sub_kind = 9;
            rec.order_key = order_key.to_raw();
            rec.put_i64(0, cum_qty.mantissa());
            rec.put_i64(8, order_qty.mantissa());
            rec.put_u8(16, cum_qty.scale());
            rec.put_u8(17, order_qty.scale());
        }
        ClientOutput::InvalidTermsForOrdType { order_key } => {
            rec.kind = ORDSTATE_OUTPUT_KIND_ANOMALY;
            rec.sub_kind = 10;
            rec.order_key = order_key.to_raw();
        }
        _ => return None,
    }
    Some(rec)
}
