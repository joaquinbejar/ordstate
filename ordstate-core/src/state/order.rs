//! Orthogonal product state (`OrderState`), read-only `OrderView`, and total
//! 9-value `OrdStatus` projection.

use crate::error::MathError;
use crate::types::enums::{
    AckState, ClosureSource, ClosureState, OrdStatus, OrdType, Side, TimeInForce,
};
use crate::types::fixed::{Price, Qty, RawNotional, RawPrice, RawQty, avg_px_half_even, pow10_i64};
use crate::types::ids::{ClOrdId, InstrumentId, ObsBoundary, OrderKey, UserData, VenueOrderId};
use crate::types::modifiers::{EventTerms, ExecInstFlags, FieldUpdate, PriceSpec};
use crate::types::time::{DeadlineRev, Timestamp};

/// In-flight cancel request (at most 1 per order in v1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PendingCancel {
    /// Request `ClOrdId` (FIX tag 11) of the pending cancel.
    pub req_cl_ord_id: ClOrdId,
}

/// In-flight cancel/replace request (at most 1 per order in v0.2).
///
/// Optional fields are stored as unresolved [`FieldUpdate`]s and resolved against
/// live [`OrderState`] at `EngineAcceptReplace` commit time so concurrent
/// `EngineRestate` or `EngineTriggerStop` updates are never overwritten.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PendingReplace {
    /// Request `ClOrdId` (FIX tag 11) of the pending replace.
    pub req_cl_ord_id: ClOrdId,
    /// Requested order quantity at the order's immutable `term_qty_scale`.
    pub new_qty: RawQty,
    /// Tri-state update for limit price at `term_price_scale`.
    pub new_limit_px: FieldUpdate<RawPrice>,
    /// Tri-state update for stop price at `term_price_scale`.
    pub new_stop_px: FieldUpdate<RawPrice>,
    /// Tri-state update for expiration timestamp.
    pub new_expire_at: FieldUpdate<Timestamp>,
    /// Tri-state update for iceberg display quantity at `term_qty_scale`.
    pub new_display_qty: FieldUpdate<RawQty>,
    /// Tri-state update for minimum execution quantity at `term_qty_scale`.
    pub new_min_qty: FieldUpdate<RawQty>,
    /// Tri-state update for trailing/pegged price specification.
    pub new_price_spec: FieldUpdate<PriceSpec>,
}

