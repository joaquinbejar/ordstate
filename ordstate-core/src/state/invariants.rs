//! Order-local structural invariant checks for venue and client perspectives.
//!
//! Registry-level invariants (notional vs active ledger sum, alias bijection)
//! are checked in `VenueRegistry` and `ClientRegistry`.

use crate::error::OrdstateError;
use crate::state::order::OrderState;
use crate::types::enums::{AckState, ClosureState, OrdType, TimeInForce};
use crate::types::fixed::MAX_SCALE;

/// Validates all order-local invariants for a **venue** [`OrderState`].
///
/// # Errors
/// Returns [`OrdstateError::Validation`] describing the first violated invariant.
#[inline]
pub fn check_venue_order_invariants(order: &OrderState) -> Result<(), OrdstateError> {
    check_common_scale_and_term_invariants(order)?;

    // Venue never widens accepted or accounting scales beyond immutable term scales.
    if order.accepted_price_scale != order.term_price_scale
        || order.accepted_qty_scale != order.term_qty_scale
        || order.acct_price_scale != order.term_price_scale
        || order.acct_qty_scale != order.term_qty_scale
    {
        return Err(OrdstateError::validation(
            "venue scales must equal immutable term scales",
        ));
    }

    // Venue enforces `0 <= cum_executed <= order_qty`.
    if order.cum_executed.get() < 0 || order.cum_executed > order.order_qty {
        return Err(OrdstateError::validation(
            "venue cum_executed out of bounds [0, order_qty]",
        ));
    }

    // Venue never applies snapshot adjustments.
    if order.cum_adjustments != 0 || order.cum_accounted != order.cum_executed {
        return Err(OrdstateError::validation(
            "venue cum_accounted must equal cum_executed with zero adjustments",
        ));
    }

    // Unacknowledged venue orders cannot have executions or pending replace.
    if order.ack == AckState::Unacknowledged {
        if order.cum_executed.get() > 0 {
            return Err(OrdstateError::validation(
                "unacknowledged venue order cannot have executions",
            ));
        }
        if order.pending_replace.is_some() {
            return Err(OrdstateError::validation(
                "unacknowledged venue order cannot have pending replace",
            ));
        }
    }

    // Closed or filled venue orders cannot hold pending slots.
    if (order.closure.is_closed() || order.cum_executed == order.order_qty)
        && (order.pending_cancel.is_some() || order.pending_replace.is_some())
    {
        return Err(OrdstateError::validation(
            "closed or filled venue order cannot hold pending slots",
        ));
    }

    // FOK orders cannot be rejected or expired with a partial fill.
    // (`ClosureState::Canceled` with a partial fill is reachable legitimately via a
    // post-trade `EngineBust`/`EngineCorrect` with `reopen = false` after the FOK
    // order was `Filled`; `EngineAcceptCancel` and `EngineExpire` enforce
    // `FokPartialClosure` directly.)
    if order.tif == TimeInForce::Fok
        && matches!(
            order.closure,
            ClosureState::Rejected | ClosureState::Expired
        )
        && order.cum_executed.get() > 0
        && order.cum_executed < order.order_qty
    {
        return Err(OrdstateError::validation(
            "fok venue order rejected or expired with partial fill",
        ));
    }

    Ok(())
}

/// Validates all order-local invariants for a **client** [`OrderState`].
///
/// # Errors
/// Returns [`OrdstateError::Validation`] describing the first violated invariant.
#[inline]
pub fn check_client_order_invariants(order: &OrderState) -> Result<(), OrdstateError> {
    check_common_scale_and_term_invariants(order)?;

    if order.accepted_price_scale < order.term_price_scale
        || order.accepted_qty_scale < order.term_qty_scale
        || order.acct_price_scale < order.term_price_scale
        || order.acct_qty_scale < order.term_qty_scale
    {
        return Err(OrdstateError::validation(
            "client accepted/accounting scales cannot be coarser than term scales",
        ));
    }

    if order.cum_executed.get() < 0 || order.cum_accounted.get() < 0 || order.cum_reported.get() < 0
    {
        return Err(OrdstateError::validation(
            "client cumulative quantities must be non-negative",
        ));
    }

    // `cum_accounted == cum_executed + cum_adjustments`.
    let expected_accounted = order
        .cum_executed
        .get()
        .checked_add(order.cum_adjustments)
        .ok_or_else(|| OrdstateError::overflow("cum_executed + cum_adjustments"))?;
    if order.cum_accounted.get() != expected_accounted {
        return Err(OrdstateError::validation(
            "client cum_accounted must equal cum_executed + cum_adjustments",
        ));
    }

    // `closure_source` presence must match `closure`.
    match (order.closure, order.closure_source) {
        (ClosureState::Open, Some(_)) => {
            return Err(OrdstateError::validation(
                "open order must not have closure_source",
            ));
        }
        (ClosureState::Rejected | ClosureState::Canceled | ClosureState::Expired, None) => {
            return Err(OrdstateError::validation(
                "closed client order must record closure_source",
            ));
        }
        _ => {}
    }

    Ok(())
}

