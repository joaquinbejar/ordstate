//! Normative `#[repr(C)]` ABI types, input structs (38), snapshot structs, and `OrderView`.

#![allow(non_camel_case_types)]

use core::ffi::c_char;

// Only 64-bit targets (LP64 and LLP64) are supported.
#[allow(dead_code)]
const fn _assert_64bit_target() {
    const {
        assert!(core::mem::size_of::<usize>() == 8);
    }
}

/// Maximum outputs emitted by any single `apply` call.
pub const ORDSTATE_MAX_OUTPUTS_PER_CALL: u32 = 8;

/// Maximum byte-arena bytes written by any single `apply` call.
pub const ORDSTATE_MAX_ARENA_BYTES_PER_CALL: u32 = 1024;

/// Maximum byte length of a canonical binary input-log replay record.
pub const ORDSTATE_MAX_RECORD_BYTES: u32 = 1024;

/// Caller-owned input byte slice (`len == 0` means absent/none; `ptr` may be `NULL` when `len == 0`).
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ordstate_bytes_t {
    /// Pointer to `len` readable bytes (may be `NULL` iff `len == 0`).
    pub ptr: *const u8,
    /// Byte length.
    pub len: usize,
}

/// Output byte-arena slice (`len == 0` means absent/none).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ordstate_span_t {
    /// Byte offset into caller-owned `out_arena`.
    pub offset: u32,
    /// Byte length (`0` = absent).
    pub len: u32,
}

/// Signed fixed-point price (`mantissa * 10^-scale`, `scale <= 12`).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ordstate_price_t {
    /// Signed mantissa (negative/zero valid for package combos).
    pub mantissa: i64,
    /// Decimal scale (`0..=12`).
    pub scale: u8,
    /// Explicit zero padding.
    pub _pad: [u8; 7],
}

/// Optional fixed-point price (`is_some == 0` => absent, `1` => present).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ordstate_opt_price_t {
    /// Signed mantissa.
    pub mantissa: i64,
    /// Decimal scale (`0..=12`).
    pub scale: u8,
    /// `0` = None, `1` = Some.
    pub is_some: u8,
    /// Explicit zero padding.
    pub _pad: [u8; 6],
}

/// Non-negative fixed-point quantity (`scale <= 12`).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ordstate_qty_t {
    /// Non-negative mantissa.
    pub mantissa: i64,
    /// Decimal scale (`0..=12`).
    pub scale: u8,
    /// Explicit zero padding.
    pub _pad: [u8; 7],
}

/// Optional fixed-point quantity (`is_some == 0` => absent, `1` => present).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ordstate_opt_qty_t {
    /// Non-negative mantissa.
    pub mantissa: i64,
    /// Decimal scale (`0..=12`).
    pub scale: u8,
    /// `0` = None, `1` = Some.
    pub is_some: u8,
    /// Explicit zero padding.
    pub _pad: [u8; 6],
}

/// Tri-state field update mode: preserve current live value.
pub const ORDSTATE_FIELD_UPDATE_KEEP: u8 = 0;
/// Tri-state field update mode: set/overwrite field with supplied value.
pub const ORDSTATE_FIELD_UPDATE_SET: u8 = 1;
/// Tri-state field update mode: clear optional field to absent.
pub const ORDSTATE_FIELD_UPDATE_CLEAR: u8 = 2;

/// `ExecInstFlags` bit: Participate-don't-initiate / post-only (`1 << 0`).
pub const ORDSTATE_EXEC_INST_POST_ONLY: u32 = 1 << 0;
/// `ExecInstFlags` bit: All-or-none (`1 << 1`).
pub const ORDSTATE_EXEC_INST_ALL_OR_NONE: u32 = 1 << 1;

/// `ordstate_price_spec_t::kind`: no trailing or peg specification.
pub const ORDSTATE_PRICE_SPEC_NONE: u8 = 0;
/// `ordstate_price_spec_t::kind`: trailing stop specification.
pub const ORDSTATE_PRICE_SPEC_TRAIL: u8 = 1;
/// `ordstate_price_spec_t::kind`: pegged order specification.
pub const ORDSTATE_PRICE_SPEC_PEG: u8 = 2;

/// `ordstate_price_spec_t::trail_offset_kind`: absolute price offset.
pub const ORDSTATE_TRAIL_OFFSET_ABSOLUTE: u8 = 0;
/// `ordstate_price_spec_t::trail_offset_kind`: basis-point offset (`1..=9999`).
pub const ORDSTATE_TRAIL_OFFSET_BPS: u8 = 1;

/// Trailing or pegged price specification (`40` bytes, 8-byte aligned).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ordstate_price_spec_t {
    /// `0 = NONE`, `1 = TRAIL`, `2 = PEG`.
    pub kind: u8,
    /// When `kind == 1`: `0 = ABSOLUTE`, `1 = BPS`.
    pub trail_offset_kind: u8,
    /// When `kind == 2`: `PegRefPrice` (`0 = Primary`, `1 = Market`, `2 = Midpoint`, `3 = Last`).
    pub peg_ref_price: u8,
    /// Explicit zero padding.
    pub _pad0: u8,
    /// When `kind == 1 && trail_offset_kind == 1`: basis points (`1..=9999`).
    pub trail_bps: u32,
    /// When `TRAIL/ABSOLUTE`: positive trail offset. When `PEG`: optional signed offset.
    pub offset_px: ordstate_opt_price_t,
    /// When `TRAIL` on `TrailingStopLimit`: signed limit offset from trigger price.
    pub limit_offset_px: ordstate_opt_price_t,
}

/// Tri-state update for an optional `Price` field (`16` bytes, 8-byte aligned).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ordstate_field_update_price_t {
    /// Signed mantissa (valid when `mode == 1`).
    pub mantissa: i64,
    /// Decimal scale (`0..=12`, valid when `mode == 1`).
    pub scale: u8,
    /// `0 = KEEP`, `1 = SET`, `2 = CLEAR`.
    pub mode: u8,
    /// Explicit zero padding.
    pub _pad: [u8; 6],
}

/// Tri-state update for an optional `Qty` field (`16` bytes, 8-byte aligned).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ordstate_field_update_qty_t {
    /// Non-negative mantissa (valid when `mode == 1`).
    pub mantissa: i64,
    /// Decimal scale (`0..=12`, valid when `mode == 1`).
    pub scale: u8,
    /// `0 = KEEP`, `1 = SET`, `2 = CLEAR`.
    pub mode: u8,
    /// Explicit zero padding.
    pub _pad: [u8; 6],
}

/// Tri-state update for an optional `u64` timestamp field (`16` bytes, 8-byte aligned).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ordstate_field_update_u64_t {
    /// Timestamp value in UTC nanoseconds (valid when `mode == 1`).
    pub value: u64,
    /// `0 = KEEP`, `1 = SET`, `2 = CLEAR`.
    pub mode: u8,
    /// Explicit zero padding.
    pub _pad: [u8; 7],
}

/// Tri-state update for `ordstate_price_spec_t` (`48` bytes, 8-byte aligned).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ordstate_field_update_price_spec_t {
    /// `0 = KEEP`, `1 = SET`, `2 = CLEAR`.
    pub mode: u8,
    /// Explicit zero padding.
    pub _pad: [u8; 7],
    /// Price specification (valid when `mode == 1`).
    pub value: ordstate_price_spec_t,
}