/// Orthogonal internal order state shared by venue and client registries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OrderState {
    // --- Lifecycle ---
    /// Venue acknowledgement state.
    pub ack: AckState,
    /// Non-fill closure state.
    pub closure: ClosureState,
    /// Provenance of a non-fill closure (`None` when `closure == Open`).
    pub closure_source: Option<ClosureSource>,

    // --- Terms ---
    /// Opaque instrument or package identifier (65 bytes inline).
    pub instrument_id: InstrumentId,
    /// Order side.
    pub side: Side,
    /// Order type.
    pub ord_type: OrdType,
    /// Time in force.
    pub tif: TimeInForce,
    /// Immutable command price scale fixed at admission (`0..=12`).
    pub term_price_scale: u8,
    /// Immutable command quantity scale fixed at admission (`0..=12`).
    pub term_qty_scale: u8,
    /// Accepted broker-reported price scale (`>= term_price_scale`).
    pub accepted_price_scale: u8,
    /// Accepted broker-reported quantity scale (`>= term_qty_scale`).
    pub accepted_qty_scale: u8,
    /// Active order quantity at `accepted_qty_scale`.
    pub order_qty: RawQty,
    /// Active limit price at `accepted_price_scale`.
    pub limit_px: Option<RawPrice>,
    /// Active stop price at `accepted_price_scale`.
    pub stop_px: Option<RawPrice>,
    /// Optional expiration timestamp (required for `Day` and `Gtd`).
    pub expire_at: Option<Timestamp>,
    /// Monotonic timer deadline revision (`1` when armed).
    pub deadline_rev: DeadlineRev,
    /// Whether a `Stop`, `StopLimit`, `TrailingStop`, or `TrailingStopLimit` order has triggered.
    pub is_triggered: bool,
    /// Immutable orthogonal execution instructions (`POST_ONLY`, `ALL_OR_NONE`).
    pub exec_inst: ExecInstFlags,
    /// Optional iceberg display quantity (`MaxFloor`) at `accepted_qty_scale`.
    pub display_qty: Option<RawQty>,
    /// Optional minimum execution quantity (`MinQty`) at `accepted_qty_scale`.
    pub min_qty: Option<RawQty>,
    /// Mutually exclusive trailing or pegged price specification.
    pub price_spec: PriceSpec,
    /// Monotonic per-order `EngineRestate` revision (`0` before any restatement).
    pub last_restate_rev: u64,

    // --- Accounting ---
    /// Accounting price scale (`>= term_price_scale`).
    pub acct_price_scale: u8,
    /// Accounting quantity scale (`>= term_qty_scale`).
    pub acct_qty_scale: u8,
    /// Exact sum of active (non-busted) ledger executions at `acct_qty_scale`.
    pub cum_executed: RawQty,
    /// Signed net adjustment applied by authoritative snapshots at `acct_qty_scale`.
    pub cum_adjustments: i64,
    /// Downstream-accounted cumulative quantity (`cum_executed + cum_adjustments`) at `acct_qty_scale`.
    pub cum_accounted: RawQty,
    /// Exact sum of active `qty * px` at `acct_price_scale + acct_qty_scale`.
    pub notional: RawNotional,
    /// Latest causally ordered venue-reported cumulative quantity at `acct_qty_scale`.
    pub cum_reported: RawQty,
    /// Latest causally ordered venue-reported leaves quantity at `acct_qty_scale`.
    pub reported_leaves: Option<RawQty>,
    /// Latest venue-reported average fill price (used when `cum_adjustments != 0`).
    pub reported_avg_px: Option<Price>,

    // --- Pending requests ---
    /// In-flight cancel slot (at most 1).
    pub pending_cancel: Option<PendingCancel>,
    /// In-flight replace slot (at most 1).
    pub pending_replace: Option<PendingReplace>,

    // --- Watermarks & reconciliation ---
    /// Whether the order requires out-of-band reconciliation.
    pub needs_reconciliation: bool,
    /// Latched `true` after an authoritative snapshot, adoption, import, or ledger eviction.
    pub history_incomplete: bool,
    /// Latched `true` when a boundaryless authoritative anchor occurred since last bounded cutover.
    pub unbounded_anchor: bool,
    /// `true` when the order was created via `AdoptOrder` (unknown initial `exec_inst` may be filled once).
    pub(crate) adopted: bool,
    /// Latched `true` after a snapshot `exec_inst` conflict has already been reported once.
    pub(crate) exec_inst_conflict_reported: bool,
    /// Latched `true` when an applied execution/adjustment since the last bounded authoritative
    /// anchor was non-contiguous, cross-epoch, or boundaryless, so `export_order` must emit
    /// `obs_boundary: None` instead of certifying unobserved sequence numbers (#136).
    pub(crate) export_boundary_uncertified: bool,
    /// Authoritative snapshot inclusion boundary.
    pub cutover: Option<ObsBoundary>,
    /// Watermark of the latest applied execution or correction.
    pub last_exec_boundary: Option<ObsBoundary>,
    /// Watermark of the latest lifecycle/cumulative observation.
    pub last_lifecycle_boundary: Option<ObsBoundary>,
    /// Watermark of the latest order terms update.
    pub last_terms_boundary: Option<ObsBoundary>,
    /// Watermark of the latest snapshot.
    pub last_snapshot_boundary: Option<ObsBoundary>,
    /// Observation boundary of the latest `OnReplaced { resets_cum_baseline: true }` (#161).
    pub cum_baseline_reset_boundary: Option<ObsBoundary>,

    // --- Identity & caller metadata ---
    /// Currently active `ClOrdId`.
    pub active_cl_ord_id: ClOrdId,
    /// Currently active `VenueOrderId` (if assigned).
    pub active_venue_order_id: Option<VenueOrderId>,
    /// Cumulative quantity baseline for brokers that reset `CumQty` on replace.
    pub cum_baseline: RawQty,
    /// Opaque caller metadata.
    pub user_data: UserData,
}

