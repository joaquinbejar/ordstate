//! Authoritative venue inputs and per-order export/import snapshot types.

use crate::state::order::{PendingCancel, PendingReplace};
use crate::types::enums::{
    AckState, ClosureState, CxlRejReason, OrdRejReason, OrdType, Side, TimeInForce,
};
use crate::types::fixed::{NonZeroQty, Price, Qty, RawNotional};
use crate::types::ids::{ClOrdId, ExecId, InstrumentId, OrderKey, UserData, VenueOrderId};
use crate::types::time::{DeadlineRev, Timestamp};

/// Complete venue per-order snapshot for quiesced export/import handoff.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VenueOrderSnapshot {
    /// Instrument or package identifier.
    pub instrument_id: InstrumentId,
    /// Active client order ID.
    pub active_cl_ord_id: ClOrdId,
    /// Active venue order ID (if acknowledged).
    pub active_venue_order_id: Option<VenueOrderId>,
    /// Acknowledgement state.
    pub ack: AckState,
    /// Non-fill closure state.
    pub closure: ClosureState,
    /// Order side.
    pub side: Side,
    /// Order type.
    pub ord_type: OrdType,
    /// Time in force.
    pub tif: TimeInForce,
    /// Whether a stop/stop-limit order has triggered.
    pub is_triggered: bool,
    /// Immutable command price scale (`0..=12`).
    pub term_price_scale: u8,
    /// Immutable command quantity scale (`0..=12`).
    pub term_qty_scale: u8,
    /// Active order quantity.
    pub order_qty: NonZeroQty,
    /// Active limit price.
    pub limit_px: Option<Price>,
    /// Active stop price.
    pub stop_px: Option<Price>,
    /// Cumulative executed quantity.
    pub cum_executed: Qty,
    /// Exact accumulated notional (`i128`, scale = `term_price_scale + term_qty_scale`).
    pub notional: RawNotional,
    /// Optional expiration timestamp.
    pub expire_at: Option<Timestamp>,
    /// Current timer deadline revision.
    pub deadline_rev: DeadlineRev,
    /// Opaque caller metadata.
    pub user_data: UserData,
    /// Active pending cancel slot, if any.
    pub pending_cancel: Option<PendingCancel>,
    /// Active pending replace slot, if any.
    pub pending_replace: Option<PendingReplace>,
}