/// Immutable event-scoped order terms written to `out_arena` (`144` bytes, decode via `memcpy`).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ordstate_event_terms_t {
    /// Structure size in bytes (`sizeof(ordstate_event_terms_t)` == 144).
    pub struct_size: u32,
    /// `OrdType` (`0..=6`).
    pub ord_type: u8,
    /// `TimeInForce` (`0..=6`).
    pub tif: u8,
    /// `1` if stop/trailing-stop triggered, `0` otherwise.
    pub is_triggered: u8,
    /// `1` if `expire_at` is set, `0` otherwise.
    pub has_expire_at: u8,
    /// `ExecInstFlags` raw bitmask.
    pub exec_inst: u32,
    /// Explicit zero padding for 8-byte alignment.
    pub _pad0: u32,
    /// Active order quantity at the moment of the event.
    pub order_qty: ordstate_qty_t,
    /// Active limit price (or cap/floor for `Pegged`, activated limit for `TrailingStopLimit`).
    pub limit_px: ordstate_opt_price_t,
    /// Active stop price (initial, restated, or locked at trigger).
    pub stop_px: ordstate_opt_price_t,
    /// Optional iceberg display quantity (`MaxFloor`).
    pub display_qty: ordstate_opt_qty_t,
    /// Optional minimum execution quantity (`MinQty`).
    pub min_qty: ordstate_opt_qty_t,
    /// Trailing or pegged price specification.
    pub price_spec: ordstate_price_spec_t,
    /// Optional effective expiration timestamp (UTC nanoseconds, valid when `has_expire_at == 1`).
    pub expire_at: u64,
}

/// Immutable tri-state replace intent written to `out_arena` for `SendReplaceRequest`
/// (`152` bytes, decode via `memcpy`).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ordstate_replace_terms_t {
    /// Structure size in bytes (`sizeof(ordstate_replace_terms_t)` == 152).
    pub struct_size: u32,
    /// Explicit zero padding for 8-byte alignment.
    pub _pad0: u32,
    /// Requested new order quantity.
    pub new_qty: ordstate_qty_t,
    /// Tri-state update for limit price.
    pub new_limit_px: ordstate_field_update_price_t,
    /// Tri-state update for stop price.
    pub new_stop_px: ordstate_field_update_price_t,
    /// Tri-state update for expiration timestamp.
    pub new_expire_at: ordstate_field_update_u64_t,
    /// Tri-state update for iceberg display quantity.
    pub new_display_qty: ordstate_field_update_qty_t,
    /// Tri-state update for minimum execution quantity.
    pub new_min_qty: ordstate_field_update_qty_t,
    /// Tri-state update for trailing/pegged price specification.
    pub new_price_spec: ordstate_field_update_price_spec_t,
}

#[allow(dead_code)]
const fn _assert_v10_arena_block_sizes() {
    const {
        assert!(core::mem::size_of::<ordstate_price_spec_t>() == 40);
        assert!(core::mem::size_of::<ordstate_event_terms_t>() == 144);
        assert!(core::mem::size_of::<ordstate_replace_terms_t>() == 152);
    }
}

/// Optional causal observation boundary (`is_some == 1` requires `seq > 0`).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ordstate_obs_boundary_t {
    /// Session/feed epoch.
    pub epoch: u64,
    /// Monotonic non-zero sequence number within `epoch`.
    pub seq: u64,
    /// `0` = None, `1` = Some.
    pub is_some: u8,
    /// Explicit zero padding.
    pub _pad: [u8; 7],
}

/// Target order reference (`kind`: `0 = OrderKey`, `1 = ClOrdId`, `2 = VenueOrderId`).
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ordstate_order_ref_t {
    /// Must equal `sizeof(ordstate_order_ref_t)`.
    pub struct_size: u32,
    /// `0 = KEY`, `1 = CL_ORD_ID`, `2 = VENUE_ORDER_ID`.
    pub kind: u8,
    /// Explicit zero padding.
    pub _pad: [u8; 3],
    /// Packed `OrderKey` when `kind == 0`.
    pub order_key: u64,
    /// External ID bytes when `kind == 1` or `2`.
    pub ext_id: ordstate_bytes_t,
}

/// Registry creation configuration.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ordstate_config_t {
    /// Must equal `sizeof(ordstate_config_t)`.
    pub struct_size: u32,
    /// Maximum concurrent live orders (`>= 1`).
    pub max_orders: u32,
    /// Maximum aliases per namespace (`>= max_orders * 4`).
    pub max_aliases: u32,
    /// Retired aliases retained per order (`>= 4`).
    pub max_aliases_per_order: u32,
    /// Book-wide active execution ledger capacity.
    pub max_ledger_entries: u32,
    /// Per-order active execution ledger capacity.
    pub max_execs_per_order: u32,
    /// Book-wide seen-report fingerprint capacity.
    pub max_seen_reports: u32,
    /// Venue only: `0` (default) rejects on ledger exhaustion; `1` opts into eviction.
    pub allow_venue_ledger_eviction: u8,
    /// Venue only: `1` also emits `EmitExecReport(PendingCancel)` on cancel request.
    pub emit_pending_cancel_report: u8,
    /// Reserved zero bytes.
    pub _reserved: [u8; 6],
    /// Caller-supplied 128-bit hash seed.
    pub hash_seed: [u8; 16],
}

/// Optional per-call diagnostic output struct.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ordstate_diag_t {
    /// Must equal `sizeof(ordstate_diag_t)`.
    pub struct_size: u32,
    /// Status code matching the function return value.
    pub code: u32,
    /// Byte length of `msg` (excluding NUL terminator).
    pub msg_len: u32,
    /// NUL-terminated UTF-8 diagnostic message.
    pub msg: [c_char; 128],
}

/// Structured outcome written by every `apply` and `replay_record` call.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ordstate_outcome_t {
    /// Must equal `sizeof(ordstate_outcome_t)`.
    pub struct_size: u32,
    /// `0 = APPLIED`, `1 = IGNORED`, `2 = UNCERTAIN`.
    pub kind: u8,
    /// `IgnoreReason` or `UncertainReason` discriminant (`0` when `APPLIED`).
    pub reason: u8,
    /// Reserved zero bytes.
    pub _reserved: [u8; 2],
    /// Resolved `OrderKey`, or `0` if unknown.
    pub order_key: u64,
    /// Number of outputs written into `out_buf`.
    pub outputs_written: u32,
    /// Minimum outputs required (set on `BUFFER_TOO_SMALL` and `OK`).
    pub outputs_required: u32,
    /// Number of bytes written into `out_arena`.
    pub arena_written: u32,
    /// Minimum arena bytes required (set on `BUFFER_TOO_SMALL` and `OK`).
    pub arena_required: u32,
}

