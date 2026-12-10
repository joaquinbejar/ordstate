//! Integration bridge connecting [`ordstate_core::VenueRegistry`] and
//! [`ordstate_contingent`] (**OCO**, **OTO**, **Bracket**, and **Native Multi-Leg**)
//! with the [`orderbook_rs::OrderBook`] L3 matching engine.
//!
//! # Architecture
//!
//! ```text
//! Client submission (limit / market / iceberg / cancel)
//!        │
//!        ▼
//! ordstate_core::VenueRegistry       (authoritative FIX 4.4 state, aliases, accounting)
//!        │  (preflight capacity check)
//!        ▼
//! orderbook_rs::OrderBook<()>        (L3 price-time priority matching engine)
//!        │  TradeResult / cancel / reject
//!        ▼
//! VenueRegistry::EngineFill / Accept (exact fixed-point updates)
//!        │  OrderView + exact RawNotional
//!        ▼
//! ordstate_contingent                (OCO / OTO / Bracket / Multi-Leg cascades)
//! ```

#![forbid(unsafe_code)]
#![deny(missing_docs)]

use std::collections::{BTreeMap, HashMap, VecDeque};

use orderbook_rs::{Id as ObId, OrderBook, OrderBookError, Side as ObSide, TimeInForce as ObTif};
use ordstate_contingent::{
    ChildOrderSpec, ContingentAction, ContingentError, ContingentEvent, ContingentOrchestrator,
    GroupId, MultiLegError, MultiLegEvent, MultiLegId, MultiLegLegSpec, MultiLegTracker,
    OcoCancelPolicy, TriggerPolicy,
};
use ordstate_core::prelude::{
    ClOrdId, CxlRejReason, ExecId, ExecInstFlags, IdError, InstrumentId, MAX_OUTPUTS_PER_CALL,
    MathError, NonZeroQty, OrdRejReason, OrdStatus, OrdType, OrderKey, OrderView, OrdstateError,
    Price, PriceSpec, Qty, RegistryConfig, Side, StorageError, TimeInForce, Timestamp, UserData,
    VenueInput, VenueOrderId, VenueOutput, VenueRegistry,
};
use pricelevel::{
    Hash32 as ObHash32, MatchResult as ObMatchResult, OrderType as ObOrderType, Price as ObPrice,
    Quantity as ObQty, TimestampMs as ObTimestampMs,
};
use thiserror::Error;

