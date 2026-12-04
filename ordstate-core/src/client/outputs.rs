//! Unified tagged outputs (effects, notifications, anomalies) emitted by [`crate::client::ClientRegistry`].

use crate::types::enums::{
    ClosureSource, ClosureState, OrdType, QueryReason, ReconcileReason, Side, TimeInForce,
};
use crate::types::fixed::{Price, Qty};
use crate::types::ids::{ClOrdId, ExecId, ExtId, InstrumentId, OrderKey, VenueOrderId};
use crate::types::modifiers::{EventTerms, ReplaceTerms};
use crate::types::time::{DeadlineRev, Timestamp};

/// Exact byte size of `ordstate_event_terms_t` written into the C ABI byte arena.
pub const CLIENT_EVENT_TERMS_ARENA_BYTES: usize = 144;
/// Exact byte size of `ordstate_replace_terms_t` written into the C ABI byte arena.
pub const CLIENT_REPLACE_TERMS_ARENA_BYTES: usize = 152;

/// Tagged output emitted by [`crate::client::ClientRegistry::apply`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(clippy::large_enum_variant)]
#[non_exhaustive]
pub enum ClientOutput {
    // --- Effects ---
    /// Effect: transmit a new order to the venue.
    SendNewOrder {
        /// Allocated order handle.
        order_key: OrderKey,
        /// Client order ID.
        cl_ord_id: ClOrdId,
        /// Instrument or package ID.
        instrument_id: InstrumentId,
        /// Order side.
        side: Side,
        /// Order type.
        ord_type: OrdType,
        /// Time in force.
        tif: TimeInForce,
        /// Immutable command price scale.
        term_price_scale: u8,
        /// Immutable command quantity scale.
        term_qty_scale: u8,
        /// Order quantity.
        qty: Qty,
        /// Optional limit price.
        limit_px: Option<Price>,
        /// Optional stop price.
        stop_px: Option<Price>,
        /// Optional expiration timestamp.
        expire_at: Option<Timestamp>,
        /// Immutable event-scoped order terms.
        event_terms: EventTerms,
    },
    /// Effect: transmit a cancel request to the venue.
    SendCancelRequest {
        /// Order handle.
        order_key: OrderKey,
        /// Cancel request `ClOrdId`.
        req_cl_ord_id: ClOrdId,
        /// Active `OrigClOrdId`.
        orig_cl_ord_id: ClOrdId,
        /// Venue order ID, if known.
        venue_order_id: Option<VenueOrderId>,
    },
    /// Effect: transmit a cancel/replace request to the venue.
    SendReplaceRequest {
        /// Order handle.
        order_key: OrderKey,
        /// Replace request `ClOrdId`.
        req_cl_ord_id: ClOrdId,
        /// Active `OrigClOrdId`.
        orig_cl_ord_id: ClOrdId,
        /// Venue order ID, if known.
        venue_order_id: Option<VenueOrderId>,
        /// Immutable command price scale.
        term_price_scale: u8,
        /// Immutable command quantity scale.
        term_qty_scale: u8,
        /// Requested new quantity.
        new_qty: Qty,
        /// Tri-state replace intent terms.
        replace_terms: ReplaceTerms,
    },
    /// Effect: schedule a host timer.
    ScheduleTimer {
        /// Order handle.
        order_key: OrderKey,
        /// Armed deadline revision.
        deadline_rev: DeadlineRev,
        /// Expiration timestamp (UTC nanoseconds).
        expire_at: Timestamp,
    },
    /// Effect: cancel a previously scheduled host timer.
    CancelTimer {
        /// Order handle.
        order_key: OrderKey,
        /// Deadline revision being canceled.
        deadline_rev: DeadlineRev,
    },
    /// Effect: query the venue for an authoritative order snapshot.
    QueryOrder {
        /// Order handle.
        order_key: OrderKey,
        /// Reason the query was triggered.
        reason: QueryReason,
    },