/// Read-only view of an order's current state.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ordstate_order_view_t {
    /// Must equal `sizeof(ordstate_order_view_t)`.
    pub struct_size: u32,
    /// Explicit padding before 8-byte `order_key`.
    pub _pad0: u32,
    /// Packed `OrderKey`.
    pub order_key: u64,
    /// Projected `OrdStatus` (`0..=8`).
    pub ord_status: u8,
    /// `AckState` (`0..=1`).
    pub ack: u8,
    /// `ClosureState` (`0..=3`).
    pub closure: u8,
    /// `ClosureSource` (`0 = None`, `1 = VenueFact`, `2 = LocalInference`).
    pub closure_source: u8,
    /// `Side` (`0..=1`).
    pub side: u8,
    /// `OrdType` (`0..=6`).
    pub ord_type: u8,
    /// `TimeInForce` (`0..=6`).
    pub tif: u8,
    /// `1` if stop triggered, `0` otherwise.
    pub is_triggered: u8,
    /// `1` if reconciliation required.
    pub needs_reconciliation: u8,
    /// `1` if execution history is incomplete.
    pub history_incomplete: u8,
    /// `1` if a pending cancel is in flight.
    pub has_pending_cancel: u8,
    /// `1` if a pending replace is in flight.
    pub has_pending_replace: u8,
    /// Immutable command price scale.
    pub term_price_scale: u8,
    /// Immutable command quantity scale.
    pub term_qty_scale: u8,
    /// Accepted broker term price scale.
    pub accepted_price_scale: u8,
    /// Accepted broker term quantity scale.
    pub accepted_qty_scale: u8,
    /// Accounting price scale.
    pub acct_price_scale: u8,
    /// Accounting quantity scale.
    pub acct_qty_scale: u8,
    /// `1` if `expire_at` is set.
    pub has_expire_at: u8,
    /// Explicit zero padding.
    pub _pad1: [u8; 5],
    /// Active order quantity.
    pub order_qty: ordstate_qty_t,
    /// Active limit price.
    pub limit_px: ordstate_opt_price_t,
    /// Active stop price.
    pub stop_px: ordstate_opt_price_t,
    /// Cumulative executed quantity.
    pub cum_executed: ordstate_qty_t,
    /// Downstream-accounted cumulative quantity.
    pub cum_accounted: ordstate_qty_t,
    /// Latest venue-reported cumulative quantity.
    pub cum_reported: ordstate_qty_t,
    /// Effective leaves quantity.
    pub leaves_qty: ordstate_qty_t,
    /// Average fill price (computed on demand).
    pub avg_px: ordstate_opt_price_t,
    /// Expiration timestamp (UTC nanoseconds, valid when `has_expire_at == 1`).
    pub expire_at: u64,
    /// Current timer deadline revision.
    pub deadline_rev: u64,
    /// Remaining ledger slots usable by this order.
    pub ledger_remaining_share: u32,
    /// Remaining free slots in the book-wide seen-report pool.
    pub seen_reports_remaining: u32,
    /// Opaque caller metadata.
    pub user_data: u64,
    /// `ExecInstFlags` raw bitmask.
    pub exec_inst: u32,
    /// Explicit zero padding.
    pub _pad2: u32,
    /// Optional iceberg display quantity (`MaxFloor`).
    pub display_qty: ordstate_opt_qty_t,
    /// Optional minimum execution quantity (`MinQty`).
    pub min_qty: ordstate_opt_qty_t,
    /// Trailing or pegged price specification.
    pub price_spec: ordstate_price_spec_t,
    /// Monotonic `EngineRestate` revision counter (`0` if never restated).
    pub last_restate_rev: u64,
}

/// Client order snapshot used by `ordstate_client_on_order_snapshot`,
/// `ordstate_client_adopt_order`, and `ordstate_client_export_order`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ordstate_order_snapshot_t {
    /// Must equal `sizeof(ordstate_order_snapshot_t)`.
    pub struct_size: u32,
    /// Explicit padding.
    pub _pad0: u32,
    /// Causal observation boundary.
    pub obs_boundary: ordstate_obs_boundary_t,
    /// `Side`.
    pub side: u8,
    /// `OrdType`.
    pub ord_type: u8,
    /// `TimeInForce`.
    pub tif: u8,
    /// `AckState`.
    pub ack: u8,
    /// `ClosureState`.
    pub closure: u8,
    /// Raw FIX tag 39 status byte (`0` if absent).
    pub reported_status: u8,
    /// `1` if `reported_status` is set.
    pub has_reported_status: u8,
    /// `1` if `expire_at` is set.
    pub has_expire_at: u8,
    /// Order quantity.
    pub order_qty: ordstate_qty_t,
    /// Optional limit price.
    pub limit_px: ordstate_opt_price_t,
    /// Optional stop price.
    pub stop_px: ordstate_opt_price_t,
    /// Expiration timestamp (UTC nanoseconds).
    pub expire_at: u64,
    /// Cumulative executed quantity.
    pub cum_qty: ordstate_qty_t,
    /// Optional leaves quantity.
    pub leaves_qty: ordstate_opt_qty_t,
    /// Optional average fill price.
    pub avg_px: ordstate_opt_price_t,
    /// `1` if stop/trailing-stop triggered.
    pub is_triggered: u8,
    /// Explicit zero padding.
    pub _pad1: [u8; 3],
    /// `ExecInstFlags` raw bitmask.
    pub exec_inst: u32,
    /// Optional iceberg display quantity (`MaxFloor`).
    pub display_qty: ordstate_opt_qty_t,
    /// Optional minimum execution quantity (`MinQty`).
    pub min_qty: ordstate_opt_qty_t,
    /// Trailing or pegged price specification.
    pub price_spec: ordstate_price_spec_t,
}

/// Venue per-order snapshot **input** for `ordstate_venue_import_order` (caller-owned `ordstate_bytes_t`).
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ordstate_venue_snapshot_t {
    /// Must equal `sizeof(ordstate_venue_snapshot_t)`.
    pub struct_size: u32,
    /// Explicit padding.
    pub _pad0: u32,
    /// Active `ClOrdId`.
    pub cl_ord_id: ordstate_bytes_t,
    /// Active `VenueOrderId` (`len == 0` if none).
    pub venue_order_id: ordstate_bytes_t,
    /// Instrument ID.
    pub instrument_id: ordstate_bytes_t,
    /// `AckState`.
    pub ack: u8,
    /// `ClosureState`.
    pub closure: u8,
    /// `Side`.
    pub side: u8,
    /// `OrdType`.
    pub ord_type: u8,
    /// `TimeInForce`.
    pub tif: u8,
    /// `1` if stop triggered.
    pub is_triggered: u8,
    /// Immutable command price scale.
    pub term_price_scale: u8,
    /// Immutable command quantity scale.
    pub term_qty_scale: u8,
    /// Active order quantity.
    pub order_qty: ordstate_qty_t,
    /// Optional limit price.
    pub limit_px: ordstate_opt_price_t,
    /// Optional stop price.
    pub stop_px: ordstate_opt_price_t,
    /// Cumulative executed quantity.
    pub cum_executed: ordstate_qty_t,
    /// Low 64 bits of exact `i128` notional.
    pub notional_lo: u64,
    /// High 64 bits of exact `i128` notional (two's complement).
    pub notional_hi: i64,
    /// Expiration timestamp.
    pub expire_at: u64,
    /// `1` if `expire_at` is set.
    pub has_expire_at: u8,
    /// `1` if `pending_replace_expire_at` is set.
    pub has_pending_replace_expire_at: u8,
    /// Explicit padding.
    pub _pad1: [u8; 6],
    /// Current timer deadline revision.
    pub deadline_rev: u64,
    /// Opaque caller metadata.
    pub user_data: u64,
    /// Pending cancel `ClOrdId` (`len == 0` if none).
    pub pending_cancel_id: ordstate_bytes_t,
    /// Pending replace `ClOrdId` (`len == 0` if none).
    pub pending_replace_id: ordstate_bytes_t,
    /// Pending replace requested quantity.
    pub pending_replace_qty: ordstate_opt_qty_t,
    /// Pending replace tri-state limit price update.
    pub pending_replace_limit_px: ordstate_field_update_price_t,
    /// Pending replace tri-state stop price update.
    pub pending_replace_stop_px: ordstate_field_update_price_t,
    /// Pending replace tri-state expiration timestamp update.
    pub pending_replace_expire_at: ordstate_field_update_u64_t,
    /// Pending replace tri-state display quantity update.
    pub pending_replace_display_qty: ordstate_field_update_qty_t,
    /// Pending replace tri-state min quantity update.
    pub pending_replace_min_qty: ordstate_field_update_qty_t,
    /// Pending replace tri-state price specification update.
    pub pending_replace_price_spec: ordstate_field_update_price_spec_t,
    /// `ExecInstFlags` raw bitmask.
    pub exec_inst: u32,
    /// Explicit zero padding.
    pub _pad2: u32,
    /// Optional iceberg display quantity (`MaxFloor`).
    pub display_qty: ordstate_opt_qty_t,
    /// Optional minimum execution quantity (`MinQty`).
    pub min_qty: ordstate_opt_qty_t,
    /// Trailing or pegged price specification.
    pub price_spec: ordstate_price_spec_t,
    /// Monotonic `EngineRestate` revision counter.
    pub last_restate_rev: u64,
}