impl OrderState {
    /// Computes the order's effective cumulative and leaves quantities on the **venue** side.
    #[inline]
    #[must_use]
    pub fn venue_effective_quantities(&self) -> (RawQty, RawQty) {
        let cum = self.cum_executed;
        let leaves = if self.closure.is_closed() {
            RawQty::ZERO
        } else {
            self.order_qty.checked_sub(cum).unwrap_or(RawQty::ZERO)
        };
        (cum, leaves)
    }

    /// Computes the order's effective cumulative and leaves quantities on the **client** side.
    ///
    /// Quantities are returned at `acct_qty_scale`.
    #[inline]
    #[must_use]
    pub fn client_effective_quantities(&self) -> (RawQty, RawQty) {
        let effective_cum = if self.history_incomplete {
            self.cum_accounted
        } else if self.cum_executed >= self.cum_reported {
            self.cum_executed
        } else {
            self.cum_reported
        };

        let effective_leaves = if self.closure.is_closed() {
            RawQty::ZERO
        } else if let Some(rep_leaves) = self.reported_leaves {
            rep_leaves
        } else if self.acct_qty_scale >= self.accepted_qty_scale {
            let delta = self.acct_qty_scale - self.accepted_qty_scale;
            let factor = crate::types::fixed::pow10_i128(delta).unwrap_or(1);
            let order_qty_128 = i128::from(self.order_qty.get()) * factor;
            let cum_128 = i128::from(effective_cum.get());
            if order_qty_128 > cum_128 {
                let diff = order_qty_128 - cum_128;
                RawQty(i64::try_from(diff).unwrap_or(i64::MAX))
            } else {
                RawQty::ZERO
            }
        } else {
            let delta = self.accepted_qty_scale - self.acct_qty_scale;
            let factor = crate::types::fixed::pow10_i128(delta).unwrap_or(1);
            let order_qty_128 = i128::from(self.order_qty.get());
            let cum_128 = i128::from(effective_cum.get()) * factor;
            if order_qty_128 > cum_128 {
                let diff = order_qty_128 - cum_128;
                // Ceiling division so any positive fractional remainder stays > 0 at
                // `acct_qty_scale` and never misprojects an open order as `Filled`.
                let ceil_at_acct = (diff + factor - 1) / factor;
                RawQty(i64::try_from(ceil_at_acct).unwrap_or(i64::MAX))
            } else {
                RawQty::ZERO
            }
        };

        (effective_cum, effective_leaves)
    }

