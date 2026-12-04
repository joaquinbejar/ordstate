//! Unified tagged outputs emitted by [`crate::venue::VenueRegistry`].

use crate::types::enums::{
    CxlRejReason, CxlRejResponseTo, ExecRestatementReason, ExecType, OrdRejReason, OrdStatus,
};
use crate::types::fixed::{Price, Qty};
use crate::types::ids::{ClOrdId, ExecId, OrderKey, VenueOrderId};
use crate::types::modifiers::EventTerms;
use crate::types::time::{DeadlineRev, Timestamp};

/// Exact byte size of `ordstate_event_terms_t` written into the C ABI byte arena.
pub const EVENT_TERMS_ARENA_BYTES: usize = 144;

/// Kind of pending request staged by a client command.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum RequestKind {
    /// Cancel request (`35=F`).
    Cancel = 0,
    /// Cancel/replace request (`35=G`).
    Replace = 1,
}

/// Tagged output emitted by [`crate::venue::VenueRegistry::apply`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(clippy::large_enum_variant)]
#[non_exhaustive]
pub enum VenueOutput {
    /// Effect: emit an execution report (`35=8`) to the counterparty.
    EmitExecReport {
        /// Order handle (`None` when rejected before slot allocation).
        order_key: Option<OrderKey>,
        /// Projected `OrdStatus` (tag 39).
        ord_status: OrdStatus,
        /// Report `ExecType` (tag 150).
        exec_type: ExecType,
        /// Optional venue-specific numeric code.
        venue_code: i32,
        /// Reject reason when `exec_type == Rejected`.
        ord_rej_reason: Option<OrdRejReason>,
        /// Restatement reason when `exec_type == Restated`.
        restatement_reason: Option<ExecRestatementReason>,
        /// Fill quantity delta (`Qty::ZERO` for non-fill reports).
        last_qty: Qty,
        /// Fill price (`0` for non-fill reports).
        last_px: Price,
        /// Cumulative executed quantity.
        cum_qty: Qty,
        /// Remaining leaves quantity.
        leaves_qty: Qty,
        /// Average fill price, if defined.
        avg_px: Option<Price>,
        /// Execution report ID (tag 17).
        exec_id: ExecId,
        /// Referenced execution ID (tag 19) for busts/corrects.
        exec_ref_id: Option<ExecId>,
        /// Active or rejected `ClOrdId` (tag 11).
        cl_ord_id: ClOrdId,
        /// Original `ClOrdId` (tag 41) when applicable.
        orig_cl_ord_id: Option<ClOrdId>,
        /// Venue-assigned order ID (tag 37), if assigned.
        venue_order_id: Option<VenueOrderId>,
        /// Immutable event-scoped order terms (`None` only when rejected before slot allocation).
        event_terms: Option<EventTerms>,
    },
    /// Effect: emit an order cancel reject (`35=9`) to the counterparty.
    EmitCancelReject {
        /// Order handle (`None` for unknown order).
        order_key: Option<OrderKey>,
        /// Projected `OrdStatus` (tag 39).
        ord_status: OrdStatus,
        /// Optional venue-specific numeric code.
        venue_code: i32,
        /// Rejected request `ClOrdId` (tag 11).
        cl_ord_id: ClOrdId,
        /// Original `ClOrdId` (tag 41).
        orig_cl_ord_id: ClOrdId,
        /// Venue-assigned order ID (tag 37), if known.
        venue_order_id: Option<VenueOrderId>,
        /// Whether this rejects a cancel or cancel/replace.
        response_to: CxlRejResponseTo,
        /// Standard cancel reject reason (tag 102).
        cxl_rej_reason: CxlRejReason,
    },
    /// Effect: schedule a host timer for `(order_key, deadline_rev)` at `expire_at`.
    ScheduleTimer {
        /// Order handle.
        order_key: OrderKey,
        /// Deadline revision.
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
    /// Notification: new client order was staged awaiting engine admission.
    OrderStaged {
        /// Allocated order handle.
        order_key: OrderKey,
    },
    /// Notification: client cancel or replace request was staged awaiting engine decision.
    RequestStaged {
        /// Target order handle.
        order_key: OrderKey,
        /// Staged request `ClOrdId`.
        req_cl_ord_id: ClOrdId,
        /// Whether this is a cancel or replace request.
        req_kind: RequestKind,
    },
    /// Notification: stop or stop-limit order was triggered.
    StopTriggered {
        /// Order handle.
        order_key: OrderKey,
    },
    /// Notification: order timer is due and awaits `EngineExpire`.
    ExpiryDue {
        /// Order handle.
        order_key: OrderKey,
        /// Matching deadline revision.
        deadline_rev: DeadlineRev,
    },
    /// Notification: order snapshot was imported as a new venue authority anchor.
    OrderImported {
        /// Allocated order handle.
        order_key: OrderKey,
    },
    /// Notification: terminal order was purged.
    OrderPurged {
        /// Purged order handle.
        order_key: OrderKey,
    },
}

impl VenueOutput {
    /// Returns `true` if this output is an external side effect that must be
    /// suppressed during input-log replay.
    #[inline]
    #[must_use]
    pub const fn is_side_effect(&self) -> bool {
        matches!(
            self,
            Self::EmitExecReport { .. }
                | Self::EmitCancelReject { .. }
                | Self::ScheduleTimer { .. }
                | Self::CancelTimer { .. }
        )
    }

    /// Returns the exact number of byte-arena bytes required by this output in the C ABI.
    #[inline]
    #[must_use]
    pub const fn arena_bytes(&self) -> usize {
        match self {
            Self::EmitExecReport {
                exec_id,
                exec_ref_id,
                cl_ord_id,
                orig_cl_ord_id,
                venue_order_id,
                event_terms,
                ..
            } => {
                let mut total = exec_id.len() + cl_ord_id.len();
                if let Some(r) = exec_ref_id {
                    total += r.len();
                }
                if let Some(o) = orig_cl_ord_id {
                    total += o.len();
                }
                if let Some(v) = venue_order_id {
                    total += v.len();
                }
                if event_terms.is_some() {
                    total += EVENT_TERMS_ARENA_BYTES;
                }
                total
            }
            Self::EmitCancelReject {
                cl_ord_id,
                orig_cl_ord_id,
                venue_order_id,
                ..
            } => {
                let mut total = cl_ord_id.len() + orig_cl_ord_id.len();
                if let Some(v) = venue_order_id {
                    total += v.len();
                }
                total
            }
            Self::RequestStaged { req_cl_ord_id, .. } => req_cl_ord_id.len(),
            Self::ScheduleTimer { .. }
            | Self::CancelTimer { .. }
            | Self::OrderStaged { .. }
            | Self::StopTriggered { .. }
            | Self::ExpiryDue { .. }
            | Self::OrderImported { .. }
            | Self::OrderPurged { .. } => 0,
        }
    }
}
