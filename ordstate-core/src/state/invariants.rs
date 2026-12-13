//! Order-local structural invariant checks for venue and client perspectives.
//!
//! Registry-level invariants (notional vs active ledger sum, alias bijection)
//! are checked in `VenueRegistry` and `ClientRegistry`.

use crate::error::OrdstateError;
use crate::state::order::OrderState;
use crate::types::enums::{AckState, ClosureState, OrdType, TimeInForce};
use crate::types::fixed::{MAX_SCALE, RawPrice, RawQty};
use crate::types::modifiers::{ExecInstFlags, MAX_TRAIL_BPS, PriceSpec, TrailOffset};
use crate::types::time::Timestamp;

/// Validates the full v0.2 single-order structural matrix for commands and venue orders.
///
/// # Errors
/// Returns [`OrdstateError::Validation`] if any `(OrdType, TimeInForce, ExecInstFlags,
/// display_qty, min_qty, price_spec, limit_px, stop_px, expire_at)` rule is violated.
#[allow(clippy::too_many_arguments)]
pub fn validate_order_terms(
    ord_type: OrdType,
    tif: TimeInForce,
    is_triggered: bool,
    exec_inst: ExecInstFlags,
    order_qty: RawQty,
    limit_px: Option<RawPrice>,
    stop_px: Option<RawPrice>,
    display_qty: Option<RawQty>,
    min_qty: Option<RawQty>,
    price_spec: PriceSpec,
    expire_at: Option<Timestamp>,
    price_scale: u8,
    allow_unknown_exec_inst: bool,
) -> Result<(), OrdstateError> {
    if order_qty.get() <= 0 {
        return Err(OrdstateError::validation("order_qty must be positive"));
    }
    if !allow_unknown_exec_inst && exec_inst.has_unknown_bits() {
        return Err(OrdstateError::validation("unknown exec_inst bits"));
    }
    if tif.requires_expire_at() && expire_at.is_none() {
        return Err(OrdstateError::validation(
            "day/gtd order must have expire_at",
        ));
    }
    if is_triggered && !ord_type.is_stop_like() {
        return Err(OrdstateError::validation(
            "only stop or trailing-stop orders may be triggered",
        ));
    }

    if tif.is_auction() {
        if !matches!(ord_type, OrdType::Market | OrdType::Limit) {
            return Err(OrdstateError::validation(
                "auction tif requires market or limit order",
            ));
        }
        if exec_inst.is_post_only() {
            return Err(OrdstateError::validation(
                "auction tif is incompatible with post_only",
            ));
        }
    }

    match ord_type {
        OrdType::Market => {
            if limit_px.is_some() || stop_px.is_some() || price_spec != PriceSpec::None {
                return Err(OrdstateError::validation(
                    "market order must not have limit_px, stop_px, or price_spec",
                ));
            }
        }
        OrdType::Limit => {
            if limit_px.is_none() || stop_px.is_some() || price_spec != PriceSpec::None {
                return Err(OrdstateError::validation(
                    "limit order must have limit_px and no stop_px or price_spec",
                ));
            }
        }
        OrdType::Stop => {
            if limit_px.is_some() || stop_px.is_none() || price_spec != PriceSpec::None {
                return Err(OrdstateError::validation(
                    "stop order must have stop_px and no limit_px or price_spec",
                ));
            }
        }
        OrdType::StopLimit => {
            if limit_px.is_none() || stop_px.is_none() || price_spec != PriceSpec::None {
                return Err(OrdstateError::validation(
                    "stop-limit order must have limit_px and stop_px and no price_spec",
                ));
            }
        }
        OrdType::TrailingStop => {
            if limit_px.is_some() {
                return Err(OrdstateError::validation(
                    "trailing stop must not have limit_px",
                ));
            }
            let PriceSpec::Trail(ts) = price_spec else {
                return Err(OrdstateError::validation(
                    "trailing stop requires PriceSpec::Trail",
                ));
            };
            if ts.limit_offset.is_some() {
                return Err(OrdstateError::validation(
                    "trailing stop must not have limit_offset",
                ));
            }
            validate_trail_offset(ts.offset, price_scale)?;
        }
        OrdType::TrailingStopLimit => {
            if !allow_unknown_exec_inst {
                if limit_px.is_some() != is_triggered {
                    return Err(OrdstateError::validation(
                        "trailing stop-limit must have limit_px iff triggered",
                    ));
                }
            } else if limit_px.is_some() && !is_triggered {
                return Err(OrdstateError::validation(
                    "untriggered trailing stop-limit must not have limit_px",
                ));
            }
            let PriceSpec::Trail(ts) = price_spec else {
                return Err(OrdstateError::validation(
                    "trailing stop-limit requires PriceSpec::Trail",
                ));
            };
            let Some(lo) = ts.limit_offset else {
                return Err(OrdstateError::validation(
                    "trailing stop-limit requires limit_offset",
                ));
            };
            if lo.scale() > price_scale {
                return Err(OrdstateError::validation(
                    "limit_offset scale exceeds term_price_scale",
                ));
            }
            validate_trail_offset(ts.offset, price_scale)?;
        }
        OrdType::Pegged => {
            if stop_px.is_some() {
                return Err(OrdstateError::validation(
                    "pegged order must not have stop_px",
                ));
            }
            let PriceSpec::Peg(ps) = price_spec else {
                return Err(OrdstateError::validation(
                    "pegged order requires PriceSpec::Peg",
                ));
            };
            if let Some(off) = ps.offset
                && off.scale() > price_scale
            {
                return Err(OrdstateError::validation(
                    "peg offset scale exceeds term_price_scale",
                ));
            }
        }
    }

    if exec_inst.is_post_only() {
        if !matches!(ord_type, OrdType::Limit | OrdType::Pegged) {
            return Err(OrdstateError::validation(
                "post_only requires limit or pegged order",
            ));
        }
        if !matches!(tif, TimeInForce::Day | TimeInForce::Gtc | TimeInForce::Gtd) {
            return Err(OrdstateError::validation(
                "post_only requires day, gtc, or gtd",
            ));
        }
    }

    if exec_inst.is_all_or_none() && matches!(tif, TimeInForce::Ioc | TimeInForce::Fok) {
        return Err(OrdstateError::validation(
            "all_or_none is incompatible with ioc and fok",
        ));
    }

    if let Some(dq) = display_qty {
        if dq.get() <= 0 || dq > order_qty {
            return Err(OrdstateError::validation(
                "display_qty must be in (0, order_qty]",
            ));
        }
        if !matches!(
            ord_type,
            OrdType::Limit | OrdType::StopLimit | OrdType::Pegged
        ) {
            return Err(OrdstateError::validation(
                "display_qty requires limit, stop-limit, or pegged order",
            ));
        }
        if matches!(tif, TimeInForce::Ioc | TimeInForce::Fok) || exec_inst.is_all_or_none() {
            return Err(OrdstateError::validation(
                "display_qty is incompatible with ioc, fok, and all_or_none",
            ));
        }
    }

    if let Some(mq) = min_qty {
        if mq.get() <= 0 || mq > order_qty {
            return Err(OrdstateError::validation(
                "min_qty must be in (0, order_qty]",
            ));
        }
        if exec_inst.is_all_or_none() {
            return Err(OrdstateError::validation(
                "min_qty is incompatible with all_or_none",
            ));
        }
    }

    Ok(())
}