fn check_common_scale_and_term_invariants(order: &OrderState) -> Result<(), OrdstateError> {
    if order.term_price_scale > MAX_SCALE
        || order.term_qty_scale > MAX_SCALE
        || order.accepted_price_scale > MAX_SCALE
        || order.accepted_qty_scale > MAX_SCALE
        || order.acct_price_scale > MAX_SCALE
        || order.acct_qty_scale > MAX_SCALE
    {
        return Err(OrdstateError::validation("scale exceeds MAX_SCALE"));
    }

    if order.order_qty.get() <= 0 {
        return Err(OrdstateError::validation("order_qty must be positive"));
    }

    if order.tif.requires_expire_at() && order.expire_at.is_none() {
        return Err(OrdstateError::validation(
            "day/gtd order must have expire_at",
        ));
    }

    match order.ord_type {
        OrdType::Market => {
            if order.limit_px.is_some() || order.stop_px.is_some() {
                return Err(OrdstateError::validation(
                    "market order must not have limit_px or stop_px",
                ));
            }
        }
        OrdType::Limit => {
            if order.limit_px.is_none() || order.stop_px.is_some() {
                return Err(OrdstateError::validation(
                    "limit order must have limit_px and no stop_px",
                ));
            }
        }
        OrdType::Stop => {
            if order.limit_px.is_some() || order.stop_px.is_none() {
                return Err(OrdstateError::validation(
                    "stop order must have stop_px and no limit_px",
                ));
            }
        }
        OrdType::StopLimit => {
            if order.limit_px.is_none() || order.stop_px.is_none() {
                return Err(OrdstateError::validation(
                    "stop-limit order must have both limit_px and stop_px",
                ));
            }
        }
    }

    if order.is_triggered && !matches!(order.ord_type, OrdType::Stop | OrdType::StopLimit) {
        return Err(OrdstateError::validation(
            "only stop or stop-limit orders may be triggered",
        ));
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::order::PendingCancel;
    use crate::types::enums::{ClosureSource, Side};
    use crate::types::fixed::{RawNotional, RawPrice, RawQty};
    use crate::types::ids::{ClOrdId, InstrumentId, UserData};
    use crate::types::time::{DeadlineRev, Timestamp};

    fn sample_order() -> OrderState {
        OrderState {
            ack: AckState::Acknowledged,
            closure: ClosureState::Open,
            closure_source: None,
            instrument_id: InstrumentId::try_new(b"AAPL").expect("valid"),
            side: Side::Buy,
            ord_type: OrdType::Limit,
            tif: TimeInForce::Day,
            term_price_scale: 2,
            term_qty_scale: 0,
            accepted_price_scale: 2,
            accepted_qty_scale: 0,
            order_qty: RawQty(100),
            limit_px: Some(RawPrice(15000)),
            stop_px: None,
            expire_at: Some(Timestamp(1_000_000)),
            deadline_rev: DeadlineRev::INITIAL,
            is_triggered: false,
            acct_price_scale: 2,
            acct_qty_scale: 0,
            cum_executed: RawQty(0),
            cum_adjustments: 0,
            cum_accounted: RawQty(0),
            notional: RawNotional::ZERO,
            cum_reported: RawQty(0),
            reported_leaves: None,
            reported_avg_px: None,
            pending_cancel: None,
            pending_replace: None,
            needs_reconciliation: false,
            history_incomplete: false,
            unbounded_anchor: false,
            cutover: None,
            last_exec_boundary: None,
            last_lifecycle_boundary: None,
            last_terms_boundary: None,
            last_snapshot_boundary: None,
            active_cl_ord_id: ClOrdId::try_new(b"ORD-1").expect("valid"),
            active_venue_order_id: None,
            cum_baseline: RawQty::ZERO,
            user_data: UserData(0),
        }
    }

    #[test]
    fn test_venue_and_client_order_local_invariants() {
        let base = sample_order();
        assert!(check_venue_order_invariants(&base).is_ok());
        assert!(check_client_order_invariants(&base).is_ok());

        // Overfill rejected on venue, allowed on client.
        let mut overfilled = base;
        overfilled.cum_executed = RawQty(120);
        overfilled.cum_accounted = RawQty(120);
        assert!(check_venue_order_invariants(&overfilled).is_err());
        assert!(check_client_order_invariants(&overfilled).is_ok());

        // Closed venue order with pending cancel fails.
        let mut bad_closed = base;
        bad_closed.closure = ClosureState::Canceled;
        bad_closed.closure_source = Some(ClosureSource::VenueFact);
        bad_closed.pending_cancel = Some(PendingCancel {
            req_cl_ord_id: ClOrdId::try_new(b"CXL-1").expect("valid"),
        });
        assert!(check_venue_order_invariants(&bad_closed).is_err());

        // Client closed without closure_source fails.
        let mut bad_client = base;
        bad_client.closure = ClosureState::Expired;
        bad_client.closure_source = None;
        assert!(check_client_order_invariants(&bad_client).is_err());

        // Client cum_accounted mismatch fails.
        let mut bad_acct = base;
        bad_acct.cum_executed = RawQty(10);
        bad_acct.cum_adjustments = 5;
        bad_acct.cum_accounted = RawQty(14);
        assert!(check_client_order_invariants(&bad_acct).is_err());
    }
}