/// Venue per-order snapshot **output** for `ordstate_venue_export_order` (arena-backed `ordstate_span_t`).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ordstate_venue_snapshot_out_t {
    /// Must equal `sizeof(ordstate_venue_snapshot_out_t)`.
    pub struct_size: u32,
    /// Explicit padding.
    pub _pad0: u32,
    /// Active `ClOrdId` span in `out_arena`.
    pub cl_ord_id: ordstate_span_t,
    /// Active `VenueOrderId` span (`len == 0` if none).
    pub venue_order_id: ordstate_span_t,
    /// Instrument ID span.
    pub instrument_id: ordstate_span_t,
    /// `AckState`.
    pub ack: u8,
    /// `ClosureState`.
    pub closure: u8,
    /// `Side`.
    pub side: u8,
    /// `OrdType`.
    pub ord_type: u8,
    /// `TimeInForce`.
    pub tif: u8,
    /// `1` if stop triggered.
    pub is_triggered: u8,
    /// Immutable command price scale.
    pub term_price_scale: u8,
    /// Immutable command quantity scale.
    pub term_qty_scale: u8,
    /// Active order quantity.
    pub order_qty: ordstate_qty_t,
    /// Optional limit price.
    pub limit_px: ordstate_opt_price_t,
    /// Optional stop price.
    pub stop_px: ordstate_opt_price_t,
    /// Cumulative executed quantity.
    pub cum_executed: ordstate_qty_t,
    /// Low 64 bits of exact `i128` notional.
    pub notional_lo: u64,
    /// High 64 bits of exact `i128` notional.
    pub notional_hi: i64,
    /// Expiration timestamp.
    pub expire_at: u64,
    /// `1` if `expire_at` is set.
    pub has_expire_at: u8,
    /// `1` if `pending_replace_expire_at` is set.
    pub has_pending_replace_expire_at: u8,
    /// Explicit padding.
    pub _pad1: [u8; 6],
    /// Current timer deadline revision.
    pub deadline_rev: u64,
    /// Opaque caller metadata.
    pub user_data: u64,
    /// Pending cancel `ClOrdId` span (`len == 0` if none).
    pub pending_cancel_id: ordstate_span_t,
    /// Pending replace `ClOrdId` span (`len == 0` if none).
    pub pending_replace_id: ordstate_span_t,
    /// Pending replace requested quantity.
    pub pending_replace_qty: ordstate_opt_qty_t,
    /// Pending replace tri-state limit price update.
    pub pending_replace_limit_px: ordstate_field_update_price_t,
    /// Pending replace tri-state stop price update.
    pub pending_replace_stop_px: ordstate_field_update_price_t,
    /// Pending replace tri-state expiration timestamp update.
    pub pending_replace_expire_at: ordstate_field_update_u64_t,
    /// Pending replace tri-state display quantity update.
    pub pending_replace_display_qty: ordstate_field_update_qty_t,
    /// Pending replace tri-state min quantity update.
    pub pending_replace_min_qty: ordstate_field_update_qty_t,
    /// Pending replace tri-state price specification update.
    pub pending_replace_price_spec: ordstate_field_update_price_spec_t,
    /// `ExecInstFlags` raw bitmask.
    pub exec_inst: u32,
    /// Explicit zero padding.
    pub _pad2: u32,
    /// Optional iceberg display quantity (`MaxFloor`).
    pub display_qty: ordstate_opt_qty_t,
    /// Optional minimum execution quantity (`MinQty`).
    pub min_qty: ordstate_opt_qty_t,
    /// Trailing or pegged price specification.
    pub price_spec: ordstate_price_spec_t,
    /// Monotonic `EngineRestate` revision counter.
    pub last_restate_rev: u64,
}

// ============================================================================
// Venue Input Structs (17, with `ordstate_purge_t` shared with client)
// ============================================================================

/// Venue `ClientNewOrder` input.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ordstate_venue_client_new_t {
    /// Must equal `sizeof(ordstate_venue_client_new_t)`.
    pub struct_size: u32,
    /// Explicit padding.
    pub _pad0: u32,
    /// Client order ID.
    pub cl_ord_id: ordstate_bytes_t,
    /// Report execution ID used if immediately rejected on wire.
    pub report_exec_id: ordstate_bytes_t,
    /// Instrument ID.
    pub instrument_id: ordstate_bytes_t,
    /// `Side`.
    pub side: u8,
    /// `OrdType`.
    pub ord_type: u8,
    /// `TimeInForce`.
    pub tif: u8,
    /// Immutable command price scale (`0..=12`).
    pub term_price_scale: u8,
    /// Immutable command quantity scale (`0..=12`).
    pub term_qty_scale: u8,
    /// `1` if `expire_at` is set.
    pub has_expire_at: u8,
    /// Explicit padding.
    pub _pad1: [u8; 2],
    /// Requested quantity.
    pub qty: ordstate_qty_t,
    /// Optional limit price.
    pub limit_px: ordstate_opt_price_t,
    /// Optional stop price.
    pub stop_px: ordstate_opt_price_t,
    /// Expiration timestamp (UTC nanoseconds).
    pub expire_at: u64,
    /// `ExecInstFlags` raw bitmask.
    pub exec_inst: u32,
    /// Explicit zero padding.
    pub _pad2: u32,
    /// Optional iceberg display quantity (`MaxFloor`).
    pub display_qty: ordstate_opt_qty_t,
    /// Optional minimum execution quantity (`MinQty`).
    pub min_qty: ordstate_opt_qty_t,
    /// Trailing or pegged price specification.
    pub price_spec: ordstate_price_spec_t,
    /// Opaque caller metadata.
    pub user_data: u64,
    /// Caller timestamp (UTC nanoseconds).
    pub ts: u64,
}

/// Venue `ClientCancelRequest` input.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ordstate_venue_client_cancel_t {
    /// Must equal `sizeof(ordstate_venue_client_cancel_t)`.
    pub struct_size: u32,
    /// Explicit padding.
    pub _pad0: u32,
    /// Request `ClOrdId`.
    pub cl_ord_id: ordstate_bytes_t,
    /// Target `OrigClOrdId`.
    pub orig_cl_ord_id: ordstate_bytes_t,
    /// Report `ExecId`.
    pub report_exec_id: ordstate_bytes_t,
    /// Caller timestamp (UTC nanoseconds).
    pub ts: u64,
}

/// Venue `ClientReplaceRequest` input.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ordstate_venue_client_replace_t {
    /// Must equal `sizeof(ordstate_venue_client_replace_t)`.
    pub struct_size: u32,
    /// Explicit padding.
    pub _pad0: u32,
    /// Request `ClOrdId`.
    pub cl_ord_id: ordstate_bytes_t,
    /// Target `OrigClOrdId`.
    pub orig_cl_ord_id: ordstate_bytes_t,
    /// Report `ExecId`.
    pub report_exec_id: ordstate_bytes_t,
    /// Requested new quantity.
    pub new_qty: ordstate_qty_t,
    /// Tri-state update for limit price.
    pub new_limit_px: ordstate_field_update_price_t,
    /// Tri-state update for stop price.
    pub new_stop_px: ordstate_field_update_price_t,
    /// Tri-state update for expiration timestamp.
    pub new_expire_at: ordstate_field_update_u64_t,
    /// Tri-state update for iceberg display quantity.
    pub new_display_qty: ordstate_field_update_qty_t,
    /// Tri-state update for minimum execution quantity.
    pub new_min_qty: ordstate_field_update_qty_t,
    /// Tri-state update for trailing/pegged price specification.
    pub new_price_spec: ordstate_field_update_price_spec_t,
    /// Caller timestamp (UTC nanoseconds).
    pub ts: u64,
}

