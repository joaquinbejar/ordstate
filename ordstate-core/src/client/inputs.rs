//! Non-authoritative client inputs and order snapshot types.

use crate::types::enums::{
    AckState, ClosureState, CxlRejReason, CxlRejResponseTo, ExecRestatementReason,
    LocalRejectReason, OrdRejReason, OrdType, ReportedStatus, Side, TimeInForce,
};
use crate::types::fixed::{NonZeroQty, Price, Qty};
use crate::types::ids::{
    ClOrdId, ExecId, ExtId, InstrumentId, ObsBoundary, OrderKey, OrderRef, UserData, VenueOrderId,
};
use crate::types::modifiers::{ExecInstFlags, FieldUpdate, PriceSpec};
use crate::types::time::{DeadlineRev, Timestamp};

/// Order state snapshot delivered by a broker poll/REST response or used for `AdoptOrder`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OrderSnapshot {
    /// Order side.
    pub side: Side,
    /// Order type.
    pub ord_type: OrdType,
    /// Time in force.
    pub tif: TimeInForce,
    /// Whether a stop or trailing-stop order is triggered.
    pub is_triggered: bool,
    /// Orthogonal execution instructions (`POST_ONLY`, `ALL_OR_NONE`).
    pub exec_inst: ExecInstFlags,
    /// Acknowledgement state observed in the snapshot.
    pub ack: AckState,
    /// Non-fill closure state observed in the snapshot.
    pub closure: ClosureState,
    /// Raw FIX tag 39 status byte, if reported.
    pub reported_status: Option<ReportedStatus>,
    /// Active order quantity.
    pub order_qty: NonZeroQty,
    /// Active limit price.
    pub limit_px: Option<Price>,
    /// Active stop price.
    pub stop_px: Option<Price>,
    /// Optional iceberg display quantity (`MaxFloor`).
    pub display_qty: Option<NonZeroQty>,
    /// Optional minimum execution quantity (`MinQty`).
    pub min_qty: Option<NonZeroQty>,
    /// Trailing or pegged price specification.
    pub price_spec: PriceSpec,
    /// Optional expiration timestamp.
    pub expire_at: Option<Timestamp>,
    /// Cumulative executed quantity observed in the snapshot.
    ///
    /// For [`ClientInput::OnOrderSnapshot`] (both authoritative and non-authoritative), this is the
    /// venue's current reported cumulative quantity: if the order previously observed an
    /// `OnReplaced { resets_cum_baseline: true }`, the registry adds the stored `cum_baseline` to
    /// `cum_qty` to obtain lifetime executed quantity. For [`ClientInput::AdoptOrder`] and
    /// [`crate::client::ClientRegistry::export_order`], `cum_qty` is the lifetime total cumulative
    /// quantity (`cum_baseline` starts at `0` on adoption).
    pub cum_qty: Qty,
    /// Leaves quantity observed in the snapshot, if reported.
    pub leaves_qty: Option<Qty>,
    /// Average fill price observed in the snapshot, if reported.
    pub avg_px: Option<Price>,
    /// Causal observation boundary of the snapshot, if the source provides one.
    pub obs_boundary: Option<ObsBoundary>,
}