    // --- Notifications ---
    /// Notification: order was acknowledged by the venue.
    OrderAcked {
        /// Order handle.
        order_key: OrderKey,
        /// Venue order ID, if present.
        venue_order_id: Option<VenueOrderId>,
    },
    /// Notification: execution print was applied to the ledger.
    ExecutionApplied {
        /// Order handle.
        order_key: OrderKey,
        /// Execution report ID.
        exec_id: ExecId,
        /// Executed quantity.
        qty: Qty,
        /// Execution price.
        px: Price,
    },
    /// Notification: previously applied execution was busted.
    ExecutionBusted {
        /// Order handle.
        order_key: OrderKey,
        /// Bust report ID.
        exec_id: ExecId,
        /// Busted execution ID.
        exec_ref_id: ExecId,
    },
    /// Notification: previously applied execution was corrected.
    ExecutionCorrected {
        /// Order handle.
        order_key: OrderKey,
        /// Correction report ID.
        exec_id: ExecId,
        /// Target execution ID.
        exec_ref_id: ExecId,
        /// Corrected quantity.
        new_qty: Qty,
        /// Corrected price.
        new_px: Price,
    },
    /// Notification: authoritative snapshot adjusted `cum_accounted` by signed `delta_qty`.
    LevelAdjusted {
        /// Order handle.
        order_key: OrderKey,
        /// Signed delta (`snapshot.cum_qty - prev_cum_accounted`) at `qty_scale`.
        delta_qty: i64,
        /// Decimal scale of `delta_qty`.
        qty_scale: u8,
        /// Reported average price from snapshot, if provided.
        reported_avg_px: Option<Price>,
    },
    /// Notification: order terms converged from a broker restatement, replace, or snapshot.
    TermsConverged {
        /// Order handle.
        order_key: OrderKey,
        /// Active order quantity.
        order_qty: Qty,
        /// Active limit price.
        limit_px: Option<Price>,
        /// Active stop price.
        stop_px: Option<Price>,
        /// Active expiration timestamp.
        expire_at: Option<Timestamp>,
    },
    /// Notification: a `LocalInference` closure was reversed by an authoritative venue fact.
    LocalClosureReversed {
        /// Order handle.
        order_key: OrderKey,
    },
    /// Notification: order entered a non-fill closed state.
    OrderClosed {
        /// Order handle.
        order_key: OrderKey,
        /// Closed state (`Rejected`, `Canceled`, `Expired`).
        closure: ClosureState,
        /// Closure provenance.
        closure_source: ClosureSource,
    },
    /// Notification: pre-existing broker order was adopted.
    OrderAdopted {
        /// Allocated order handle.
        order_key: OrderKey,
    },
    /// Notification: terminal order was purged.
    OrderPurged {
        /// Purged order handle.
        order_key: OrderKey,
    },

    // --- Anomalies ---
    /// Anomaly: cumulative executed/accounted quantity exceeded `order_qty`.
    Overfill {
        /// Order handle.
        order_key: OrderKey,
        /// Cumulative quantity.
        cum_qty: Qty,
        /// Active order quantity.
        order_qty: Qty,
    },
    /// Anomaly: venue-reported `CumQty` exceeded `cum_accounted`.
    Gap {
        /// Order handle.
        order_key: OrderKey,
        /// Missing quantity (`cum_reported - cum_accounted`).
        missing_qty: Qty,
    },
    /// Anomaly: counterparty reported a FIX tag 39 status outside the core 9-status set.
    UnsupportedStatus {
        /// Order handle.
        order_key: OrderKey,
        /// Raw FIX tag 39 ASCII byte.
        fix_byte: u8,
    },
    /// Anomaly: checked widening overflowed while applying a broker fact.
    NumericOverflow {
        /// Order handle.
        order_key: OrderKey,
    },
    /// Anomaly: order requires out-of-band reconciliation.
    ReconciliationRequired {
        /// Order handle.
        order_key: OrderKey,
        /// Reason reconciliation was triggered.
        reason: ReconcileReason,
    },
    /// Anomaly: execution arrived on an already `VenueFact`-closed order.
    LateFillAfterClose {
        /// Order handle.
        order_key: OrderKey,
        /// Late execution ID.
        exec_id: ExecId,
    },
    /// Anomaly: client alias index had no room to bind an incoming alias.
    AliasCapacityExceeded {
        /// Order handle.
        order_key: OrderKey,
    },
    /// Anomaly: incoming fact carried an alias already bound to a different live order.
    AliasCollision {
        /// Order handle targeted by the fact.
        order_key: OrderKey,
        /// Different live order holding the colliding alias.
        colliding_order_key: OrderKey,
        /// Colliding identifier bytes.
        colliding_id: ExtId,
    },
    /// Anomaly: broker fact carried unknown `ExecInstFlags` bits outside `KNOWN_MASK`.
    UnknownExecInst {
        /// Order handle.
        order_key: OrderKey,
        /// Raw `ExecInstFlags` bitmask reported by the broker.
        raw_bits: u32,
    },
    /// Anomaly: an `ALL_OR_NONE` order closed with a partial fill.
    AllOrNonePartialClosure {
        /// Order handle.
        order_key: OrderKey,
        /// Effective cumulative quantity at closure.
        cum_qty: Qty,
        /// Active order quantity.
        order_qty: Qty,
    },
    /// Anomaly: broker fact carried terms that violate the command validation matrix for `OrdType`.
    InvalidTermsForOrdType {
        /// Order handle.
        order_key: OrderKey,
    },
}