/// Venue `EngineAcceptNew` input.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ordstate_venue_accept_new_t {
    /// Must equal `sizeof(ordstate_venue_accept_new_t)`.
    pub struct_size: u32,
    /// Explicit padding.
    pub _pad0: u32,
    /// Packed `OrderKey`.
    pub key: u64,
    /// Report `ExecId`.
    pub exec_id: ordstate_bytes_t,
    /// Venue-assigned order ID.
    pub venue_order_id: ordstate_bytes_t,
    /// Caller timestamp (UTC nanoseconds).
    pub ts: u64,
}

/// Venue `EngineRejectNew` input.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ordstate_venue_reject_new_t {
    /// Must equal `sizeof(ordstate_venue_reject_new_t)`.
    pub struct_size: u32,
    /// Explicit padding.
    pub _pad0: u32,
    /// Packed `OrderKey`.
    pub key: u64,
    /// Report `ExecId`.
    pub exec_id: ordstate_bytes_t,
    /// `OrdRejReason` discriminant.
    pub reason: u8,
    /// Explicit padding.
    pub _pad1: [u8; 3],
    /// Optional venue-specific numeric code.
    pub venue_code: i32,
    /// Caller timestamp (UTC nanoseconds).
    pub ts: u64,
}

/// Venue `EngineAcceptCancel` input.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ordstate_venue_accept_cancel_t {
    /// Must equal `sizeof(ordstate_venue_accept_cancel_t)`.
    pub struct_size: u32,
    /// Explicit padding.
    pub _pad0: u32,
    /// Packed `OrderKey`.
    pub key: u64,
    /// Report `ExecId`.
    pub exec_id: ordstate_bytes_t,
    /// Matched pending cancel `ClOrdId` (`len == 0` for unsolicited cancel).
    pub req_cl_ord_id: ordstate_bytes_t,
    /// Caller timestamp (UTC nanoseconds).
    pub ts: u64,
}

/// Venue `EngineRejectCancel` input.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ordstate_venue_reject_cancel_t {
    /// Must equal `sizeof(ordstate_venue_reject_cancel_t)`.
    pub struct_size: u32,
    /// Explicit padding.
    pub _pad0: u32,
    /// Packed `OrderKey`.
    pub key: u64,
    /// Matched pending cancel `ClOrdId`.
    pub req_cl_ord_id: ordstate_bytes_t,
    /// `CxlRejReason` discriminant.
    pub reason: u8,
    /// Explicit padding.
    pub _pad1: [u8; 3],
    /// Optional venue-specific numeric code.
    pub venue_code: i32,
    /// Caller timestamp (UTC nanoseconds).
    pub ts: u64,
}

/// Venue `EngineAcceptReplace` input.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ordstate_venue_accept_replace_t {
    /// Must equal `sizeof(ordstate_venue_accept_replace_t)`.
    pub struct_size: u32,
    /// Explicit padding.
    pub _pad0: u32,
    /// Packed `OrderKey`.
    pub key: u64,
    /// Report `ExecId`.
    pub exec_id: ordstate_bytes_t,
    /// Matched pending replace `ClOrdId`.
    pub req_cl_ord_id: ordstate_bytes_t,
    /// Optional new `VenueOrderId` (`len == 0` if unchanged).
    pub new_venue_order_id: ordstate_bytes_t,
    /// Caller timestamp (UTC nanoseconds).
    pub ts: u64,
}

/// Venue `EngineRejectReplace` input.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ordstate_venue_reject_replace_t {
    /// Must equal `sizeof(ordstate_venue_reject_replace_t)`.
    pub struct_size: u32,
    /// Explicit padding.
    pub _pad0: u32,
    /// Packed `OrderKey`.
    pub key: u64,
    /// Matched pending replace `ClOrdId`.
    pub req_cl_ord_id: ordstate_bytes_t,
    /// `CxlRejReason` discriminant.
    pub reason: u8,
    /// Explicit padding.
    pub _pad1: [u8; 3],
    /// Optional venue-specific numeric code.
    pub venue_code: i32,
    /// Caller timestamp (UTC nanoseconds).
    pub ts: u64,
}

/// Venue `EngineFill` input.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ordstate_venue_fill_t {
    /// Must equal `sizeof(ordstate_venue_fill_t)`.
    pub struct_size: u32,
    /// Explicit padding.
    pub _pad0: u32,
    /// Packed `OrderKey`.
    pub key: u64,
    /// Unique fill `ExecId`.
    pub exec_id: ordstate_bytes_t,
    /// Executed quantity (`> 0`).
    pub last_qty: ordstate_qty_t,
    /// Execution price.
    pub last_px: ordstate_price_t,
    /// Caller timestamp (UTC nanoseconds).
    pub ts: u64,
}

/// Venue `EngineBust` input.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ordstate_venue_bust_t {
    /// Must equal `sizeof(ordstate_venue_bust_t)`.
    pub struct_size: u32,
    /// Explicit padding.
    pub _pad0: u32,
    /// Packed `OrderKey`.
    pub key: u64,
    /// Unique bust report `ExecId`.
    pub exec_id: ordstate_bytes_t,
    /// Target `ExecId` being busted.
    pub exec_ref_id: ordstate_bytes_t,
    /// `1` to reopen if previously filled; `0` to close as `Canceled`.
    pub reopen: u8,
    /// Explicit padding.
    pub _pad1: [u8; 7],
    /// Caller timestamp (UTC nanoseconds).
    pub ts: u64,
}

/// Venue `EngineCorrect` input.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ordstate_venue_correct_t {
    /// Must equal `sizeof(ordstate_venue_correct_t)`.
    pub struct_size: u32,
    /// Explicit padding.
    pub _pad0: u32,
    /// Packed `OrderKey`.
    pub key: u64,
    /// Unique correction report `ExecId`.
    pub exec_id: ordstate_bytes_t,
    /// Target `ExecId` being corrected.
    pub exec_ref_id: ordstate_bytes_t,
    /// Corrected quantity (`> 0`).
    pub new_qty: ordstate_qty_t,
    /// Corrected price.
    pub new_px: ordstate_price_t,
    /// `1` to reopen if previously filled and `new_cum < order_qty`.
    pub reopen: u8,
    /// Explicit padding.
    pub _pad1: [u8; 7],
    /// Caller timestamp (UTC nanoseconds).
    pub ts: u64,
}

/// Venue `EngineTriggerStop` input.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ordstate_venue_trigger_stop_t {
    /// Must equal `sizeof(ordstate_venue_trigger_stop_t)`.
    pub struct_size: u32,
    /// Explicit padding.
    pub _pad0: u32,
    /// Packed `OrderKey`.
    pub key: u64,
    /// Report `ExecId` (required for `TrailingStop` / `TrailingStopLimit`; empty for plain stop).
    pub exec_id: ordstate_bytes_t,
    /// Effective stop price locked at trigger (required for trailing stop orders).
    pub triggered_stop_px: ordstate_opt_price_t,
    /// Activated limit price locked at trigger (required for `TrailingStopLimit`).
    pub activated_limit_px: ordstate_opt_price_t,
    /// Caller timestamp (UTC nanoseconds).
    pub ts: u64,
}

/// Venue `EngineRestate` input (trailing stop price restatement).
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ordstate_venue_restate_t {
    /// Must equal `sizeof(ordstate_venue_restate_t)`.
    pub struct_size: u32,
    /// Explicit padding.
    pub _pad0: u32,
    /// Packed `OrderKey`.
    pub key: u64,
    /// Report `ExecId`.
    pub exec_id: ordstate_bytes_t,
    /// `ExecRestatementReason` discriminant.
    pub reason: u8,
    /// Explicit padding.
    pub _pad1: [u8; 7],
    /// Strictly positive per-order monotonic restatement revision (`>= 1`).
    pub restate_rev: u64,
    /// Updated trailing stop price.
    pub new_stop_px: ordstate_price_t,
    /// Caller timestamp (UTC nanoseconds).
    pub ts: u64,
}