    /// Computes the exact effective leaves quantity as a scaled [`Qty`] on the **client** side.
    ///
    /// Consistently uses `max(acct_qty_scale, accepted_qty_scale)` across all branches (closed,
    /// `reported_leaves`, and computed `order_qty - effective_cum`) so `OrderView.leaves_qty` does
    /// not flip decimal scale between calls when `accepted_qty_scale > acct_qty_scale` (#161).
    /// Falls back to `acct_qty_scale` only if widening to `accepted_qty_scale` would overflow `i64`.
    #[inline]
    #[must_use]
    pub fn client_effective_leaves_qty(&self) -> Qty {
        let leaves_scale = self.acct_qty_scale.max(self.accepted_qty_scale);
        if self.closure.is_closed() {
            return Qty::try_new(0, leaves_scale).unwrap_or(Qty::ZERO);
        }
        if let Some(rep_leaves) = self.reported_leaves {
            if self.accepted_qty_scale > self.acct_qty_scale {
                let delta = self.accepted_qty_scale - self.acct_qty_scale;
                if let Ok(widened) = rep_leaves.checked_widen(delta) {
                    return Qty::try_new(widened.get(), self.accepted_qty_scale)
                        .unwrap_or(Qty::ZERO);
                }
            }
            return Qty::try_new(rep_leaves.get(), self.acct_qty_scale).unwrap_or(Qty::ZERO);
        }
        let (effective_cum, _) = self.client_effective_quantities();
        if self.acct_qty_scale >= self.accepted_qty_scale {
            let delta = self.acct_qty_scale - self.accepted_qty_scale;
            let factor = crate::types::fixed::pow10_i128(delta).unwrap_or(1);
            let order_qty_128 = i128::from(self.order_qty.get()) * factor;
            let cum_128 = i128::from(effective_cum.get());
            let raw = if order_qty_128 > cum_128 {
                let diff = order_qty_128 - cum_128;
                i64::try_from(diff).unwrap_or(i64::MAX)
            } else {
                0
            };
            Qty::try_new(raw, self.acct_qty_scale).unwrap_or(Qty::ZERO)
        } else {
            let delta = self.accepted_qty_scale - self.acct_qty_scale;
            let factor = crate::types::fixed::pow10_i128(delta).unwrap_or(1);
            let order_qty_128 = i128::from(self.order_qty.get());
            let cum_128 = i128::from(effective_cum.get()) * factor;
            if order_qty_128 > cum_128 {
                let diff = order_qty_128 - cum_128;
                if let Ok(exact) = i64::try_from(diff) {
                    Qty::try_new(exact, self.accepted_qty_scale).unwrap_or(Qty::ZERO)
                } else {
                    let ceil_at_acct = (diff + factor - 1) / factor;
                    let raw = i64::try_from(ceil_at_acct).unwrap_or(i64::MAX);
                    Qty::try_new(raw, self.acct_qty_scale).unwrap_or(Qty::ZERO)
                }
            } else {
                Qty::try_new(0, self.accepted_qty_scale).unwrap_or(Qty::ZERO)
            }
        }
    }

    /// Returns `order_qty` scaled to `acct_qty_scale` if `acct_qty_scale >= accepted_qty_scale`,
    /// or `None` on overflow or if `accepted_qty_scale > acct_qty_scale`.
    #[inline]
    #[must_use]
    pub fn order_qty_at_acct_scale(&self) -> Option<RawQty> {
        if self.acct_qty_scale >= self.accepted_qty_scale {
            let delta = self.acct_qty_scale - self.accepted_qty_scale;
            let factor = pow10_i64(delta).ok()?;
            self.order_qty.get().checked_mul(factor).map(RawQty)
        } else {
            // Compare at accepted_qty_scale if accepted is finer than acct.
            None
        }
    }

    /// Projects the 9-value [`OrdStatus`] for a **venue** order.
    #[inline]
    #[must_use]
    pub fn project_venue_ord_status(&self) -> OrdStatus {
        let (cum, leaves) = self.venue_effective_quantities();
        project_ord_status(
            self.ack,
            self.closure,
            self.pending_cancel.is_some(),
            self.pending_replace.is_some(),
            cum,
            leaves,
        )
    }

    /// Projects the 9-value [`OrdStatus`] for a **client** order.
    #[inline]
    #[must_use]
    pub fn project_client_ord_status(&self) -> OrdStatus {
        let (cum, leaves) = self.client_effective_quantities();
        project_ord_status(
            self.ack,
            self.closure,
            self.pending_cancel.is_some(),
            self.pending_replace.is_some(),
            cum,
            leaves,
        )
    }