/// Errors returned by [`OrderBookVenue`].
#[derive(Debug, Error)]
pub enum BridgeError {
    /// Error from `ordstate_core::VenueRegistry`.
    #[error("ordstate registry error: {0}")]
    Ordstate(#[from] OrdstateError),
    /// Error from `orderbook_rs::OrderBook`.
    #[error("orderbook matching error: {0}")]
    OrderBook(#[from] OrderBookError),
    /// Error from `ordstate_contingent::ContingentOrchestrator`.
    #[error("contingent orchestrator error: {0}")]
    Contingent(#[from] ContingentError),
    /// Error from `ordstate_contingent::MultiLegTracker`.
    #[error("multi-leg tracker error: {0}")]
    MultiLeg(#[from] MultiLegError),
    /// Identifier formatting error.
    #[error("id error: {0}")]
    Id(#[from] IdError),
    /// Fixed-point arithmetic or conversion error.
    #[error("math error: {0}")]
    Math(#[from] MathError),
    /// Price or quantity could not be represented losslessly between `ordstate` and `orderbook-rs`.
    #[error("numeric conversion error: {0}")]
    Conversion(&'static str),
    /// Unsupported order type or time-in-force for direct book submission.
    #[error("unsupported order parameter: {0}")]
    Unsupported(&'static str),
    /// Unknown `OrderKey` in bridge mapping.
    #[error("unknown order key {0:?}")]
    UnknownOrder(OrderKey),
    /// Cannot purge an order while it is still referenced by an active contingent or multi-leg group.
    #[error("order {0:?} is still referenced by an active contingent or multi-leg group")]
    OrderStillReferenced(OrderKey),
    /// Cancel request was rejected by `VenueRegistry` before mutating the order book.
    #[error("cancel request rejected by registry: {0:?}")]
    CancelRejected(CxlRejReason),
}

#[derive(Debug, Clone, Copy)]
struct RestingStopOrder {
    key: OrderKey,
    ob_id: ObId,
    side: Side,
    ord_type: OrdType,
    tif: TimeInForce,
    qty: u64,
    stop_px: u128,
    limit_px: Option<u128>,
    display_qty: Option<u64>,
    expire_at: Option<Timestamp>,
}

/// Result returned when submitting an order into [`OrderBookVenue`].
#[derive(Debug, Clone)]
pub struct SubmitOutcome {
    /// Authoritative `ordstate` handle for the submitted order.
    pub order_key: OrderKey,
    /// Corresponding `orderbook-rs` order ID.
    pub book_id: ObId,
    /// Number of trade prints executed immediately against resting liquidity.
    pub trade_count: usize,
    /// Contingent events emitted during this submission and any triggered cascades.
    pub contingent_events: Vec<ContingentEvent>,
    /// Multi-leg events emitted during this submission and any triggered cascades.
    pub multileg_events: Vec<MultiLegEvent>,
}

/// Authoritative single-symbol matching venue combining `ordstate-core`, `ordstate-contingent`,
/// and `orderbook-rs`.
pub struct OrderBookVenue {
    symbol: String,
    instrument_id: InstrumentId,
    price_scale: u8,
    qty_scale: u8,
    book: OrderBook<()>,
    registry: VenueRegistry,
    contingent: ContingentOrchestrator,
    multileg: MultiLegTracker,
    key_to_book: BTreeMap<OrderKey, ObId>,
    book_to_key: HashMap<ObId, OrderKey>,
    key_to_cl: BTreeMap<OrderKey, ClOrdId>,
    stop_orders: BTreeMap<OrderKey, RestingStopOrder>,
    next_book_seq: u64,
    next_exec_seq: u64,
}

impl OrderBookVenue {
    /// Creates a new [`OrderBookVenue`] for `symbol` with fixed-point `price_scale` and
    /// `qty_scale` matching the integer ticks used by `orderbook_rs::OrderBook`.
    ///
    /// # Errors
    /// Returns [`BridgeError::Id`] or [`BridgeError::Ordstate`] if `symbol` or `config` is invalid.
    pub fn try_new(
        symbol: &str,
        price_scale: u8,
        qty_scale: u8,
        config: RegistryConfig,
    ) -> Result<Self, BridgeError> {
        let instrument_id = InstrumentId::try_new(symbol.as_bytes())?;
        let registry = VenueRegistry::try_new(config)?;
        Ok(Self {
            symbol: symbol.to_string(),
            instrument_id,
            price_scale,
            qty_scale,
            book: OrderBook::new(symbol),
            registry,
            contingent: ContingentOrchestrator::new(),
            multileg: MultiLegTracker::new(),
            key_to_book: BTreeMap::new(),
            book_to_key: HashMap::new(),
            key_to_cl: BTreeMap::new(),
            stop_orders: BTreeMap::new(),
            next_book_seq: 0,
            next_exec_seq: 0,
        })
    }

    /// Returns the venue symbol.
    #[must_use]
    pub fn symbol(&self) -> &str {
        &self.symbol
    }

    /// Returns a shared reference to the underlying `orderbook_rs::OrderBook`.
    #[must_use]
    pub fn book(&self) -> &OrderBook<()> {
        &self.book
    }

    /// Returns a shared reference to the underlying `ordstate_core::VenueRegistry`.
    #[must_use]
    pub fn registry(&self) -> &VenueRegistry {
        &self.registry
    }

    /// Returns a shared reference to the `ContingentOrchestrator`.
    #[must_use]
    pub fn contingent(&self) -> &ContingentOrchestrator {
        &self.contingent
    }

    /// Returns a shared reference to the `MultiLegTracker`.
    #[must_use]
    pub fn multileg(&self) -> &MultiLegTracker {
        &self.multileg
    }

    /// Returns the number of tracked `OrderKey <-> ObId` mappings currently held by the bridge.
    #[must_use]
    pub fn mapped_order_count(&self) -> usize {
        self.key_to_book.len()
    }

    /// Returns the number of untriggered `Stop` / `StopLimit` orders currently held outside
    /// the order book awaiting trigger.
    #[must_use]
    pub fn pending_stop_count(&self) -> usize {
        self.stop_orders.len()
    }

    /// Returns the current [`OrderView`] for `key`.
    ///
    /// # Errors
    /// Returns [`BridgeError::Ordstate`] if `key` is unknown or stale.
    pub fn view(&self, key: OrderKey) -> Result<OrderView, BridgeError> {
        Ok(self.registry.get_order(key)?)
    }

    /// Returns the `orderbook-rs` [`ObId`] mapped to `key`, if any.
    #[must_use]
    pub fn book_id(&self, key: OrderKey) -> Option<ObId> {
        self.key_to_book.get(&key).copied()
    }

    /// Submits a limit order through `VenueRegistry` and `OrderBook`, applying all resulting
    /// maker/taker fills and cascading contingent/multi-leg actions.
    ///
    /// For `TimeInForce::Day` or `TimeInForce::Gtd` orders, use [`Self::submit_limit_with_expiry`]
    /// to supply the required explicit `expire_at` timestamp.
    ///
    /// # Errors
    /// Returns [`BridgeError`] if admission, capacity preflight, matching, or cascade processing fails.
    pub fn submit_limit(
        &mut self,
        cl_ord_id: &str,
        side: Side,
        qty: u64,
        price: u128,
        tif: TimeInForce,
        ts: Timestamp,
    ) -> Result<SubmitOutcome, BridgeError> {
        self.submit_limit_with_expiry(cl_ord_id, side, qty, price, tif, None, ts)
    }

    /// Submits a limit order with an optional explicit `expire_at` deadline (required for
    /// `TimeInForce::Day` and `TimeInForce::Gtd`).
    ///
    /// # Errors
    /// Returns [`BridgeError`] if `expire_at` is missing for `Day`/`Gtd`, or if admission,
    /// capacity preflight, matching, or cascade processing fails.
    #[allow(clippy::too_many_arguments)]
    pub fn submit_limit_with_expiry(
        &mut self,
        cl_ord_id: &str,
        side: Side,
        qty: u64,
        price: u128,
        tif: TimeInForce,
        expire_at: Option<Timestamp>,
        ts: Timestamp,
    ) -> Result<SubmitOutcome, BridgeError> {
        let cl = ClOrdId::try_new(cl_ord_id.as_bytes())?;
        self.submit_limit_inner(cl, side, qty, price, tif, expire_at, None, UserData(0), ts)
    }

    /// Submits an iceberg limit order (`visible_qty` displayed + `hidden_qty` reserve) through
    /// `VenueRegistry` and `OrderBook`, propagating any immediate fills to both sides.
    ///
    /// # Errors
    /// Returns [`BridgeError`] if quantities are invalid or submission fails.
    #[allow(clippy::too_many_arguments)]
    pub fn submit_iceberg(
        &mut self,
        cl_ord_id: &str,
        side: Side,
        visible_qty: u64,
        hidden_qty: u64,
        price: u128,
        tif: TimeInForce,
        ts: Timestamp,
    ) -> Result<SubmitOutcome, BridgeError> {
        if visible_qty == 0 || hidden_qty == 0 {
            return Err(BridgeError::Conversion(
                "iceberg requires non-zero visible and hidden qty",
            ));
        }
        let total_qty = visible_qty
            .checked_add(hidden_qty)
            .ok_or(BridgeError::Conversion("iceberg total qty overflow"))?;
        let cl = ClOrdId::try_new(cl_ord_id.as_bytes())?;
        self.submit_limit_inner(
            cl,
            side,
            total_qty,
            price,
            tif,
            None,
            Some(visible_qty),
            UserData(0),
            ts,
        )
    }

    /// Submits a market order through `VenueRegistry` and `OrderBook`, preflighting execution
    /// ledger capacity before matching, applying all maker/taker fills, canceling any unfilled
    /// remainder, and cascading contingent/multi-leg actions.
    ///
    /// # Errors
    /// Returns [`BridgeError`] if admission, capacity preflight, matching, or cascade processing fails.
    pub fn submit_market(
        &mut self,
        cl_ord_id: &str,
        side: Side,
        qty: u64,
        ts: Timestamp,
    ) -> Result<SubmitOutcome, BridgeError> {
        let cl = ClOrdId::try_new(cl_ord_id.as_bytes())?;
        self.submit_market_inner(cl, side, qty, UserData(0), ts)
    }

    fn submit_market_inner(
        &mut self,
        cl: ClOrdId,
        side: Side,
        qty: u64,
        user_data: UserData,
        ts: Timestamp,
    ) -> Result<SubmitOutcome, BridgeError> {
        let qty_i64 = i64::try_from(qty).map_err(|_| BridgeError::Conversion("qty exceeds i64"))?;
        let ord_qty = Qty::try_new(qty_i64, self.qty_scale)?;

        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let rep_id = self.next_exec_id()?;
        let res = self.registry.apply(
            VenueInput::ClientNewOrder {
                cl_ord_id: cl,
                report_exec_id: rep_id,
                instrument_id: self.instrument_id,
                side,
                ord_type: OrdType::Market,
                tif: TimeInForce::Ioc,
                term_price_scale: self.price_scale,
                term_qty_scale: self.qty_scale,
                qty: ord_qty,
                limit_px: None,
                stop_px: None,
                expire_at: None,
                exec_inst: ExecInstFlags::NONE,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                user_data,
                ts,
            },
            &mut buf,
        )?;
        let key = res
            .key
            .ok_or(BridgeError::Conversion("missing order key"))?;
        let ob_id = self.alloc_book_id(key, cl);

        // Preflight ledger capacity for taker + all reachable resting makers BEFORE mutating book.
        if let Err(err) = self.preflight_match_capacity(key, side, None, qty) {
            self.reject_staged_order(key, OrdRejReason::Other, ts)?;
            return Err(err);
        }

        let match_result = match self.book.submit_market_order(ob_id, qty, to_ob_side(side)) {
            Ok(mr) => Some(mr),
            Err(OrderBookError::InsufficientLiquidity { .. }) => None,
            Err(err) => {
                self.reject_staged_order(key, OrdRejReason::Other, ts)?;
                return Err(BridgeError::OrderBook(err));
            }
        };

        let accept_exec = self.next_exec_id()?;
        let vo_id = self.venue_order_id_for(ob_id)?;
        let _ = self.registry.apply(
            VenueInput::EngineAcceptNew {
                key,
                exec_id: accept_exec,
                venue_order_id: vo_id,
                ts,
            },
            &mut buf,
        )?;

        let mut touched_keys = vec![key];
        let mut trade_prices = Vec::new();
        let trade_count = if let Some(mr) = match_result {
            let count = mr.trades().as_vec().len();
            trade_prices = self.apply_match_result(key, &mr, ts, &mut touched_keys)?;
            count
        } else {
            0
        };

        // Cancel any unfilled market remainder (IOC semantics).
        let view = self.registry.get_order(key)?;
        if !is_terminal(view.ord_status) {
            let cxl_exec = self.next_exec_id()?;
            let _ = self.registry.apply(
                VenueInput::EngineAcceptCancel {
                    key,
                    exec_id: cxl_exec,
                    req_cl_ord_id: None,
                    ts,
                },
                &mut buf,
            )?;
        }

        // Trigger any already-resting stop orders crossed by these trades BEFORE cascading
        // new child orders from this fill.
        self.trigger_stops_for_prices(&trade_prices, ts, &mut touched_keys)?;

        let (contingent_events, multileg_events) = self.cascade_updates(touched_keys, ts)?;
        Ok(SubmitOutcome {
            order_key: key,
            book_id: ob_id,
            trade_count,
            contingent_events,
            multileg_events,
        })
    }

    /// Cancels an active resting order on both `VenueRegistry` and `OrderBook`, cascading any
    /// contingent/multi-leg state transitions.
    ///
    /// # Errors
    /// Returns [`BridgeError`] if the order is unknown or cancel processing fails.
    pub fn cancel_order(
        &mut self,
        key: OrderKey,
        req_cl_ord_id: &str,
        ts: Timestamp,
    ) -> Result<(Vec<ContingentEvent>, Vec<MultiLegEvent>), BridgeError> {
        let req_cl = ClOrdId::try_new(req_cl_ord_id.as_bytes())?;
        self.cancel_order_inner(key, req_cl, ts)
    }

    /// Purges a terminal order from `VenueRegistry` (using `ordstate-core`'s explicit
    /// `confirm_discard_history` semantics) and removes all bridge ID mappings.
    ///
    /// # Errors
    /// Returns [`BridgeError::OrderStillReferenced`] if `key` is still tracked by an active
    /// contingent or multi-leg group (purge the terminal group first), or [`BridgeError::Ordstate`]
    /// if the order is not terminal or `confirm_discard_history` is `false`.
    pub fn purge_terminal_order(
        &mut self,
        key: OrderKey,
        confirm_discard_history: bool,
        ts: Timestamp,
    ) -> Result<(), BridgeError> {
        if self.contingent.group_for_order(key).is_some()
            || self.multileg.multi_leg_for_order(key).is_some()
        {
            return Err(BridgeError::OrderStillReferenced(key));
        }

        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let _ = self.registry.apply(
            VenueInput::VenuePurge {
                key,
                confirm_discard_history,
                ts,
            },
            &mut buf,
        )?;

        self.remove_book_mapping(key);
        Ok(())
    }

    /// Registers two active resting orders as an OCO pair.
    ///
    /// # Errors
    /// Returns [`BridgeError::Contingent`] if registration violates OCO invariants.
    pub fn register_oco(
        &mut self,
        leg_a: OrderKey,
        leg_b: OrderKey,
        policy: OcoCancelPolicy,
    ) -> Result<GroupId, BridgeError> {
        Ok(self.contingent.register_oco(leg_a, leg_b, policy)?)
    }

    /// Registers an OTO group (entry order + armed child blueprint).
    ///
    /// Validates `child` against the parameters supported by [`OrderBookVenue`] before
    /// arming the group so unsupported child specs fail before any execution.
    ///
    /// # Errors
    /// Returns [`BridgeError::Unsupported`], [`BridgeError::Conversion`], or
    /// [`BridgeError::Contingent`] if `child` is unsupported or registration violates OTO invariants.
    pub fn register_oto(
        &mut self,
        entry: OrderKey,
        child: ChildOrderSpec,
        policy: TriggerPolicy,
    ) -> Result<GroupId, BridgeError> {
        self.validate_child_spec(&child)?;
        Ok(self.contingent.register_oto(entry, child, policy)?)
    }

    /// Registers a Bracket (OTOCO) group (entry order + armed Take-Profit & Stop-Loss OCO pair).
    ///
    /// Validates both `take_profit` and `stop_loss` against the parameters supported by
    /// [`OrderBookVenue`] before arming the group so unsupported child specs fail before any
    /// execution.
    ///
    /// # Errors
    /// Returns [`BridgeError::Unsupported`], [`BridgeError::Conversion`], or
    /// [`BridgeError::Contingent`] if either child is unsupported or registration violates
    /// Bracket invariants.
    pub fn register_bracket(
        &mut self,
        entry: OrderKey,
        take_profit: ChildOrderSpec,
        stop_loss: ChildOrderSpec,
        trigger_policy: TriggerPolicy,
        oco_policy: OcoCancelPolicy,
    ) -> Result<GroupId, BridgeError> {
        self.validate_child_spec(&take_profit)?;
        self.validate_child_spec(&stop_loss)?;
        Ok(self.contingent.register_bracket(
            entry,
            take_profit,
            stop_loss,
            trigger_policy,
            oco_policy,
        )?)
    }

    /// Evaluates all untriggered resting `Stop` / `StopLimit` orders against `reference_price`,
    /// triggering any whose stop condition is crossed (`Sell`: `reference_price <= stop_px`,
    /// `Buy`: `reference_price >= stop_px`), executing them on the book, and cascading any
    /// contingent/multi-leg updates.
    ///
    /// # Errors
    /// Returns [`BridgeError`] if triggering, matching, or cascade processing fails.
    pub fn evaluate_stops(
        &mut self,
        reference_price: u128,
        ts: Timestamp,
    ) -> Result<(Vec<ContingentEvent>, Vec<MultiLegEvent>), BridgeError> {
        let mut touched_keys = Vec::new();
        self.trigger_stops_for_prices(&[reference_price], ts, &mut touched_keys)?;
        if touched_keys.is_empty() {
            return Ok((Vec::new(), Vec::new()));
        }
        self.cascade_updates(touched_keys, ts)
    }

    /// Registers `N >= 2` active orders as a native multi-leg strategy with per-leg fill tracking.
    ///
    /// # Errors
    /// Returns [`BridgeError::MultiLeg`] if registration violates multi-leg invariants.
    pub fn register_multileg(
        &mut self,
        specs: &[MultiLegLegSpec],
    ) -> Result<MultiLegId, BridgeError> {
        Ok(self.multileg.register_multileg(specs)?)
    }

    /// Purges a terminal contingent group from the embedded [`ContingentOrchestrator`].
    ///
    /// # Errors
    /// Returns [`BridgeError::Contingent`] if the group is unknown or not terminal.
    pub fn purge_terminal_contingent_group(
        &mut self,
        group_id: GroupId,
    ) -> Result<(), BridgeError> {
        Ok(self.contingent.purge_terminal_group(group_id)?)
    }

    /// Purges a terminal multi-leg strategy from the embedded [`MultiLegTracker`].
    ///
    /// # Errors
    /// Returns [`BridgeError::MultiLeg`] if the strategy is unknown or not terminal.
    pub fn purge_terminal_multileg(&mut self, id: MultiLegId) -> Result<(), BridgeError> {
        Ok(self.multileg.purge_terminal(id)?)
    }

    #[allow(clippy::too_many_arguments)]
    fn submit_limit_inner(
        &mut self,
        cl_ord_id: ClOrdId,
        side: Side,
        qty: u64,
        price: u128,
        tif: TimeInForce,
        expire_at: Option<Timestamp>,
        display_qty: Option<u64>,
        user_data: UserData,
        ts: Timestamp,
    ) -> Result<SubmitOutcome, BridgeError> {
        if matches!(tif, TimeInForce::Day | TimeInForce::Gtd) && expire_at.is_none() {
            return Err(BridgeError::Unsupported(
                "DAY and GTD orders require explicit expire_at via submit_limit_with_expiry",
            ));
        }

        let qty_i64 = i64::try_from(qty).map_err(|_| BridgeError::Conversion("qty exceeds i64"))?;
        let px_i64 =
            i64::try_from(price).map_err(|_| BridgeError::Conversion("price exceeds i64"))?;
        let ord_qty = Qty::try_new(qty_i64, self.qty_scale)?;
        let limit_px = Price::try_new(px_i64, self.price_scale)?;
        let disp_qty = match display_qty {
            Some(v) => {
                let v_i64 = i64::try_from(v)
                    .map_err(|_| BridgeError::Conversion("display_qty exceeds i64"))?;
                Some(Qty::try_new(v_i64, self.qty_scale)?)
            }
            None => None,
        };
        let ob_tif = to_ob_tif(tif, expire_at)?;

        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let rep_id = self.next_exec_id()?;
        let res = self.registry.apply(
            VenueInput::ClientNewOrder {
                cl_ord_id,
                report_exec_id: rep_id,
                instrument_id: self.instrument_id,
                side,
                ord_type: OrdType::Limit,
                tif,
                term_price_scale: self.price_scale,
                term_qty_scale: self.qty_scale,
                qty: ord_qty,
                limit_px: Some(limit_px),
                stop_px: None,
                expire_at,
                exec_inst: ExecInstFlags::NONE,
                display_qty: disp_qty,
                min_qty: None,
                price_spec: PriceSpec::None,
                user_data,
                ts,
            },
            &mut buf,
        )?;
        let key = res
            .key
            .ok_or(BridgeError::Conversion("missing order key"))?;
        let ob_id = self.alloc_book_id(key, cl_ord_id);

        // Preflight ledger capacity BEFORE matching on the book.
        if let Err(err) = self.preflight_match_capacity(key, side, Some(price), qty) {
            self.reject_staged_order(key, OrdRejReason::Other, ts)?;
            return Err(err);
        }

        // Submit to OrderBook BEFORE EngineAcceptNew so FOK / book rejections resolve cleanly
        // to terminal Rejected without leaving a live New order or active book mapping.
        let book_outcome = if let Some(visible) = display_qty {
            let hidden = qty - visible;
            let order = ObOrderType::IcebergOrder {
                id: ob_id,
                price: ObPrice::new(price),
                visible_quantity: ObQty::new(visible),
                hidden_quantity: ObQty::new(hidden),
                side: to_ob_side(side),
                user_id: ObHash32::zero(),
                timestamp: ObTimestampMs::new(ts.0 / 1_000_000),
                time_in_force: ob_tif,
                extra_fields: (),
            };
            self.book.add_order_with_result(order)
        } else {
            self.book
                .add_limit_order_with_result(ob_id, price, qty, to_ob_side(side), ob_tif, None)
        };

        let (_resting, maybe_trade) = match book_outcome {
            Ok(res) => res,
            Err(err) => {
                self.reject_staged_order(key, OrdRejReason::Other, ts)?;
                return Err(BridgeError::OrderBook(err));
            }
        };

        let accept_exec = self.next_exec_id()?;
        let vo_id = self.venue_order_id_for(ob_id)?;
        let _ = self.registry.apply(
            VenueInput::EngineAcceptNew {
                key,
                exec_id: accept_exec,
                venue_order_id: vo_id,
                ts,
            },
            &mut buf,
        )?;

        let mut touched_keys = vec![key];
        let mut trade_prices = Vec::new();
        let trade_count = if let Some(tr) = maybe_trade {
            let count = tr.match_result.trades().as_vec().len();
            trade_prices = self.apply_match_result(key, &tr.match_result, ts, &mut touched_keys)?;
            count
        } else {
            0
        };

        // For IOC limit orders, cancel any unfilled remainder in VenueRegistry.
        if tif == TimeInForce::Ioc {
            let view = self.registry.get_order(key)?;
            if !is_terminal(view.ord_status) {
                let cxl_exec = self.next_exec_id()?;
                let _ = self.registry.apply(
                    VenueInput::EngineAcceptCancel {
                        key,
                        exec_id: cxl_exec,
                        req_cl_ord_id: None,
                        ts,
                    },
                    &mut buf,
                )?;
            }
        }

        // Trigger any already-resting stop orders crossed by these trades BEFORE cascading
        // new child orders from this fill.
        self.trigger_stops_for_prices(&trade_prices, ts, &mut touched_keys)?;

        let (contingent_events, multileg_events) = self.cascade_updates(touched_keys, ts)?;
        Ok(SubmitOutcome {
            order_key: key,
            book_id: ob_id,
            trade_count,
            contingent_events,
            multileg_events,
        })
    }

    fn validate_child_spec(&self, spec: &ChildOrderSpec) -> Result<(), BridgeError> {
        if spec.instrument_id != self.instrument_id {
            return Err(BridgeError::Unsupported(
                "child instrument_id does not match venue symbol",
            ));
        }
        if spec.term_price_scale != self.price_scale || spec.term_qty_scale != self.qty_scale {
            return Err(BridgeError::Unsupported(
                "child term scales do not match venue scales",
            ));
        }
        if spec.qty.scale() != self.qty_scale {
            return Err(BridgeError::Unsupported(
                "child qty scale does not match venue qty_scale",
            ));
        }
        let qty_u64 = u64::try_from(spec.qty.mantissa())
            .map_err(|_| BridgeError::Conversion("negative child qty"))?;
        if spec.exec_inst != ExecInstFlags::NONE {
            return Err(BridgeError::Unsupported(
                "exec_inst flags are not supported on OrderBookVenue child orders",
            ));
        }
        if spec.min_qty.is_some() {
            return Err(BridgeError::Unsupported(
                "min_qty is not supported on OrderBookVenue child orders",
            ));
        }
        if spec.price_spec != PriceSpec::None {
            return Err(BridgeError::Unsupported(
                "price_spec is not supported on OrderBookVenue child orders",
            ));
        }

        let validate_px = |px: Price| -> Result<u128, BridgeError> {
            if px.scale() != self.price_scale {
                return Err(BridgeError::Unsupported(
                    "child price scale does not match venue price_scale",
                ));
            }
            u128::try_from(px.mantissa())
                .map_err(|_| BridgeError::Conversion("negative child price"))
        };

        let validate_display = |disp: Option<NonZeroQty>| -> Result<(), BridgeError> {
            if let Some(d) = disp {
                if d.scale() != self.qty_scale {
                    return Err(BridgeError::Unsupported(
                        "child display_qty scale does not match venue qty_scale",
                    ));
                }
                let d_u64 = u64::try_from(d.mantissa())
                    .map_err(|_| BridgeError::Conversion("negative child display_qty"))?;
                if d_u64 == 0 || d_u64 >= qty_u64 {
                    return Err(BridgeError::Conversion(
                        "iceberg display_qty must be strictly between 0 and total qty",
                    ));
                }
            }
            Ok(())
        };

        match spec.ord_type {
            OrdType::Limit => {
                let lim = spec.limit_px.ok_or(BridgeError::Unsupported(
                    "Limit child order requires limit_px",
                ))?;
                let _ = validate_px(lim)?;
                if spec.stop_px.is_some() {
                    return Err(BridgeError::Unsupported(
                        "Limit child order must not specify stop_px",
                    ));
                }
                if matches!(spec.tif, TimeInForce::Day | TimeInForce::Gtd)
                    && spec.expire_at.is_none()
                {
                    return Err(BridgeError::Unsupported(
                        "DAY and GTD child orders require explicit expire_at",
                    ));
                }
                let _ = to_ob_tif(spec.tif, spec.expire_at)?;
                validate_display(spec.display_qty)?;
            }
            OrdType::Market => {
                if spec.limit_px.is_some() || spec.stop_px.is_some() {
                    return Err(BridgeError::Unsupported(
                        "Market child order must not specify limit_px or stop_px",
                    ));
                }
                if spec.display_qty.is_some() {
                    return Err(BridgeError::Unsupported(
                        "Market child order must not specify display_qty",
                    ));
                }
                if spec.tif != TimeInForce::Ioc {
                    return Err(BridgeError::Unsupported(
                        "Market child order requires TimeInForce::Ioc",
                    ));
                }
            }
            OrdType::Stop => {
                let stop = spec.stop_px.ok_or(BridgeError::Unsupported(
                    "Stop child order requires stop_px",
                ))?;
                let _ = validate_px(stop)?;
                if spec.limit_px.is_some() {
                    return Err(BridgeError::Unsupported(
                        "Stop child order must not specify limit_px",
                    ));
                }
                if spec.display_qty.is_some() {
                    return Err(BridgeError::Unsupported(
                        "Stop child order must not specify display_qty",
                    ));
                }
                if matches!(spec.tif, TimeInForce::Day | TimeInForce::Gtd)
                    && spec.expire_at.is_none()
                {
                    return Err(BridgeError::Unsupported(
                        "DAY and GTD child orders require explicit expire_at",
                    ));
                }
                if !matches!(
                    spec.tif,
                    TimeInForce::Gtc | TimeInForce::Ioc | TimeInForce::Day | TimeInForce::Gtd
                ) {
                    return Err(BridgeError::Unsupported(
                        "Stop child order time-in-force not supported",
                    ));
                }
            }
            OrdType::StopLimit => {
                let stop = spec.stop_px.ok_or(BridgeError::Unsupported(
                    "StopLimit child order requires stop_px",
                ))?;
                let lim = spec.limit_px.ok_or(BridgeError::Unsupported(
                    "StopLimit child order requires limit_px",
                ))?;
                let _ = validate_px(stop)?;
                let _ = validate_px(lim)?;
                if matches!(spec.tif, TimeInForce::Day | TimeInForce::Gtd)
                    && spec.expire_at.is_none()
                {
                    return Err(BridgeError::Unsupported(
                        "DAY and GTD child orders require explicit expire_at",
                    ));
                }
                let _ = to_ob_tif(spec.tif, spec.expire_at)?;
                validate_display(spec.display_qty)?;
            }
            _ => {
                return Err(BridgeError::Unsupported(
                    "child order type not supported by OrderBookVenue",
                ));
            }
        }

        Ok(())
    }

    fn submit_stop_inner(
        &mut self,
        spec: &ChildOrderSpec,
        ts: Timestamp,
    ) -> Result<SubmitOutcome, BridgeError> {
        let stop_px = spec
            .stop_px
            .ok_or(BridgeError::Unsupported("stop order missing stop_px"))?;
        let stop_u128 = u128::try_from(stop_px.mantissa())
            .map_err(|_| BridgeError::Conversion("negative stop price"))?;
        let limit_u128 = match spec.limit_px {
            Some(lp) => Some(
                u128::try_from(lp.mantissa())
                    .map_err(|_| BridgeError::Conversion("negative limit price"))?,
            ),
            None => None,
        };
        let qty_u64 = u64::try_from(spec.qty.mantissa())
            .map_err(|_| BridgeError::Conversion("negative stop qty"))?;
        let disp_u64 = match spec.display_qty {
            Some(d) => Some(
                u64::try_from(d.mantissa())
                    .map_err(|_| BridgeError::Conversion("negative display_qty"))?,
            ),
            None => None,
        };
        let ord_qty = Qty::try_new(spec.qty.mantissa(), self.qty_scale)?;
        let disp_qty = match spec.display_qty {
            Some(d) => Some(Qty::try_new(d.mantissa(), self.qty_scale)?),
            None => None,
        };

        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let rep_id = self.next_exec_id()?;
        let res = self.registry.apply(
            VenueInput::ClientNewOrder {
                cl_ord_id: spec.cl_ord_id,
                report_exec_id: rep_id,
                instrument_id: self.instrument_id,
                side: spec.side,
                ord_type: spec.ord_type,
                tif: spec.tif,
                term_price_scale: self.price_scale,
                term_qty_scale: self.qty_scale,
                qty: ord_qty,
                limit_px: spec.limit_px,
                stop_px: Some(stop_px),
                expire_at: spec.expire_at,
                exec_inst: ExecInstFlags::NONE,
                display_qty: disp_qty,
                min_qty: None,
                price_spec: PriceSpec::None,
                user_data: spec.user_data,
                ts,
            },
            &mut buf,
        )?;
        let key = res
            .key
            .ok_or(BridgeError::Conversion("missing order key"))?;
        let ob_id = self.alloc_book_id(key, spec.cl_ord_id);

        let accept_exec = self.next_exec_id()?;
        let vo_id = self.venue_order_id_for(ob_id)?;
        let _ = self.registry.apply(
            VenueInput::EngineAcceptNew {
                key,
                exec_id: accept_exec,
                venue_order_id: vo_id,
                ts,
            },
            &mut buf,
        )?;

        // Hold stop order OUTSIDE `self.book` until triggered by a crossing trade or
        // `evaluate_stops`.
        self.stop_orders.insert(
            key,
            RestingStopOrder {
                key,
                ob_id,
                side: spec.side,
                ord_type: spec.ord_type,
                tif: spec.tif,
                qty: qty_u64,
                stop_px: stop_u128,
                limit_px: limit_u128,
                display_qty: disp_u64,
                expire_at: spec.expire_at,
            },
        );

        Ok(SubmitOutcome {
            order_key: key,
            book_id: ob_id,
            trade_count: 0,
            contingent_events: Vec::new(),
            multileg_events: Vec::new(),
        })
    }

    fn trigger_stops_for_prices(
        &mut self,
        prices: &[u128],
        ts: Timestamp,
        touched_keys: &mut Vec<OrderKey>,
    ) -> Result<(), BridgeError> {
        if prices.is_empty() || self.stop_orders.is_empty() {
            return Ok(());
        }

        let mut price_queue: VecDeque<u128> = prices.iter().copied().collect();
        while let Some(ref_px) = price_queue.pop_front() {
            let to_trigger: Vec<OrderKey> = self
                .stop_orders
                .values()
                .filter(|s| match s.side {
                    Side::Sell => ref_px <= s.stop_px,
                    Side::Buy => ref_px >= s.stop_px,
                })
                .map(|s| s.key)
                .collect();

            for key in to_trigger {
                let Some(stop) = self.stop_orders.remove(&key) else {
                    continue;
                };
                let new_prices = self.activate_triggered_stop(stop, ts, touched_keys)?;
                price_queue.extend(new_prices);
            }
        }
        Ok(())
    }

    fn activate_triggered_stop(
        &mut self,
        stop: RestingStopOrder,
        ts: Timestamp,
        touched_keys: &mut Vec<OrderKey>,
    ) -> Result<Vec<u128>, BridgeError> {
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let _ = self.registry.apply(
            VenueInput::EngineTriggerStop {
                key: stop.key,
                exec_id: None,
                triggered_stop_px: None,
                activated_limit_px: None,
                ts,
            },
            &mut buf,
        )?;
        touched_keys.push(stop.key);

        match stop.ord_type {
            OrdType::Stop => {
                self.preflight_match_capacity(stop.key, stop.side, None, stop.qty)?;
                let match_result =
                    match self
                        .book
                        .submit_market_order(stop.ob_id, stop.qty, to_ob_side(stop.side))
                    {
                        Ok(mr) => Some(mr),
                        Err(OrderBookError::InsufficientLiquidity { .. }) => None,
                        Err(err) => return Err(BridgeError::OrderBook(err)),
                    };
                let trade_prices = if let Some(mr) = match_result {
                    self.apply_match_result(stop.key, &mr, ts, touched_keys)?
                } else {
                    Vec::new()
                };
                let view = self.registry.get_order(stop.key)?;
                if !is_terminal(view.ord_status) {
                    let cxl_exec = self.next_exec_id()?;
                    let _ = self.registry.apply(
                        VenueInput::EngineAcceptCancel {
                            key: stop.key,
                            exec_id: cxl_exec,
                            req_cl_ord_id: None,
                            ts,
                        },
                        &mut buf,
                    )?;
                }
                Ok(trade_prices)
            }
            OrdType::StopLimit => {
                let price = stop.limit_px.ok_or(BridgeError::Unsupported(
                    "StopLimit missing limit_px on trigger",
                ))?;
                let ob_tif = to_ob_tif(stop.tif, stop.expire_at)?;
                self.preflight_match_capacity(stop.key, stop.side, Some(price), stop.qty)?;
                let book_outcome = if let Some(visible) = stop.display_qty {
                    let hidden = stop.qty - visible;
                    let order = ObOrderType::IcebergOrder {
                        id: stop.ob_id,
                        price: ObPrice::new(price),
                        visible_quantity: ObQty::new(visible),
                        hidden_quantity: ObQty::new(hidden),
                        side: to_ob_side(stop.side),
                        user_id: ObHash32::zero(),
                        timestamp: ObTimestampMs::new(ts.0 / 1_000_000),
                        time_in_force: ob_tif,
                        extra_fields: (),
                    };
                    self.book.add_order_with_result(order)
                } else {
                    self.book.add_limit_order_with_result(
                        stop.ob_id,
                        price,
                        stop.qty,
                        to_ob_side(stop.side),
                        ob_tif,
                        None,
                    )
                };
                let (_resting, maybe_trade) = book_outcome?;
                let trade_prices = if let Some(tr) = maybe_trade {
                    self.apply_match_result(stop.key, &tr.match_result, ts, touched_keys)?
                } else {
                    Vec::new()
                };
                if stop.tif == TimeInForce::Ioc {
                    let view = self.registry.get_order(stop.key)?;
                    if !is_terminal(view.ord_status) {
                        let cxl_exec = self.next_exec_id()?;
                        let _ = self.registry.apply(
                            VenueInput::EngineAcceptCancel {
                                key: stop.key,
                                exec_id: cxl_exec,
                                req_cl_ord_id: None,
                                ts,
                            },
                            &mut buf,
                        )?;
                    }
                }
                Ok(trade_prices)
            }
            _ => Err(BridgeError::Unsupported("unexpected stop order type")),
        }
    }

    /// Preflights execution ledger capacity for the taker and every resting maker on the opposite
    /// side of `self.book` that could be filled by this order, preventing book/registry divergence.
    fn preflight_match_capacity(
        &self,
        taker_key: OrderKey,
        taker_side: Side,
        taker_limit_px: Option<u128>,
        taker_qty: u64,
    ) -> Result<(), BridgeError> {
        let opp_side = match taker_side {
            Side::Buy => ObSide::Sell,
            Side::Sell => ObSide::Buy,
        };

        // Collect all opposite-side resting orders whose price crosses the taker.
        let mut crossable: Vec<(u128, u64, ObId)> = self
            .book
            .get_all_orders()
            .into_iter()
            .filter(|o| o.side() == opp_side)
            .filter(|o| {
                let px = o.price().as_u128();
                match (taker_side, taker_limit_px) {
                    (_, None) => true,
                    (Side::Buy, Some(lim)) => px <= lim,
                    (Side::Sell, Some(lim)) => px >= lim,
                }
            })
            .map(|o| {
                (
                    o.price().as_u128(),
                    o.visible_quantity()
                        .as_u64()
                        .saturating_add(o.hidden_quantity().as_u64()),
                    o.id(),
                )
            })
            .collect();

        if crossable.is_empty() {
            return Ok(());
        }

        // Sort by matching price priority (ascending for asks, descending for bids).
        match taker_side {
            Side::Buy => crossable.sort_by_key(|&(px, _, _)| px),
            Side::Sell => crossable.sort_by_key(|a| std::cmp::Reverse(a.0)),
        }

        // Walk crossable levels until `taker_qty` is covered, checking every maker up through
        // the boundary price level (conservative against intra-level FIFO tie-breaking).
        let mut remaining = taker_qty;
        let mut boundary_px: Option<u128> = None;
        let mut needed_fills: u32 = 0;

        for (px, maker_qty, ob_id) in crossable {
            if remaining == 0 && boundary_px != Some(px) {
                break;
            }
            if let Some(&maker_key) = self.book_to_key.get(&ob_id) {
                let maker_view = self.registry.get_order(maker_key)?;
                if maker_view.ledger_remaining_share < 1 {
                    return Err(BridgeError::Ordstate(OrdstateError::Storage(
                        StorageError::LedgerCapacityExceeded {
                            resource: "maker_execution_ledger",
                        },
                    )));
                }
            }
            needed_fills = needed_fills.saturating_add(1);
            if remaining > 0 {
                remaining = remaining.saturating_sub(maker_qty);
                if remaining == 0 {
                    boundary_px = Some(px);
                }
            }
        }

        let taker_view = self.registry.get_order(taker_key)?;
        if taker_view.ledger_remaining_share < needed_fills {
            return Err(BridgeError::Ordstate(OrdstateError::Storage(
                StorageError::LedgerCapacityExceeded {
                    resource: "taker_execution_ledger",
                },
            )));
        }

        Ok(())
    }

    fn reject_staged_order(
        &mut self,
        key: OrderKey,
        reason: OrdRejReason,
        ts: Timestamp,
    ) -> Result<(), BridgeError> {
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let rej_exec = self.next_exec_id()?;
        let _ = self.registry.apply(
            VenueInput::EngineRejectNew {
                key,
                exec_id: rej_exec,
                reason,
                venue_code: 0,
                ts,
            },
            &mut buf,
        )?;
        self.remove_book_mapping(key);
        Ok(())
    }

    fn cancel_order_inner(
        &mut self,
        key: OrderKey,
        req_cl_ord_id: ClOrdId,
        ts: Timestamp,
    ) -> Result<(Vec<ContingentEvent>, Vec<MultiLegEvent>), BridgeError> {
        let orig_cl = *self
            .key_to_cl
            .get(&key)
            .ok_or(BridgeError::UnknownOrder(key))?;
        let ob_id = *self
            .key_to_book
            .get(&key)
            .ok_or(BridgeError::UnknownOrder(key))?;

        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let rep_id = self.next_exec_id()?;
        let res = self.registry.apply(
            VenueInput::ClientCancelRequest {
                cl_ord_id: req_cl_ord_id,
                orig_cl_ord_id: orig_cl,
                report_exec_id: rep_id,
                ts,
            },
            &mut buf,
        )?;

        // Inspect outputs BEFORE touching the book: if the registry rejected the cancel
        // request (e.g. duplicate ClOrdId) or did not stage a pending cancel, stop here.
        for out in buf.iter().take(res.outputs_written).flatten() {
            if let VenueOutput::EmitCancelReject { cxl_rej_reason, .. } = out {
                return Err(BridgeError::CancelRejected(*cxl_rej_reason));
            }
        }
        if !self.registry.get_order(key)?.has_pending_cancel {
            return Err(BridgeError::CancelRejected(CxlRejReason::Other));
        }

        // Untriggered stop orders live in `self.stop_orders` rather than `self.book`.
        if self.stop_orders.remove(&key).is_none()
            && let Err(err) = self.book.cancel_order(ob_id)
        {
            let _ = self.registry.apply(
                VenueInput::EngineRejectCancel {
                    key,
                    req_cl_ord_id,
                    reason: CxlRejReason::Other,
                    venue_code: 0,
                    ts,
                },
                &mut buf,
            );
            return Err(BridgeError::OrderBook(err));
        }

        let cxl_exec = self.next_exec_id()?;
        let _ = self.registry.apply(
            VenueInput::EngineAcceptCancel {
                key,
                exec_id: cxl_exec,
                req_cl_ord_id: Some(req_cl_ord_id),
                ts,
            },
            &mut buf,
        )?;

        self.cascade_updates(vec![key], ts)
    }

    fn apply_match_result(
        &mut self,
        taker_key: OrderKey,
        mr: &ObMatchResult,
        ts: Timestamp,
        touched_keys: &mut Vec<OrderKey>,
    ) -> Result<Vec<u128>, BridgeError> {
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let mut trade_prices = Vec::with_capacity(mr.trades().as_vec().len());
        for tx in mr.trades().as_vec() {
            let px_u128 = tx.price().as_u128();
            trade_prices.push(px_u128);
            let fill_qty_i64 = i64::try_from(tx.quantity().as_u64())
                .map_err(|_| BridgeError::Conversion("fill qty exceeds i64"))?;
            let fill_px_i64 = i64::try_from(px_u128)
                .map_err(|_| BridgeError::Conversion("fill price exceeds i64"))?;
            let last_qty = NonZeroQty::try_new(fill_qty_i64, self.qty_scale)?;
            let last_px = Price::try_new(fill_px_i64, self.price_scale)?;

            // Taker fill
            let taker_exec = self.next_exec_id()?;
            let _ = self.registry.apply(
                VenueInput::EngineFill {
                    key: taker_key,
                    exec_id: taker_exec,
                    last_qty,
                    last_px,
                    ts,
                },
                &mut buf,
            )?;

            // Maker fill (if tracked by this venue)
            if let Some(&maker_key) = self.book_to_key.get(&tx.maker_order_id()) {
                let maker_exec = self.next_exec_id()?;
                let _ = self.registry.apply(
                    VenueInput::EngineFill {
                        key: maker_key,
                        exec_id: maker_exec,
                        last_qty,
                        last_px,
                        ts,
                    },
                    &mut buf,
                )?;
                touched_keys.push(maker_key);
            }
        }
        Ok(trade_prices)
    }

    /// Feeds all updated `OrderKey`s into `ContingentOrchestrator` and `MultiLegTracker`,
    /// executing any emitted `SubmitOrder` / `CancelOrder` actions deterministically until quiescent.
    fn cascade_updates(
        &mut self,
        initial_keys: Vec<OrderKey>,
        ts: Timestamp,
    ) -> Result<(Vec<ContingentEvent>, Vec<MultiLegEvent>), BridgeError> {
        let mut queue: VecDeque<OrderKey> = initial_keys.into_iter().collect();
        let mut all_c_events = Vec::new();
        let mut all_m_events = Vec::new();

        while let Some(key) = queue.pop_front() {
            let view = self.registry.get_order(key)?;
            let exact_notional = self.registry.order_notional(key)?;

            // 1. Multi-leg notifications with exact execution notional (#18).
            let m_ev = self
                .multileg
                .on_order_update_with_notional(key, &view, exact_notional)?;
            all_m_events.extend(m_ev);

            // 2. Contingent orchestrator notifications & action cascades.
            let step = self.contingent.on_order_update(key, &view, ts)?;
            all_c_events.extend(step.events);

            for action in step.actions {
                match action {
                    ContingentAction::SubmitOrder {
                        group_id,
                        role,
                        spec,
                        ts: action_ts,
                    } => {
                        let child_outcome = match spec.ord_type {
                            OrdType::Limit => {
                                let limit_px = spec.limit_px.ok_or(BridgeError::Unsupported(
                                    "triggered Limit child order without limit_px",
                                ))?;
                                let price_u128 =
                                    u128::try_from(limit_px.mantissa()).map_err(|_| {
                                        BridgeError::Conversion("negative child limit price")
                                    })?;
                                let qty_u64 = u64::try_from(spec.qty.mantissa())
                                    .map_err(|_| BridgeError::Conversion("negative child qty"))?;
                                let disp_u64 = match spec.display_qty {
                                    Some(d) => Some(u64::try_from(d.mantissa()).map_err(|_| {
                                        BridgeError::Conversion("negative child display_qty")
                                    })?),
                                    None => None,
                                };
                                self.submit_limit_inner(
                                    spec.cl_ord_id,
                                    spec.side,
                                    qty_u64,
                                    price_u128,
                                    spec.tif,
                                    spec.expire_at,
                                    disp_u64,
                                    spec.user_data,
                                    action_ts,
                                )?
                            }
                            OrdType::Market => {
                                let qty_u64 = u64::try_from(spec.qty.mantissa())
                                    .map_err(|_| BridgeError::Conversion("negative child qty"))?;
                                self.submit_market_inner(
                                    spec.cl_ord_id,
                                    spec.side,
                                    qty_u64,
                                    spec.user_data,
                                    action_ts,
                                )?
                            }
                            OrdType::Stop | OrdType::StopLimit => {
                                self.submit_stop_inner(&spec, action_ts)?
                            }
                            _ => {
                                return Err(BridgeError::Unsupported(
                                    "unsupported child order type in cascade",
                                ));
                            }
                        };
                        self.contingent.bind_triggered_leg(
                            group_id,
                            role,
                            child_outcome.order_key,
                        )?;
                        all_c_events.extend(child_outcome.contingent_events);
                        all_m_events.extend(child_outcome.multileg_events);
                        queue.push_back(child_outcome.order_key);
                    }
                    ContingentAction::CancelOrder {
                        order_key,
                        req_cl_ord_id,
                        ts: action_ts,
                        ..
                    } => {
                        let target_view = self.registry.get_order(order_key)?;
                        if !is_terminal(target_view.ord_status) {
                            let (c_ev, m_ev) =
                                self.cancel_order_inner(order_key, req_cl_ord_id, action_ts)?;
                            all_c_events.extend(c_ev);
                            all_m_events.extend(m_ev);
                        }
                    }
                    _ => {}
                }
            }
        }

        Ok((all_c_events, all_m_events))
    }

    fn alloc_book_id(&mut self, key: OrderKey, cl: ClOrdId) -> ObId {
        self.next_book_seq = self.next_book_seq.wrapping_add(1).max(1);
        let ob_id = ObId::from_u64(self.next_book_seq);
        self.key_to_book.insert(key, ob_id);
        self.book_to_key.insert(ob_id, key);
        self.key_to_cl.insert(key, cl);
        ob_id
    }

    fn remove_book_mapping(&mut self, key: OrderKey) {
        if let Some(ob_id) = self.key_to_book.remove(&key) {
            self.book_to_key.remove(&ob_id);
        }
        self.key_to_cl.remove(&key);
        self.stop_orders.remove(&key);
    }

    fn next_exec_id(&mut self) -> Result<ExecId, BridgeError> {
        self.next_exec_seq = self.next_exec_seq.wrapping_add(1).max(1);
        let s = format!("EX-{}", self.next_exec_seq);
        Ok(ExecId::try_new(s.as_bytes())?)
    }

    fn venue_order_id_for(&self, ob_id: ObId) -> Result<VenueOrderId, BridgeError> {
        let s = format!("VO-{ob_id}");
        Ok(VenueOrderId::try_new(s.as_bytes())?)
    }
}

fn to_ob_side(side: Side) -> ObSide {
    match side {
        Side::Buy => ObSide::Buy,
        Side::Sell => ObSide::Sell,
    }
}

fn to_ob_tif(tif: TimeInForce, expire_at: Option<Timestamp>) -> Result<ObTif, BridgeError> {
    match tif {
        TimeInForce::Gtc => Ok(ObTif::Gtc),
        TimeInForce::Ioc => Ok(ObTif::Ioc),
        TimeInForce::Fok => Ok(ObTif::Fok),
        TimeInForce::Day => Ok(ObTif::Day),
        TimeInForce::Gtd => {
            let exp = expire_at.ok_or(BridgeError::Unsupported(
                "GTD orders require explicit expire_at",
            ))?;
            Ok(ObTif::Gtd(exp.0 / 1_000_000))
        }
        _ => Err(BridgeError::Unsupported(
            "time-in-force not supported by OrderBook limit path",
        )),
    }
}

const fn is_terminal(status: OrdStatus) -> bool {
    matches!(
        status,
        OrdStatus::Filled | OrdStatus::Canceled | OrdStatus::Rejected | OrdStatus::Expired
    )
}