/// Venue `EngineExpire` input.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ordstate_venue_expire_t {
    /// Must equal `sizeof(ordstate_venue_expire_t)`.
    pub struct_size: u32,
    /// Explicit padding.
    pub _pad0: u32,
    /// Packed `OrderKey`.
    pub key: u64,
    /// Report `ExecId`.
    pub exec_id: ordstate_bytes_t,
    /// Expected `deadline_rev` when `has_expected_deadline_rev == 1`.
    pub expected_deadline_rev: u64,
    /// `1` for timer-driven expiry, `0` for unsolicited expiry.
    pub has_expected_deadline_rev: u8,
    /// Explicit padding.
    pub _pad1: [u8; 7],
    /// Caller timestamp (UTC nanoseconds).
    pub ts: u64,
}

/// Venue `VenueTimer` input.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ordstate_venue_timer_t {
    /// Must equal `sizeof(ordstate_venue_timer_t)`.
    pub struct_size: u32,
    /// Explicit padding.
    pub _pad0: u32,
    /// Packed `OrderKey`.
    pub key: u64,
    /// Armed `deadline_rev`.
    pub deadline_rev: u64,
    /// Current caller timestamp (UTC nanoseconds).
    pub now: u64,
}

/// Venue `VenueImportOrder` input.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ordstate_venue_import_t {
    /// Must equal `sizeof(ordstate_venue_import_t)`.
    pub struct_size: u32,
    /// Explicit padding.
    pub _pad0: u32,
    /// Exported venue order snapshot.
    pub snapshot: ordstate_venue_snapshot_t,
    /// Caller timestamp (UTC nanoseconds).
    pub ts: u64,
}

/// Shared purge input for both `ordstate_venue_purge` and `ordstate_client_purge`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ordstate_purge_t {
    /// Must equal `sizeof(ordstate_purge_t)`.
    pub struct_size: u32,
    /// Explicit padding.
    pub _pad0: u32,
    /// Packed `OrderKey`.
    pub key: u64,
    /// Must be `1` to confirm discarding order history.
    pub confirm_discard_history: u8,
    /// Explicit padding.
    pub _pad1: [u8; 7],
    /// Caller timestamp (UTC nanoseconds).
    pub ts: u64,
}

// ============================================================================
// Client Input Structs (19 distinct + shared `ordstate_purge_t` = 20)
// ============================================================================

/// Client `SendNew` input.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ordstate_client_send_new_t {
    /// Must equal `sizeof(ordstate_client_send_new_t)`.
    pub struct_size: u32,
    /// Explicit padding.
    pub _pad0: u32,
    /// Initial `ClOrdId`.
    pub cl_ord_id: ordstate_bytes_t,
    /// Instrument ID.
    pub instrument_id: ordstate_bytes_t,
    /// `Side`.
    pub side: u8,
    /// `OrdType`.
    pub ord_type: u8,
    /// `TimeInForce`.
    pub tif: u8,
    /// Immutable command price scale (`0..=12`).
    pub term_price_scale: u8,
    /// Immutable command quantity scale (`0..=12`).
    pub term_qty_scale: u8,
    /// `1` if `expire_at` is set.
    pub has_expire_at: u8,
    /// Explicit padding.
    pub _pad1: [u8; 2],
    /// Order quantity (`> 0`).
    pub qty: ordstate_qty_t,
    /// Optional limit price.
    pub limit_px: ordstate_opt_price_t,
    /// Optional stop price.
    pub stop_px: ordstate_opt_price_t,
    /// Expiration timestamp (UTC nanoseconds).
    pub expire_at: u64,
    /// `ExecInstFlags` raw bitmask.
    pub exec_inst: u32,
    /// Explicit zero padding.
    pub _pad2: u32,
    /// Optional iceberg display quantity (`MaxFloor`).
    pub display_qty: ordstate_opt_qty_t,
    /// Optional minimum execution quantity (`MinQty`).
    pub min_qty: ordstate_opt_qty_t,
    /// Trailing or pegged price specification.
    pub price_spec: ordstate_price_spec_t,
    /// Opaque caller metadata.
    pub user_data: u64,
    /// Caller timestamp (UTC nanoseconds).
    pub ts: u64,
}

/// Client `SendCancel` input.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ordstate_client_send_cancel_t {
    /// Must equal `sizeof(ordstate_client_send_cancel_t)`.
    pub struct_size: u32,
    /// Explicit padding.
    pub _pad0: u32,
    /// Request `ClOrdId`.
    pub req_cl_ord_id: ordstate_bytes_t,
    /// Target order reference.
    pub target: ordstate_order_ref_t,
    /// Caller timestamp (UTC nanoseconds).
    pub ts: u64,
}

/// Client `SendReplace` input.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ordstate_client_send_replace_t {
    /// Must equal `sizeof(ordstate_client_send_replace_t)`.
    pub struct_size: u32,
    /// Explicit padding.
    pub _pad0: u32,
    /// Request `ClOrdId`.
    pub req_cl_ord_id: ordstate_bytes_t,
    /// Target order reference.
    pub target: ordstate_order_ref_t,
    /// Requested new quantity (`> 0`).
    pub new_qty: ordstate_qty_t,
    /// Tri-state update for limit price.
    pub new_limit_px: ordstate_field_update_price_t,
    /// Tri-state update for stop price.
    pub new_stop_px: ordstate_field_update_price_t,
    /// Tri-state update for expiration timestamp.
    pub new_expire_at: ordstate_field_update_u64_t,
    /// Tri-state update for iceberg display quantity.
    pub new_display_qty: ordstate_field_update_qty_t,
    /// Tri-state update for minimum execution quantity.
    pub new_min_qty: ordstate_field_update_qty_t,
    /// Tri-state update for trailing/pegged price specification.
    pub new_price_spec: ordstate_field_update_price_spec_t,
    /// Caller timestamp (UTC nanoseconds).
    pub ts: u64,
}

/// Client `SendFailed` input.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ordstate_client_send_failed_t {
    /// Must equal `sizeof(ordstate_client_send_failed_t)`.
    pub struct_size: u32,
    /// Explicit padding.
    pub _pad0: u32,
    /// Request `ClOrdId`.
    pub req_cl_ord_id: ordstate_bytes_t,
    /// `LocalRejectReason` discriminant.
    pub reason: u8,
    /// Explicit padding.
    pub _pad1: [u8; 7],
    /// Caller timestamp (UTC nanoseconds).
    pub ts: u64,
}

/// Client `SendAmbiguous` input.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ordstate_client_send_ambiguous_t {
    /// Must equal `sizeof(ordstate_client_send_ambiguous_t)`.
    pub struct_size: u32,
    /// Explicit padding.
    pub _pad0: u32,
    /// Request `ClOrdId`.
    pub req_cl_ord_id: ordstate_bytes_t,
    /// Caller timestamp (UTC nanoseconds).
    pub ts: u64,
}

/// Client `OrderNotFound` input.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ordstate_client_not_found_t {
    /// Must equal `sizeof(ordstate_client_not_found_t)`.
    pub struct_size: u32,
    /// Explicit padding.
    pub _pad0: u32,
    /// Target order reference.
    pub target: ordstate_order_ref_t,
    /// Request `ClOrdId` queried.
    pub req_cl_ord_id: ordstate_bytes_t,
    /// `1` if the initial send completed before the query was issued.
    pub after_completed_send: u8,
    /// Explicit padding.
    pub _pad1: [u8; 7],
    /// Optional causal observation boundary.
    pub obs_boundary: ordstate_obs_boundary_t,
    /// Caller timestamp (UTC nanoseconds).
    pub ts: u64,
}

/// Client `OnAckNew` input.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ordstate_client_ack_new_t {
    /// Must equal `sizeof(ordstate_client_ack_new_t)`.
    pub struct_size: u32,
    /// Explicit padding.
    pub _pad0: u32,
    /// Target order reference.
    pub target: ordstate_order_ref_t,
    /// Optional `ClOrdId` (`len == 0` if absent).
    pub cl_ord_id: ordstate_bytes_t,
    /// Optional `VenueOrderId` (`len == 0` if absent).
    pub venue_order_id: ordstate_bytes_t,
    /// Optional causal observation boundary.
    pub obs_boundary: ordstate_obs_boundary_t,
    /// Caller timestamp (UTC nanoseconds).
    pub ts: u64,
}