/// All 17 inputs accepted by [`crate::venue::VenueRegistry::apply`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(clippy::large_enum_variant)]
pub enum VenueInput {
    /// Remote client submits a new order (two-phase: staged until `EngineAcceptNew`/`EngineRejectNew`).
    ClientNewOrder {
        /// Client order ID (FIX tag 11).
        cl_ord_id: ClOrdId,
        /// Host-supplied execution ID used if immediately rejected on the wire.
        report_exec_id: ExecId,
        /// Opaque instrument or package ID.
        instrument_id: InstrumentId,
        /// Order side.
        side: Side,
        /// Order type.
        ord_type: OrdType,
        /// Time in force.
        tif: TimeInForce,
        /// Immutable command price scale (`0..=12`).
        term_price_scale: u8,
        /// Immutable command quantity scale (`0..=12`).
        term_qty_scale: u8,
        /// Requested order quantity (must be `> 0`; zero triggers wire reject).
        qty: Qty,
        /// Limit price (`Some` for `Limit`/`StopLimit`, `None` otherwise).
        limit_px: Option<Price>,
        /// Stop price (`Some` for `Stop`/`StopLimit`, `None` otherwise).
        stop_px: Option<Price>,
        /// Expiration timestamp (`Some` required for `Day`/`Gtd`).
        expire_at: Option<Timestamp>,
        /// Opaque caller metadata.
        user_data: UserData,
        /// Caller-supplied UTC timestamp (nanoseconds).
        ts: Timestamp,
    },
    /// Remote client requests cancellation of an existing order.
    ClientCancelRequest {
        /// New request `ClOrdId` (FIX tag 11).
        cl_ord_id: ClOrdId,
        /// Target order's `OrigClOrdId` (FIX tag 41).
        orig_cl_ord_id: ClOrdId,
        /// Host-supplied `ExecId` used if `emit_pending_cancel_report` is enabled.
        report_exec_id: ExecId,
        /// Caller-supplied UTC timestamp (nanoseconds).
        ts: Timestamp,
    },
    /// Remote client requests cancel/replace of an existing acknowledged order.
    ClientReplaceRequest {
        /// New request `ClOrdId` (FIX tag 11).
        cl_ord_id: ClOrdId,
        /// Target order's `OrigClOrdId` (FIX tag 41).
        orig_cl_ord_id: ClOrdId,
        /// Host-supplied `ExecId`.
        report_exec_id: ExecId,
        /// Requested new quantity.
        new_qty: Qty,
        /// Requested new limit price.
        new_limit_px: Option<Price>,
        /// Requested new stop price.
        new_stop_px: Option<Price>,
        /// Requested new expiration timestamp.
        new_expire_at: Option<Timestamp>,
        /// Caller-supplied UTC timestamp (nanoseconds).
        ts: Timestamp,
    },
    /// Matching engine accepts a staged new order.
    EngineAcceptNew {
        /// Order handle.
        key: OrderKey,
        /// Report execution ID.
        exec_id: ExecId,
        /// Venue-assigned order ID (FIX tag 37).
        venue_order_id: VenueOrderId,
        /// Caller-supplied UTC timestamp (nanoseconds).
        ts: Timestamp,
    },
    /// Matching engine rejects a staged new order.
    EngineRejectNew {
        /// Order handle.
        key: OrderKey,
        /// Report execution ID.
        exec_id: ExecId,
        /// Standard reject reason.
        reason: OrdRejReason,
        /// Optional venue-specific numeric code.
        venue_code: i32,
        /// Caller-supplied UTC timestamp (nanoseconds).
        ts: Timestamp,
    },
    /// Matching engine accepts a pending cancel or performs an unsolicited cancel (`req_cl_ord_id: None`).
    EngineAcceptCancel {
        /// Order handle.
        key: OrderKey,
        /// Report execution ID.
        exec_id: ExecId,
        /// Matched pending cancel request ID, or `None` for explicit unsolicited cancel.
        req_cl_ord_id: Option<ClOrdId>,
        /// Caller-supplied UTC timestamp (nanoseconds).
        ts: Timestamp,
    },
    /// Matching engine rejects a pending cancel request.
    EngineRejectCancel {
        /// Order handle.
        key: OrderKey,
        /// Matched pending cancel request ID.
        req_cl_ord_id: ClOrdId,
        /// Cancel reject reason.
        reason: CxlRejReason,
        /// Optional venue-specific numeric code.
        venue_code: i32,
        /// Caller-supplied UTC timestamp (nanoseconds).
        ts: Timestamp,
    },
    /// Matching engine accepts a pending replace request.
    EngineAcceptReplace {
        /// Order handle.
        key: OrderKey,
        /// Report execution ID.
        exec_id: ExecId,
        /// Matched pending replace request ID.
        req_cl_ord_id: ClOrdId,
        /// Optional new venue order ID assigned on replace.
        new_venue_order_id: Option<VenueOrderId>,
        /// Caller-supplied UTC timestamp (nanoseconds).
        ts: Timestamp,
    },
    /// Matching engine rejects a pending replace request.
    EngineRejectReplace {
        /// Order handle.
        key: OrderKey,
        /// Matched pending replace request ID.
        req_cl_ord_id: ClOrdId,
        /// Cancel/replace reject reason.
        reason: CxlRejReason,
        /// Optional venue-specific numeric code.
        venue_code: i32,
        /// Caller-supplied UTC timestamp (nanoseconds).
        ts: Timestamp,
    },
    /// Matching engine reports a fill print.
    EngineFill {
        /// Order handle.
        key: OrderKey,
        /// Unique fill execution ID.
        exec_id: ExecId,
        /// Executed quantity (`> 0`).
        last_qty: NonZeroQty,
        /// Execution price.
        last_px: Price,
        /// Caller-supplied UTC timestamp (nanoseconds).
        ts: Timestamp,
    },
    /// Matching engine busts (cancels) a previously recorded execution.
    EngineBust {
        /// Order handle.
        key: OrderKey,
        /// Unique report execution ID for this bust.
        exec_id: ExecId,
        /// Target execution ID being busted.
        exec_ref_id: ExecId,
        /// If `true` and the order was `Filled`, reopens the order; otherwise closes as `Canceled`.
        reopen: bool,
        /// Caller-supplied UTC timestamp (nanoseconds).
        ts: Timestamp,
    },
    /// Matching engine corrects a previously recorded execution's quantity and/or price.
    EngineCorrect {
        /// Order handle.
        key: OrderKey,
        /// Unique report execution ID for this correction.
        exec_id: ExecId,
        /// Target execution ID being corrected.
        exec_ref_id: ExecId,
        /// Corrected execution quantity (`> 0`).
        new_qty: NonZeroQty,
        /// Corrected execution price.
        new_px: Price,
        /// If `true` and the order was `Filled` and `new_cum < order_qty`, reopens; else `Canceled`.
        reopen: bool,
        /// Caller-supplied UTC timestamp (nanoseconds).
        ts: Timestamp,
    },
    /// Matching engine triggers an untriggered `Stop` or `StopLimit` order.
    EngineTriggerStop {
        /// Order handle.
        key: OrderKey,
        /// Caller-supplied UTC timestamp (nanoseconds).
        ts: Timestamp,
    },
    /// Matching engine expires an open order (either timer-confirmed or unsolicited).
    EngineExpire {
        /// Order handle.
        key: OrderKey,
        /// Report execution ID.
        exec_id: ExecId,
        /// Expected `deadline_rev` for timer-driven expiry, or `None` for unsolicited expiry.
        expected_deadline_rev: Option<DeadlineRev>,
        /// Caller-supplied UTC timestamp (nanoseconds).
        ts: Timestamp,
    },
    /// Host timer callback checking whether an order's deadline is due.
    VenueTimer {
        /// Order handle.
        key: OrderKey,
        /// Deadline revision armed when the timer was scheduled.
        deadline_rev: DeadlineRev,
        /// Current caller-supplied UTC timestamp (nanoseconds).
        now: Timestamp,
    },
    /// Imports a live or terminal order snapshot as a new venue authority anchor (`history_incomplete = true`).
    VenueImportOrder {
        /// Exported order snapshot.
        snapshot: VenueOrderSnapshot,
        /// Caller-supplied UTC timestamp (nanoseconds).
        ts: Timestamp,
    },
    /// Purges a terminal order and discards its aliases, ledger, and seen reports.
    VenuePurge {
        /// Order handle.
        key: OrderKey,
        /// Explicit confirmation required (`true`).
        confirm_discard_history: bool,
        /// Caller-supplied UTC timestamp (nanoseconds).
        ts: Timestamp,
    },
}