/// All 20 inputs accepted by [`crate::client::ClientRegistry::apply`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(clippy::large_enum_variant)]
#[non_exhaustive]
pub enum ClientInput {
    /// Local intent: send a new order to the venue.
    SendNew {
        /// Initial client order ID.
        cl_ord_id: ClOrdId,
        /// Opaque instrument or package ID.
        instrument_id: InstrumentId,
        /// Order side.
        side: Side,
        /// Order type.
        ord_type: OrdType,
        /// Time in force.
        tif: TimeInForce,
        /// Orthogonal execution instructions (`POST_ONLY`, `ALL_OR_NONE`).
        exec_inst: ExecInstFlags,
        /// Immutable command price scale (`0..=12`).
        term_price_scale: u8,
        /// Immutable command quantity scale (`0..=12`).
        term_qty_scale: u8,
        /// Requested order quantity (`> 0`).
        qty: NonZeroQty,
        /// Limit price (`Some` for `Limit`/`StopLimit`, optional cap/floor for `Pegged`).
        limit_px: Option<Price>,
        /// Stop price (`Some` for `Stop`/`StopLimit`, optional initial stop for trailing).
        stop_px: Option<Price>,
        /// Optional iceberg display quantity (`MaxFloor`).
        display_qty: Option<NonZeroQty>,
        /// Optional minimum execution quantity (`MinQty`).
        min_qty: Option<NonZeroQty>,
        /// Trailing or pegged price specification.
        price_spec: PriceSpec,
        /// Expiration timestamp (`Some` required for `Day`/`Gtd`; optional effective expiry for auctions).
        expire_at: Option<Timestamp>,
        /// Opaque caller metadata.
        user_data: UserData,
        /// Caller-supplied UTC timestamp (nanoseconds).
        ts: Timestamp,
    },
    /// Local intent: send a cancel request for an existing order.
    SendCancel {
        /// Request `ClOrdId` for the cancel.
        req_cl_ord_id: ClOrdId,
        /// Target order reference.
        target: OrderRef,
        /// Caller-supplied UTC timestamp (nanoseconds).
        ts: Timestamp,
    },
    /// Local intent: send a cancel/replace request for an acknowledged open order.
    SendReplace {
        /// Request `ClOrdId` for the replace.
        req_cl_ord_id: ClOrdId,
        /// Target order reference.
        target: OrderRef,
        /// Requested new quantity (`> 0`).
        new_qty: NonZeroQty,
        /// Tri-state update for limit price.
        new_limit_px: FieldUpdate<Price>,
        /// Tri-state update for stop price (must be `Keep` on trailing orders).
        new_stop_px: FieldUpdate<Price>,
        /// Tri-state update for expiration timestamp.
        new_expire_at: FieldUpdate<Timestamp>,
        /// Tri-state update for iceberg display quantity.
        new_display_qty: FieldUpdate<NonZeroQty>,
        /// Tri-state update for minimum execution quantity.
        new_min_qty: FieldUpdate<NonZeroQty>,
        /// Tri-state update for trailing/pegged price specification.
        new_price_spec: FieldUpdate<PriceSpec>,
        /// Caller-supplied UTC timestamp (nanoseconds).
        ts: Timestamp,
    },
    /// Local transport outcome: synchronous send failed before reaching the venue.
    SendFailed {
        /// Request `ClOrdId` whose send failed.
        req_cl_ord_id: ClOrdId,
        /// Local failure reason.
        reason: LocalRejectReason,
        /// Caller-supplied UTC timestamp (nanoseconds).
        ts: Timestamp,
    },
    /// Local transport outcome: delivery was ambiguous (socket drop / timeout).
    SendAmbiguous {
        /// Request `ClOrdId` whose delivery is uncertain.
        req_cl_ord_id: ClOrdId,
        /// Caller-supplied UTC timestamp (nanoseconds).
        ts: Timestamp,
    },
    /// Venue query reported the order was not found.
    OrderNotFound {
        /// Target order reference.
        target: OrderRef,
        /// Request `ClOrdId` queried.
        req_cl_ord_id: ClOrdId,
        /// `true` if the initial send completed before the query was issued.
        after_completed_send: bool,
        /// Causal observation boundary, if available.
        obs_boundary: Option<ObsBoundary>,
        /// Caller-supplied UTC timestamp (nanoseconds).
        ts: Timestamp,
    },
    /// Counterparty fact: new order acknowledged (`ExecType = '0'`).
    OnAckNew {
        /// Target order reference.
        target: OrderRef,
        /// Optional `ClOrdId` carried by the report.
        cl_ord_id: Option<ClOrdId>,
        /// Optional `VenueOrderId` carried by the report.
        venue_order_id: Option<VenueOrderId>,
        /// Optional causal observation boundary.
        obs_boundary: Option<ObsBoundary>,
        /// Caller-supplied UTC timestamp (nanoseconds).
        ts: Timestamp,
    },
    /// Counterparty fact: new order rejected (`ExecType = '8'`).
    OnRejectNew {
        /// Target order reference.
        target: OrderRef,
        /// Optional `ClOrdId`.
        cl_ord_id: Option<ClOrdId>,
        /// Optional `VenueOrderId`.
        venue_order_id: Option<VenueOrderId>,
        /// Optional causal observation boundary.
        obs_boundary: Option<ObsBoundary>,
        /// Standard reject reason.
        reason: OrdRejReason,
        /// Optional venue-specific numeric code.
        venue_code: i32,
        /// Caller-supplied UTC timestamp (nanoseconds).
        ts: Timestamp,
    },
    /// Counterparty fact: trade execution (`ExecType = 'F'`).
    ///
    /// `OnExecution` never closes an order (terminal closures are delivered via
    /// [`OnCanceled`](Self::OnCanceled), [`OnExpired`](Self::OnExpired),
    /// [`OnRejectNew`](Self::OnRejectNew), or [`OnOrderSnapshot`](Self::OnOrderSnapshot)).
    /// Accordingly, if `reported_leaves == Some(0)` arrives on an open order while effective
    /// cumulative quantity is still `< order_qty`, `ClientRegistry` discards the contradicting
    /// zero leaves, sets `needs_reconciliation = true`, and emits
    /// `ClientOutput::QueryOrder { reason: QueryReason::ReconciliationRequired }` across **all**
    /// `reported_status` values (including `None`, `Canceled`, `Expired`, `DoneForDay`, and
    /// `Filled`). Once latched, `needs_reconciliation` remains set — even across subsequent
    /// closing facts such as `OnCanceled` — until cleared by an authoritative
    /// [`OnOrderSnapshot`](Self::OnOrderSnapshot).
    OnExecution {
        /// Target order reference.
        target: OrderRef,
        /// Optional `ClOrdId`.
        cl_ord_id: Option<ClOrdId>,
        /// Optional `VenueOrderId`.
        venue_order_id: Option<VenueOrderId>,
        /// Optional causal observation boundary.
        obs_boundary: Option<ObsBoundary>,
        /// Execution report ID (`ExecId`).
        exec_id: ExecId,
        /// Executed quantity (`> 0`).
        last_qty: NonZeroQty,
        /// Execution price.
        last_px: Price,
        /// Optional venue-reported cumulative quantity.
        reported_cum: Option<Qty>,
        /// Optional venue-reported leaves quantity.
        reported_leaves: Option<Qty>,
        /// Optional venue-reported average fill price.
        reported_avg_px: Option<Price>,
        /// Optional raw FIX tag 39 status byte.
        reported_status: Option<ReportedStatus>,
        /// Optional alias segment for brokers that reset `CumQty` on replace.
        alias_segment: Option<ExtId>,
        /// Adapter warrant: this execution has never been applied and strictly follows
        /// the latest authoritative anchor/eviction boundary.
        freshness_proven: bool,
        /// Caller-supplied UTC timestamp (nanoseconds).
        ts: Timestamp,
    },
    /// Counterparty fact: order canceled (`ExecType = '4'`).
    OnCanceled {
        /// Target order reference.
        target: OrderRef,
        /// Optional `ClOrdId`.
        cl_ord_id: Option<ClOrdId>,
        /// Optional `VenueOrderId`.
        venue_order_id: Option<VenueOrderId>,
        /// Optional causal observation boundary.
        obs_boundary: Option<ObsBoundary>,
        /// Optional venue-reported cumulative quantity.
        reported_cum: Option<Qty>,
        /// Optional venue-reported leaves quantity.
        reported_leaves: Option<Qty>,
        /// Optional venue-reported average price.
        reported_avg_px: Option<Price>,
        /// Caller-supplied UTC timestamp (nanoseconds).
        ts: Timestamp,
    },
    /// Counterparty fact: order replaced (`ExecType = '5'`).
    OnReplaced {
        /// Target order reference.
        target: OrderRef,
        /// Optional `ClOrdId`.
        cl_ord_id: Option<ClOrdId>,
        /// Optional `VenueOrderId`.
        venue_order_id: Option<VenueOrderId>,
        /// Optional causal observation boundary.
        obs_boundary: Option<ObsBoundary>,
        /// Request `ClOrdId` being confirmed, or `None` for unsolicited replace.
        req_cl_ord_id: Option<ClOrdId>,
        /// `true` if the replace was unsolicited by the client.
        unsolicited: bool,
        /// Optional new `VenueOrderId` assigned by the broker (non-atomic swap).
        new_venue_order_id: Option<VenueOrderId>,
        /// New active order quantity (`> 0`).
        new_qty: NonZeroQty,
        /// Tri-state update for limit price (`Keep` = not reported by broker).
        new_limit_px: FieldUpdate<Price>,
        /// Tri-state update for stop price (`Keep` = not reported by broker).
        new_stop_px: FieldUpdate<Price>,
        /// Tri-state update for expiration timestamp (`Keep` = not reported by broker).
        new_expire_at: FieldUpdate<Timestamp>,
        /// Tri-state update for iceberg display quantity (`Keep` = not reported by broker).
        new_display_qty: FieldUpdate<NonZeroQty>,
        /// Tri-state update for minimum execution quantity (`Keep` = not reported by broker).
        new_min_qty: FieldUpdate<NonZeroQty>,
        /// Tri-state update for trailing/pegged price specification (`Keep` = not reported by broker).
        new_price_spec: FieldUpdate<PriceSpec>,
        /// `true` if the broker resets `CumQty` to `0` on the replacement order ID.
        resets_cum_baseline: bool,
        /// Caller-supplied UTC timestamp (nanoseconds).
        ts: Timestamp,
    },
    /// Counterparty fact: order expired (`ExecType = 'C'`).
    OnExpired {
        /// Target order reference.
        target: OrderRef,
        /// Optional `ClOrdId`.
        cl_ord_id: Option<ClOrdId>,
        /// Optional `VenueOrderId`.
        venue_order_id: Option<VenueOrderId>,
        /// Optional causal observation boundary.
        obs_boundary: Option<ObsBoundary>,
        /// Optional venue-reported cumulative quantity.
        reported_cum: Option<Qty>,
        /// Caller-supplied UTC timestamp (nanoseconds).
        ts: Timestamp,
    },
    /// Counterparty fact: cancel or cancel/replace rejected (`35=9`).
    OnCancelReject {
        /// Target order reference.
        target: OrderRef,
        /// Optional `ClOrdId`.
        cl_ord_id: Option<ClOrdId>,
        /// Optional `VenueOrderId`.
        venue_order_id: Option<VenueOrderId>,
        /// Optional causal observation boundary.
        obs_boundary: Option<ObsBoundary>,
        /// Request `ClOrdId` that was rejected.
        req_cl_ord_id: ClOrdId,
        /// Whether this rejects a cancel or cancel/replace.
        response_to: CxlRejResponseTo,
        /// Standard cancel reject reason.
        reason: CxlRejReason,
        /// Optional raw FIX tag 39 status byte.
        reported_status: Option<ReportedStatus>,
        /// Optional venue-specific numeric code.
        venue_code: i32,
        /// Caller-supplied UTC timestamp (nanoseconds).
        ts: Timestamp,
    },
    /// Counterparty fact: order restated (`ExecType = 'D'`).
    OnRestated {
        /// Target order reference.
        target: OrderRef,
        /// Optional `ClOrdId`.
        cl_ord_id: Option<ClOrdId>,
        /// Optional `VenueOrderId`.
        venue_order_id: Option<VenueOrderId>,
        /// Optional causal observation boundary.
        obs_boundary: Option<ObsBoundary>,
        /// Restatement reason.
        restatement_reason: ExecRestatementReason,
        /// `true` if this restatement signals trailing stop trigger activation.
        triggered: bool,
        /// Optional updated order quantity.
        new_qty: Option<NonZeroQty>,
        /// Optional updated limit price.
        new_limit_px: Option<Price>,
        /// Optional updated stop price.
        new_stop_px: Option<Price>,
        /// Tri-state update for iceberg display quantity.
        new_display_qty: FieldUpdate<NonZeroQty>,
        /// Tri-state update for minimum execution quantity.
        new_min_qty: FieldUpdate<NonZeroQty>,
        /// Tri-state update for trailing/pegged price specification.
        new_price_spec: FieldUpdate<PriceSpec>,
        /// Optional raw FIX tag 39 status byte.
        reported_status: Option<ReportedStatus>,
        /// Caller-supplied UTC timestamp (nanoseconds).
        ts: Timestamp,
    },
    /// Counterparty fact: trade cancel / bust (`ExecType = 'H'`).
    OnTradeCancel {
        /// Target order reference.
        target: OrderRef,
        /// Optional `ClOrdId`.
        cl_ord_id: Option<ClOrdId>,
        /// Optional `VenueOrderId`.
        venue_order_id: Option<VenueOrderId>,
        /// Optional causal observation boundary.
        obs_boundary: Option<ObsBoundary>,
        /// Unique report `ExecId`.
        exec_id: ExecId,
        /// Target execution ID being busted.
        exec_ref_id: ExecId,
        /// Optional broker revision number.
        rev_num: Option<u64>,
        /// Optional venue-reported cumulative quantity.
        reported_cum: Option<Qty>,
        /// Optional venue-reported leaves quantity.
        reported_leaves: Option<Qty>,
        /// Optional raw FIX tag 39 status byte.
        reported_status: Option<ReportedStatus>,
        /// Adapter warrant: strictly subsequent to latest anchor/eviction boundary.
        freshness_proven: bool,
        /// Adapter warrant: referenced ledger entry matches the active revision included in snapshot.
        predecessor_proven: bool,
        /// Caller-supplied UTC timestamp (nanoseconds).
        ts: Timestamp,
    },
    /// Counterparty fact: trade correct (`ExecType = 'G'`).
    OnTradeCorrect {
        /// Target order reference.
        target: OrderRef,
        /// Optional `ClOrdId`.
        cl_ord_id: Option<ClOrdId>,
        /// Optional `VenueOrderId`.
        venue_order_id: Option<VenueOrderId>,
        /// Optional causal observation boundary.
        obs_boundary: Option<ObsBoundary>,
        /// Unique report `ExecId`.
        exec_id: ExecId,
        /// Target execution ID being corrected.
        exec_ref_id: ExecId,
        /// Optional broker revision number.
        rev_num: Option<u64>,
        /// Corrected quantity (`> 0`).
        new_qty: NonZeroQty,
        /// Corrected price.
        new_px: Price,
        /// Optional venue-reported cumulative quantity.
        reported_cum: Option<Qty>,
        /// Optional venue-reported leaves quantity.
        reported_leaves: Option<Qty>,
        /// Optional raw FIX tag 39 status byte.
        reported_status: Option<ReportedStatus>,
        /// Adapter warrant: strictly subsequent to latest anchor/eviction boundary.
        freshness_proven: bool,
        /// Adapter warrant: referenced ledger entry matches the active revision included in snapshot.
        predecessor_proven: bool,
        /// Caller-supplied UTC timestamp (nanoseconds).
        ts: Timestamp,
    },
    /// Counterparty fact: order status snapshot (`ExecType = 'I'` or REST poll).
    OnOrderSnapshot {
        /// Target order reference.
        target: OrderRef,
        /// Optional `ClOrdId` carried by snapshot.
        cl_ord_id: Option<ClOrdId>,
        /// Optional `VenueOrderId` carried by snapshot.
        venue_order_id: Option<VenueOrderId>,
        /// Observed snapshot state.
        snapshot: OrderSnapshot,
        /// `true` if this snapshot is authoritative (REST/reconcile response).
        authoritative: bool,
        /// Adapter warrant: causally newer than all previously delivered facts/snapshots.
        cutover_proven: bool,
        /// Exact pending cancel request ID proven resolved by this snapshot, if any.
        resolved_cancel_req_id: Option<ClOrdId>,
        /// Exact pending replace request ID proven refused/resolved without rotation, if any.
        resolved_replace_req_id: Option<ClOrdId>,
        /// Caller-supplied UTC timestamp (nanoseconds).
        ts: Timestamp,
    },
    /// Adopts a pre-existing broker order as a new authoritative anchor (`history_incomplete = true`).
    ///
    /// # Cumulative Baseline Handover (`resets_cum_baseline`)
    /// Under C ABI `1.0` and Replay Schema `v4`, [`OrderSnapshot`] carries lifetime total
    /// `cum_qty` without a separate `cum_baseline` field, so `AdoptOrder` initializes
    /// `cum_baseline = 0` and sets `cum_accounted = cum_reported = snapshot.cum_qty`.
    /// If the venue previously reset its `CumQty` counter on a replace
    /// (`OnReplaced { resets_cum_baseline: true }`) after pre-reset cumulative quantity `B`,
    /// the host must either normalize subsequent broker-reported `reported_cum` /
    /// `OrderSnapshot.cum_qty` values by adding `B` before feeding them to the adopting
    /// registry, or adopt the post-replace segment with the venue's post-replace
    /// `order_qty` and `cum_qty` (excluding `B`).
    /// # Pending Requests and Reconciliation State
    /// Under C ABI `1.0` and Replay Schema `v4`, [`OrderSnapshot`] does not carry in-flight
    /// `pending_cancel` / `pending_replace` slots or the `needs_reconciliation` flag.
    /// `AdoptOrder` initializes `pending_cancel = None`, `pending_replace = None`, and
    /// `needs_reconciliation = false` (unless the snapshot itself has a zero-leaves
    /// contradiction). When handing over an order via [`crate::client::ClientRegistry::export_order`],
    /// resolve any pending requests and open reconciliations first (or re-query after adoption).
    AdoptOrder {
        /// Optional `ClOrdId` (at least one of `cl_ord_id` or `venue_order_id` must be `Some`).
        cl_ord_id: Option<ClOrdId>,
        /// Optional `VenueOrderId`.
        venue_order_id: Option<VenueOrderId>,
        /// Opaque instrument or package ID.
        instrument_id: InstrumentId,
        /// Authoritative broker snapshot.
        snapshot: OrderSnapshot,
        /// Opaque caller metadata.
        user_data: UserData,
        /// Caller-supplied UTC timestamp (nanoseconds).
        ts: Timestamp,
    },
    /// Host timer callback checking whether an order's deadline is overdue (query-only).
    ClientTimer {
        /// Order handle.
        key: OrderKey,
        /// Armed deadline revision.
        deadline_rev: DeadlineRev,
        /// Current caller-supplied UTC timestamp (nanoseconds).
        now: Timestamp,
    },
    /// Purges a terminal order and discards its aliases, ledger, and seen reports.
    ClientPurge {
        /// Order handle.
        key: OrderKey,
        /// Explicit confirmation required (`true`).
        confirm_discard_history: bool,
        /// Caller-supplied UTC timestamp (nanoseconds).
        ts: Timestamp,
    },
}