/// Client `OnRejectNew` input.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ordstate_client_reject_new_t {
    /// Must equal `sizeof(ordstate_client_reject_new_t)`.
    pub struct_size: u32,
    /// Explicit padding.
    pub _pad0: u32,
    /// Target order reference.
    pub target: ordstate_order_ref_t,
    /// Optional `ClOrdId`.
    pub cl_ord_id: ordstate_bytes_t,
    /// Optional `VenueOrderId`.
    pub venue_order_id: ordstate_bytes_t,
    /// Optional causal observation boundary.
    pub obs_boundary: ordstate_obs_boundary_t,
    /// `OrdRejReason` discriminant.
    pub reason: u8,
    /// Explicit padding.
    pub _pad1: [u8; 3],
    /// Optional venue-specific numeric code.
    pub venue_code: i32,
    /// Caller timestamp (UTC nanoseconds).
    pub ts: u64,
}

/// Client `OnExecution` input.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ordstate_client_exec_t {
    /// Must equal `sizeof(ordstate_client_exec_t)`.
    pub struct_size: u32,
    /// Explicit padding.
    pub _pad0: u32,
    /// Target order reference.
    pub target: ordstate_order_ref_t,
    /// Optional `ClOrdId`.
    pub cl_ord_id: ordstate_bytes_t,
    /// Optional `VenueOrderId`.
    pub venue_order_id: ordstate_bytes_t,
    /// Optional causal observation boundary.
    pub obs_boundary: ordstate_obs_boundary_t,
    /// Execution report `ExecId`.
    pub exec_id: ordstate_bytes_t,
    /// Executed quantity (`> 0`).
    pub last_qty: ordstate_qty_t,
    /// Execution price.
    pub last_px: ordstate_price_t,
    /// Optional venue-reported cumulative quantity.
    pub reported_cum: ordstate_opt_qty_t,
    /// Optional venue-reported leaves quantity.
    pub reported_leaves: ordstate_opt_qty_t,
    /// Optional venue-reported average fill price.
    pub reported_avg_px: ordstate_opt_price_t,
    /// Optional alias segment (`len == 0` if absent).
    pub alias_segment: ordstate_bytes_t,
    /// Raw FIX tag 39 byte (valid when `has_reported_status == 1`).
    pub reported_status: u8,
    /// `1` if `reported_status` is set.
    pub has_reported_status: u8,
    /// Adapter warrant: `1` asserts this execution was never applied and strictly follows
    /// the latest authoritative anchor/eviction boundary.
    pub freshness_proven: u8,
    /// Explicit padding.
    pub _pad1: [u8; 5],
    /// Caller timestamp (UTC nanoseconds).
    pub ts: u64,
}

/// Client `OnCanceled` input.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ordstate_client_canceled_t {
    /// Must equal `sizeof(ordstate_client_canceled_t)`.
    pub struct_size: u32,
    /// Explicit padding.
    pub _pad0: u32,
    /// Target order reference.
    pub target: ordstate_order_ref_t,
    /// Optional `ClOrdId`.
    pub cl_ord_id: ordstate_bytes_t,
    /// Optional `VenueOrderId`.
    pub venue_order_id: ordstate_bytes_t,
    /// Optional causal observation boundary.
    pub obs_boundary: ordstate_obs_boundary_t,
    /// Optional venue-reported cumulative quantity.
    pub reported_cum: ordstate_opt_qty_t,
    /// Optional venue-reported leaves quantity.
    pub reported_leaves: ordstate_opt_qty_t,
    /// Optional venue-reported average price.
    pub reported_avg_px: ordstate_opt_price_t,
    /// Caller timestamp (UTC nanoseconds).
    pub ts: u64,
}

/// Client `OnReplaced` input.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ordstate_client_replaced_t {
    /// Must equal `sizeof(ordstate_client_replaced_t)`.
    pub struct_size: u32,
    /// Explicit padding.
    pub _pad0: u32,
    /// Target order reference.
    pub target: ordstate_order_ref_t,
    /// Optional `ClOrdId`.
    pub cl_ord_id: ordstate_bytes_t,
    /// Optional `VenueOrderId`.
    pub venue_order_id: ordstate_bytes_t,
    /// Optional causal observation boundary.
    pub obs_boundary: ordstate_obs_boundary_t,
    /// Matched replace request `ClOrdId` (`len == 0` if unsolicited).
    pub req_cl_ord_id: ordstate_bytes_t,
    /// Optional new `VenueOrderId` (`len == 0` if unchanged).
    pub new_venue_order_id: ordstate_bytes_t,
    /// New active order quantity (`> 0`).
    pub new_qty: ordstate_qty_t,
    /// Tri-state update for limit price.
    pub new_limit_px: ordstate_field_update_price_t,
    /// Tri-state update for stop price.
    pub new_stop_px: ordstate_field_update_price_t,
    /// Tri-state update for expiration timestamp.
    pub new_expire_at: ordstate_field_update_u64_t,
    /// Tri-state update for iceberg display quantity.
    pub new_display_qty: ordstate_field_update_qty_t,
    /// Tri-state update for minimum execution quantity.
    pub new_min_qty: ordstate_field_update_qty_t,
    /// Tri-state update for trailing/pegged price specification.
    pub new_price_spec: ordstate_field_update_price_spec_t,
    /// `1` if unsolicited replace.
    pub unsolicited: u8,
    /// `1` if broker resets `CumQty` to `0` on replacement order.
    pub resets_cum_baseline: u8,
    /// Explicit padding.
    pub _pad1: [u8; 6],
    /// Caller timestamp (UTC nanoseconds).
    pub ts: u64,
}

/// Client `OnExpired` input.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ordstate_client_expired_t {
    /// Must equal `sizeof(ordstate_client_expired_t)`.
    pub struct_size: u32,
    /// Explicit padding.
    pub _pad0: u32,
    /// Target order reference.
    pub target: ordstate_order_ref_t,
    /// Optional `ClOrdId`.
    pub cl_ord_id: ordstate_bytes_t,
    /// Optional `VenueOrderId`.
    pub venue_order_id: ordstate_bytes_t,
    /// Optional causal observation boundary.
    pub obs_boundary: ordstate_obs_boundary_t,
    /// Optional venue-reported cumulative quantity.
    pub reported_cum: ordstate_opt_qty_t,
    /// Caller timestamp (UTC nanoseconds).
    pub ts: u64,
}

/// Client `OnCancelReject` input.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ordstate_client_cancel_reject_t {
    /// Must equal `sizeof(ordstate_client_cancel_reject_t)`.
    pub struct_size: u32,
    /// Explicit padding.
    pub _pad0: u32,
    /// Target order reference.
    pub target: ordstate_order_ref_t,
    /// Optional `ClOrdId`.
    pub cl_ord_id: ordstate_bytes_t,
    /// Optional `VenueOrderId`.
    pub venue_order_id: ordstate_bytes_t,
    /// Optional causal observation boundary.
    pub obs_boundary: ordstate_obs_boundary_t,
    /// Rejected request `ClOrdId`.
    pub req_cl_ord_id: ordstate_bytes_t,
    /// `CxlRejResponseTo` discriminant.
    pub response_to: u8,
    /// `CxlRejReason` discriminant.
    pub reason: u8,
    /// Raw FIX tag 39 status byte.
    pub reported_status: u8,
    /// `1` if `reported_status` is set.
    pub has_reported_status: u8,
    /// Optional venue-specific numeric code.
    pub venue_code: i32,
    /// Caller timestamp (UTC nanoseconds).
    pub ts: u64,
}