fn validate_trail_offset(offset: TrailOffset, price_scale: u8) -> Result<(), OrdstateError> {
    match offset {
        TrailOffset::Absolute(p) => {
            if p.mantissa() <= 0 {
                return Err(OrdstateError::validation(
                    "trailing absolute offset must be strictly positive",
                ));
            }
            if p.scale() > price_scale {
                return Err(OrdstateError::validation(
                    "trailing offset scale exceeds term_price_scale",
                ));
            }
        }
        TrailOffset::Bps(bps) => {
            if bps == 0 || bps > MAX_TRAIL_BPS {
                return Err(OrdstateError::validation(
                    "trailing bps offset must be in 1..=9999",
                ));
            }
        }
    }
    Ok(())
}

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

    // Non-trailing orders must never carry a non-zero restate revision.
    if !order.ord_type.is_trailing() && order.last_restate_rev != 0 {
        return Err(OrdstateError::validation(
            "non-trailing order must have last_restate_rev == 0",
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

    // FOK and ALL_OR_NONE orders cannot be rejected or expired with a partial fill.
    // (`ClosureState::Canceled` with a partial fill is reachable legitimately via a
    // post-trade `EngineBust`/`EngineCorrect` with `reopen = false` after the order
    // was `Filled`; `EngineAcceptCancel` and `EngineExpire` enforce partial closure
    // guards directly.)
    if (order.tif == TimeInForce::Fok || order.exec_inst.is_all_or_none())
        && matches!(
            order.closure,
            ClosureState::Rejected | ClosureState::Expired
        )
        && order.cum_executed.get() > 0
        && order.cum_executed < order.order_qty
    {
        return Err(OrdstateError::validation(
            "fok/all_or_none venue order rejected or expired with partial fill",
        ));
    }

    validate_order_terms(
        order.ord_type,
        order.tif,
        order.is_triggered,
        order.exec_inst,
        order.order_qty,
        order.limit_px,
        order.stop_px,
        order.display_qty,
        order.min_qty,
        order.price_spec,
        order.expire_at,
        order.term_price_scale,
        false,
    )?;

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

    if order.is_triggered && !order.ord_type.is_stop_like() {
        return Err(OrdstateError::validation(
            "only stop or trailing-stop orders may be triggered",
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
            exec_inst: ExecInstFlags::NONE,
            display_qty: None,
            min_qty: None,
            price_spec: PriceSpec::None,
            last_restate_rev: 0,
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
            adopted: false,
            exec_inst_conflict_reported: false,
            export_boundary_uncertified: false,
            cutover: None,
            last_exec_boundary: None,
            last_lifecycle_boundary: None,
            last_terms_boundary: None,
            last_snapshot_boundary: None,
            active_cl_ord_id: ClOrdId::try_new(b"ORD-1").expect("valid"),
            active_venue_order_id: None,
            cum_baseline: RawQty::ZERO,
            cum_baseline_reset_boundary: None,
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