    /// Computes the average fill price on demand.
    ///
    /// - When `cum_adjustments == 0` and `cum_executed > 0`: exact `notional / cum_executed`
    ///   with integer symmetric half-even rounding.
    /// - When `cum_adjustments != 0`: returns `reported_avg_px` if still valid, else `None`.
    ///
    /// # Errors
    /// Returns [`MathError`] if half-even division overflows `i64`.
    #[inline]
    pub fn avg_px(&self) -> Result<Option<Price>, MathError> {
        if self.cum_adjustments == 0 {
            avg_px_half_even(self.notional, self.cum_executed, self.acct_price_scale)
        } else {
            Ok(self.reported_avg_px)
        }
    }

    /// Returns `true` if the venue order is in a purgeable terminal state
    /// (`Closed`, or `Open` with `cum_executed == order_qty` and no pending slots).
    #[inline]
    #[must_use]
    pub fn is_venue_terminal(&self) -> bool {
        self.closure.is_closed()
            || (self.cum_executed == self.order_qty
                && self.pending_cancel.is_none()
                && self.pending_replace.is_none())
    }

    /// Returns `true` if the client order is in a purgeable terminal state
    /// (`Closed`, or `Filled` with no pending slots).
    #[inline]
    #[must_use]
    pub fn is_client_terminal(&self) -> bool {
        if self.closure.is_closed() {
            return true;
        }
        let (cum, leaves) = self.client_effective_quantities();
        leaves.get() == 0
            && cum.get() > 0
            && self.pending_cancel.is_none()
            && self.pending_replace.is_none()
    }

    /// Builds a read-only [`OrderView`] for a venue order.
    #[inline]
    #[must_use]
    pub fn to_venue_view(
        &self,
        order_key: OrderKey,
        ledger_remaining_share: u32,
        seen_reports_remaining: u32,
    ) -> OrderView {
        let (_, leaves) = self.venue_effective_quantities();
        let leaves_qty = Qty::try_new(leaves.get(), self.acct_qty_scale).unwrap_or(Qty::ZERO);
        self.build_view(
            order_key,
            self.project_venue_ord_status(),
            leaves_qty,
            ledger_remaining_share,
            seen_reports_remaining,
        )
    }

    /// Builds a read-only [`OrderView`] for a client order.
    #[inline]
    #[must_use]
    pub fn to_client_view(
        &self,
        order_key: OrderKey,
        ledger_remaining_share: u32,
        seen_reports_remaining: u32,
    ) -> OrderView {
        let leaves_qty = self.client_effective_leaves_qty();
        self.build_view(
            order_key,
            self.project_client_ord_status(),
            leaves_qty,
            ledger_remaining_share,
            seen_reports_remaining,
        )
    }

    /// Builds an immutable [`EventTerms`] snapshot from the current order state.
    #[inline]
    #[must_use]
    pub fn to_event_terms(&self) -> EventTerms {
        let order_qty =
            Qty::try_new(self.order_qty.get(), self.accepted_qty_scale).unwrap_or(Qty::ZERO);
        let limit_px = self
            .limit_px
            .and_then(|p| Price::try_new(p.get(), self.accepted_price_scale).ok());
        let stop_px = self
            .stop_px
            .and_then(|p| Price::try_new(p.get(), self.accepted_price_scale).ok());
        let display_qty = self
            .display_qty
            .and_then(|q| Qty::try_new(q.get(), self.accepted_qty_scale).ok());
        let min_qty = self
            .min_qty
            .and_then(|q| Qty::try_new(q.get(), self.accepted_qty_scale).ok());
        EventTerms {
            ord_type: self.ord_type,
            tif: self.tif,
            is_triggered: self.is_triggered,
            exec_inst: self.exec_inst,
            order_qty,
            limit_px,
            stop_px,
            display_qty,
            min_qty,
            price_spec: self.price_spec,
            expire_at: self.expire_at,
        }
    }