impl ClientOutput {
    /// Returns `true` if this output is an external side effect suppressed during replay.
    #[inline]
    #[must_use]
    pub const fn is_side_effect(&self) -> bool {
        matches!(
            self,
            Self::SendNewOrder { .. }
                | Self::SendCancelRequest { .. }
                | Self::SendReplaceRequest { .. }
                | Self::ScheduleTimer { .. }
                | Self::CancelTimer { .. }
                | Self::QueryOrder { .. }
        )
    }

    /// Returns the exact number of byte-arena bytes required by this output in the C ABI.
    #[inline]
    #[must_use]
    pub const fn arena_bytes(&self) -> usize {
        match self {
            Self::SendNewOrder {
                cl_ord_id,
                instrument_id,
                ..
            } => cl_ord_id.len() + instrument_id.len() + CLIENT_EVENT_TERMS_ARENA_BYTES,
            Self::SendCancelRequest {
                req_cl_ord_id,
                orig_cl_ord_id,
                venue_order_id,
                ..
            } => {
                let mut total = req_cl_ord_id.len() + orig_cl_ord_id.len();
                if let Some(v) = venue_order_id {
                    total += v.len();
                }
                total
            }
            Self::SendReplaceRequest {
                req_cl_ord_id,
                orig_cl_ord_id,
                venue_order_id,
                ..
            } => {
                let mut total =
                    req_cl_ord_id.len() + orig_cl_ord_id.len() + CLIENT_REPLACE_TERMS_ARENA_BYTES;
                if let Some(v) = venue_order_id {
                    total += v.len();
                }
                total
            }
            Self::OrderAcked { venue_order_id, .. } => match venue_order_id {
                Some(v) => v.len(),
                None => 0,
            },
            Self::ExecutionApplied { exec_id, .. } | Self::LateFillAfterClose { exec_id, .. } => {
                exec_id.len()
            }
            Self::ExecutionBusted {
                exec_id,
                exec_ref_id,
                ..
            }
            | Self::ExecutionCorrected {
                exec_id,
                exec_ref_id,
                ..
            } => exec_id.len() + exec_ref_id.len(),
            Self::AliasCollision { colliding_id, .. } => colliding_id.len(),
            Self::ScheduleTimer { .. }
            | Self::CancelTimer { .. }
            | Self::QueryOrder { .. }
            | Self::LevelAdjusted { .. }
            | Self::TermsConverged { .. }
            | Self::LocalClosureReversed { .. }
            | Self::OrderClosed { .. }
            | Self::OrderAdopted { .. }
            | Self::OrderPurged { .. }
            | Self::Overfill { .. }
            | Self::Gap { .. }
            | Self::UnsupportedStatus { .. }
            | Self::NumericOverflow { .. }
            | Self::ReconciliationRequired { .. }
            | Self::AliasCapacityExceeded { .. }
            | Self::UnknownExecInst { .. }
            | Self::AllOrNonePartialClosure { .. }
            | Self::InvalidTermsForOrdType { .. } => 0,
        }
    }
}