/// Client `OnRestated` input.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ordstate_client_restated_t {
    /// Must equal `sizeof(ordstate_client_restated_t)`.
    pub struct_size: u32,
    /// Explicit padding.
    pub _pad0: u32,
    /// Target order reference.
    pub target: ordstate_order_ref_t,
    /// Optional `ClOrdId`.
    pub cl_ord_id: ordstate_bytes_t,
    /// Optional `VenueOrderId`.
    pub venue_order_id: ordstate_bytes_t,
    /// Optional causal observation boundary.
    pub obs_boundary: ordstate_obs_boundary_t,
    /// Optional updated order quantity.
    pub new_qty: ordstate_opt_qty_t,
    /// Optional updated limit price.
    pub new_limit_px: ordstate_opt_price_t,
    /// Optional updated stop price.
    pub new_stop_px: ordstate_opt_price_t,
    /// Tri-state update for iceberg display quantity.
    pub new_display_qty: ordstate_field_update_qty_t,
    /// Tri-state update for minimum execution quantity.
    pub new_min_qty: ordstate_field_update_qty_t,
    /// Tri-state update for trailing/pegged price specification.
    pub new_price_spec: ordstate_field_update_price_spec_t,
    /// `ExecRestatementReason` discriminant.
    pub restatement_reason: u8,
    /// `1` if this restatement observes stop/trailing-stop trigger activation.
    pub triggered: u8,
    /// Raw FIX tag 39 status byte.
    pub reported_status: u8,
    /// `1` if `reported_status` is set.
    pub has_reported_status: u8,
    /// Explicit padding.
    pub _pad1: [u8; 4],
    /// Caller timestamp (UTC nanoseconds).
    pub ts: u64,
}

/// Client `OnTradeCancel` input.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ordstate_client_trade_cancel_t {
    /// Must equal `sizeof(ordstate_client_trade_cancel_t)`.
    pub struct_size: u32,
    /// Explicit padding.
    pub _pad0: u32,
    /// Target order reference.
    pub target: ordstate_order_ref_t,
    /// Optional `ClOrdId`.
    pub cl_ord_id: ordstate_bytes_t,
    /// Optional `VenueOrderId`.
    pub venue_order_id: ordstate_bytes_t,
    /// Optional causal observation boundary.
    pub obs_boundary: ordstate_obs_boundary_t,
    /// Unique bust report `ExecId`.
    pub exec_id: ordstate_bytes_t,
    /// Target execution `ExecId` being busted.
    pub exec_ref_id: ordstate_bytes_t,
    /// Optional broker revision number (valid when `has_rev_num == 1`).
    pub rev_num: u64,
    /// Optional venue-reported cumulative quantity.
    pub reported_cum: ordstate_opt_qty_t,
    /// Optional venue-reported leaves quantity.
    pub reported_leaves: ordstate_opt_qty_t,
    /// `1` if `rev_num` is set.
    pub has_rev_num: u8,
    /// Raw FIX tag 39 status byte.
    pub reported_status: u8,
    /// `1` if `reported_status` is set.
    pub has_reported_status: u8,
    /// Adapter warrant: strictly subsequent to latest anchor/eviction boundary.
    pub freshness_proven: u8,
    /// Adapter warrant: referenced ledger entry holds the exact active revision in snapshot.
    pub predecessor_proven: u8,
    /// Explicit padding.
    pub _pad1: [u8; 3],
    /// Caller timestamp (UTC nanoseconds).
    pub ts: u64,
}

/// Client `OnTradeCorrect` input.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ordstate_client_trade_correct_t {
    /// Must equal `sizeof(ordstate_client_trade_correct_t)`.
    pub struct_size: u32,
    /// Explicit padding.
    pub _pad0: u32,
    /// Target order reference.
    pub target: ordstate_order_ref_t,
    /// Optional `ClOrdId`.
    pub cl_ord_id: ordstate_bytes_t,
    /// Optional `VenueOrderId`.
    pub venue_order_id: ordstate_bytes_t,
    /// Optional causal observation boundary.
    pub obs_boundary: ordstate_obs_boundary_t,
    /// Unique correction report `ExecId`.
    pub exec_id: ordstate_bytes_t,
    /// Target execution `ExecId` being corrected.
    pub exec_ref_id: ordstate_bytes_t,
    /// Optional broker revision number (valid when `has_rev_num == 1`).
    pub rev_num: u64,
    /// Corrected quantity (`> 0`).
    pub new_qty: ordstate_qty_t,
    /// Corrected price.
    pub new_px: ordstate_price_t,
    /// Optional venue-reported cumulative quantity.
    pub reported_cum: ordstate_opt_qty_t,
    /// Optional venue-reported leaves quantity.
    pub reported_leaves: ordstate_opt_qty_t,
    /// `1` if `rev_num` is set.
    pub has_rev_num: u8,
    /// Raw FIX tag 39 status byte.
    pub reported_status: u8,
    /// `1` if `reported_status` is set.
    pub has_reported_status: u8,
    /// Adapter warrant: strictly subsequent to latest anchor/eviction boundary.
    pub freshness_proven: u8,
    /// Adapter warrant: referenced ledger entry holds the exact active revision in snapshot.
    pub predecessor_proven: u8,
    /// Explicit padding.
    pub _pad1: [u8; 3],
    /// Caller timestamp (UTC nanoseconds).
    pub ts: u64,
}

/// Client `OnOrderSnapshot` input.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ordstate_client_snapshot_t {
    /// Must equal `sizeof(ordstate_client_snapshot_t)`.
    pub struct_size: u32,
    /// Explicit padding.
    pub _pad0: u32,
    /// Target order reference.
    pub target: ordstate_order_ref_t,
    /// Optional `ClOrdId`.
    pub cl_ord_id: ordstate_bytes_t,
    /// Optional `VenueOrderId`.
    pub venue_order_id: ordstate_bytes_t,
    /// Observed snapshot state.
    pub snapshot: ordstate_order_snapshot_t,
    /// Exact pending cancel request ID resolved (`len == 0` if none).
    pub resolved_cancel_req_id: ordstate_bytes_t,
    /// Exact pending replace request ID resolved without rotation (`len == 0` if none).
    pub resolved_replace_req_id: ordstate_bytes_t,
    /// `1` if authoritative snapshot, `0` if non-authoritative status report.
    pub authoritative: u8,
    /// Adapter warrant: `1` asserts causally newer than all prior facts/snapshots.
    pub cutover_proven: u8,
    /// Explicit padding.
    pub _pad1: [u8; 6],
    /// Caller timestamp (UTC nanoseconds).
    pub ts: u64,
}

/// Client `AdoptOrder` input.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ordstate_client_adopt_t {
    /// Must equal `sizeof(ordstate_client_adopt_t)`.
    pub struct_size: u32,
    /// Explicit padding.
    pub _pad0: u32,
    /// Optional `ClOrdId` (`len == 0` if absent).
    pub cl_ord_id: ordstate_bytes_t,
    /// Optional `VenueOrderId` (`len == 0` if absent).
    pub venue_order_id: ordstate_bytes_t,
    /// Instrument ID.
    pub instrument_id: ordstate_bytes_t,
    /// Authoritative broker snapshot.
    pub snapshot: ordstate_order_snapshot_t,
    /// Opaque caller metadata.
    pub user_data: u64,
    /// Caller timestamp (UTC nanoseconds).
    pub ts: u64,
}

/// Client `ClientTimer` input.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ordstate_client_timer_t {
    /// Must equal `sizeof(ordstate_client_timer_t)`.
    pub struct_size: u32,
    /// Explicit padding.
    pub _pad0: u32,
    /// Packed `OrderKey`.
    pub key: u64,
    /// Armed `deadline_rev`.
    pub deadline_rev: u64,
    /// Current caller timestamp (UTC nanoseconds).
    pub now: u64,
}