    fn build_view(
        &self,
        order_key: OrderKey,
        ord_status: OrdStatus,
        leaves: Qty,
        ledger_remaining_share: u32,
        seen_reports_remaining: u32,
    ) -> OrderView {
        let terms = self.to_event_terms();
        let cum_executed =
            Qty::try_new(self.cum_executed.get(), self.acct_qty_scale).unwrap_or(Qty::ZERO);
        let cum_accounted =
            Qty::try_new(self.cum_accounted.get(), self.acct_qty_scale).unwrap_or(Qty::ZERO);
        let cum_reported =
            Qty::try_new(self.cum_reported.get(), self.acct_qty_scale).unwrap_or(Qty::ZERO);
        let avg_px = self.avg_px().ok().flatten();

        OrderView {
            order_key,
            ord_status,
            ack: self.ack,
            closure: self.closure,
            closure_source: self.closure_source,
            side: self.side,
            ord_type: self.ord_type,
            tif: self.tif,
            is_triggered: self.is_triggered,
            exec_inst: self.exec_inst,
            needs_reconciliation: self.needs_reconciliation,
            history_incomplete: self.history_incomplete,
            has_pending_cancel: self.pending_cancel.is_some(),
            has_pending_replace: self.pending_replace.is_some(),
            term_price_scale: self.term_price_scale,
            term_qty_scale: self.term_qty_scale,
            accepted_price_scale: self.accepted_price_scale,
            accepted_qty_scale: self.accepted_qty_scale,
            acct_price_scale: self.acct_price_scale,
            acct_qty_scale: self.acct_qty_scale,
            order_qty: terms.order_qty,
            limit_px: terms.limit_px,
            stop_px: terms.stop_px,
            display_qty: terms.display_qty,
            min_qty: terms.min_qty,
            price_spec: self.price_spec,
            cum_executed,
            cum_accounted,
            cum_reported,
            leaves_qty: leaves,
            avg_px,
            expire_at: self.expire_at,
            deadline_rev: self.deadline_rev,
            last_restate_rev: self.last_restate_rev,
            user_data: self.user_data,
            ledger_remaining_share,
            seen_reports_remaining,
        }
    }
}

/// Read-only snapshot view of an order returned by registry queries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OrderView {
    /// Internal order handle.
    pub order_key: OrderKey,
    /// Projected 9-value FIX `OrdStatus`.
    pub ord_status: OrdStatus,
    /// Venue acknowledgement state.
    pub ack: AckState,
    /// Non-fill closure state.
    pub closure: ClosureState,
    /// Closure provenance (`None` when `Open`).
    pub closure_source: Option<ClosureSource>,
    /// Order side.
    pub side: Side,
    /// Order type.
    pub ord_type: OrdType,
    /// Time in force.
    pub tif: TimeInForce,
    /// Whether a stop or trailing-stop order has triggered.
    pub is_triggered: bool,
    /// Orthogonal execution instructions (`POST_ONLY`, `ALL_OR_NONE`).
    pub exec_inst: ExecInstFlags,
    /// Whether reconciliation is currently required.
    pub needs_reconciliation: bool,
    /// Whether execution history is incomplete.
    pub history_incomplete: bool,
    /// Whether a cancel request is currently pending.
    pub has_pending_cancel: bool,
    /// Whether a replace request is currently pending.
    pub has_pending_replace: bool,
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
    /// Active order quantity.
    pub order_qty: Qty,
    /// Active limit price.
    pub limit_px: Option<Price>,
    /// Active stop price.
    pub stop_px: Option<Price>,
    /// Optional iceberg display quantity (`MaxFloor`).
    pub display_qty: Option<Qty>,
    /// Optional minimum execution quantity (`MinQty`).
    pub min_qty: Option<Qty>,
    /// Trailing or pegged price specification.
    pub price_spec: PriceSpec,
    /// Sum of active ledger executions.
    pub cum_executed: Qty,
    /// Downstream-accounted cumulative quantity.
    pub cum_accounted: Qty,
    /// Latest causally ordered venue-reported cumulative quantity.
    pub cum_reported: Qty,
    /// Effective leaves quantity.
    pub leaves_qty: Qty,
    /// Average fill price (computed on demand via half-even rounding or `reported_avg_px`).
    pub avg_px: Option<Price>,
    /// Optional expiration timestamp.
    pub expire_at: Option<Timestamp>,
    /// Current timer deadline revision.
    pub deadline_rev: DeadlineRev,
    /// Latest per-order `EngineRestate` revision (`0` before any restatement).
    pub last_restate_rev: u64,
    /// Opaque caller metadata.
    pub user_data: UserData,
    /// Remaining ledger slots usable by this order (`min(per_order_rem, free_pool)`).
    pub ledger_remaining_share: u32,
    /// Remaining free slots in the book-wide seen-report pool.
    pub seen_reports_remaining: u32,
}

/// Total 9-branch `OrdStatus` projection evaluated strictly top-to-bottom.
///
/// Every combination of product-state components maps to exactly one [`OrdStatus`].
#[inline]
#[must_use]
pub const fn project_ord_status(
    ack: AckState,
    closure: ClosureState,
    has_pending_cancel: bool,
    has_pending_replace: bool,
    effective_cum: RawQty,
    effective_leaves: RawQty,
) -> OrdStatus {
    match closure {
        ClosureState::Rejected => OrdStatus::Rejected,
        ClosureState::Canceled => OrdStatus::Canceled,
        ClosureState::Expired => OrdStatus::Expired,
        ClosureState::Open => {
            if has_pending_cancel {
                OrdStatus::PendingCancel
            } else if has_pending_replace {
                OrdStatus::PendingReplace
            } else if effective_leaves.0 == 0 && effective_cum.0 > 0 {
                OrdStatus::Filled
            } else if effective_cum.0 > 0 {
                OrdStatus::PartiallyFilled
            } else {
                match ack {
                    AckState::Acknowledged => OrdStatus::New,
                    AckState::Unacknowledged => OrdStatus::PendingNew,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_project_ord_status_exhaustive_totality_and_precedence() {
        let acks = [AckState::Unacknowledged, AckState::Acknowledged];
        let closures = [
            ClosureState::Open,
            ClosureState::Rejected,
            ClosureState::Canceled,
            ClosureState::Expired,
        ];
        let bools = [false, true];
        let cums = [RawQty(0), RawQty(40), RawQty(100)];
        let leaves_vals = [RawQty(0), RawQty(60), RawQty(100)];

        for &ack in &acks {
            for &closure in &closures {
                for &pc in &bools {
                    for &pr in &bools {
                        for &cum in &cums {
                            for &leaves in &leaves_vals {
                                let status = project_ord_status(ack, closure, pc, pr, cum, leaves);
                                match closure {
                                    ClosureState::Rejected => {
                                        assert_eq!(status, OrdStatus::Rejected)
                                    }
                                    ClosureState::Canceled => {
                                        assert_eq!(status, OrdStatus::Canceled)
                                    }
                                    ClosureState::Expired => assert_eq!(status, OrdStatus::Expired),
                                    ClosureState::Open => {
                                        if pc {
                                            assert_eq!(status, OrdStatus::PendingCancel);
                                        } else if pr {
                                            assert_eq!(status, OrdStatus::PendingReplace);
                                        } else if leaves.get() == 0 && cum.get() > 0 {
                                            assert_eq!(status, OrdStatus::Filled);
                                        } else if cum.get() > 0 {
                                            assert_eq!(status, OrdStatus::PartiallyFilled);
                                        } else if ack == AckState::Acknowledged {
                                            assert_eq!(status, OrdStatus::New);
                                        } else {
                                            assert_eq!(status, OrdStatus::PendingNew);
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn test_order_state_exact_size() {
        // Pin exact `OrderState` size so any accidental growth is caught immediately.
        let sz = core::mem::size_of::<OrderState>();
        assert_eq!(sz, 848, "unexpected OrderState size: {sz} bytes");
    }
}
