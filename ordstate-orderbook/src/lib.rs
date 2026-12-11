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

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use orderbook_rs::{
    Clock, Id as ObId, OrderBook, OrderBookError, Side as ObSide, TimeInForce as ObTif,
};
use ordstate_contingent::{
    ChildOrderSpec, ContingentAction, ContingentError, ContingentEvent, ContingentOrchestrator,
    GroupId, LegRole, MultiLegError, MultiLegEvent, MultiLegId, MultiLegLegSpec, MultiLegTracker,
    OcoCancelPolicy, TriggerPolicy,
};
use ordstate_core::prelude::{
    ClOrdId, CxlRejReason, ExecId, ExecInstFlags, FieldUpdate, IdError, InstrumentId,
    MAX_OUTPUTS_PER_CALL, MathError, NonZeroQty, OrdRejReason, OrdStatus, OrdType, OrderKey,
    OrderView, OrdstateError, Price, PriceSpec, Qty, RegistryConfig, Side, StorageError,
    TimeInForce, Timestamp, UserData, VenueInput, VenueOrderId, VenueOutput, VenueRegistry,
};
use pricelevel::{
    Hash32 as ObHash32, MatchResult as ObMatchResult, OrderType as ObOrderType,
    OrderUpdate as ObOrderUpdate, Price as ObPrice, Quantity as ObQty,
    TimestampMs as ObTimestampMs,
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

/// Deterministic millisecond clock driven by caller-supplied [`Timestamp`] values.
#[derive(Debug)]
struct BridgeClock(AtomicU64);

impl BridgeClock {
    fn new() -> Self {
        Self(AtomicU64::new(0))
    }

    fn set_ts(&self, ts: Timestamp) {
        self.0.store(ts.0 / 1_000_000, Ordering::Relaxed);
    }
}

impl Clock for BridgeClock {
    fn now_millis(&self) -> ObTimestampMs {
        ObTimestampMs::new(self.0.load(Ordering::Relaxed))
    }
}

/// Authoritative single-symbol matching venue combining `ordstate-core`, `ordstate-contingent`,
/// and `orderbook-rs`.
pub struct OrderBookVenue {
    symbol: String,
    instrument_id: InstrumentId,
    price_scale: u8,
    qty_scale: u8,
    clock: Arc<BridgeClock>,
    book: OrderBook<()>,
    registry: VenueRegistry,
    max_ledger_entries: u32,
    max_execs_per_order: u32,
    max_seen_reports: u32,
    allow_venue_ledger_eviction: bool,
    ledger_used_by_order: HashMap<OrderKey, u32>,
    total_ledger_used: u32,
    contingent: ContingentOrchestrator,
    multileg: MultiLegTracker,
    key_to_book: BTreeMap<OrderKey, ObId>,
    book_to_key: HashMap<ObId, OrderKey>,
    key_to_cl: BTreeMap<OrderKey, ClOrdId>,
    stop_orders: BTreeMap<OrderKey, RestingStopOrder>,
    expiring_orders: BTreeSet<(Timestamp, OrderKey)>,
    order_expiry: HashMap<OrderKey, Timestamp>,
    next_book_seq: u64,
    next_exec_seq: u64,
    next_internal_cl_seq: u64,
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
        Self::try_new_inner(
            symbol,
            price_scale,
            qty_scale,
            config,
            ContingentOrchestrator::new(),
            MultiLegTracker::new(),
        )
    }

    /// Creates a new [`OrderBookVenue`] with a custom identifier prefix for internal
    /// contingent and multi-leg request IDs.
    ///
    /// # Errors
    /// Returns [`BridgeError::Id`] or [`BridgeError::Ordstate`] if `symbol` or `config` is invalid.
    pub fn try_new_with_id_prefix(
        symbol: &str,
        price_scale: u8,
        qty_scale: u8,
        config: RegistryConfig,
        id_prefix: impl Into<String>,
    ) -> Result<Self, BridgeError> {
        let prefix = id_prefix.into();
        Self::try_new_inner(
            symbol,
            price_scale,
            qty_scale,
            config,
            ContingentOrchestrator::with_id_prefix(prefix.clone())?,
            MultiLegTracker::with_id_prefix(prefix)?,
        )
    }

    fn try_new_inner(
        symbol: &str,
        price_scale: u8,
        qty_scale: u8,
        config: RegistryConfig,
        contingent: ContingentOrchestrator,
        multileg: MultiLegTracker,
    ) -> Result<Self, BridgeError> {
        let instrument_id = InstrumentId::try_new(symbol.as_bytes())?;
        let max_ledger_entries = config.max_ledger_entries;
        let max_execs_per_order = config.max_execs_per_order;
        let max_seen_reports = config.max_seen_reports;
        let allow_venue_ledger_eviction = config.allow_venue_ledger_eviction;
        let registry = VenueRegistry::try_new(config)?;
        let clock = Arc::new(BridgeClock::new());
        let book = OrderBook::with_clock(symbol, clock.clone());
        Ok(Self {
            symbol: symbol.to_string(),
            instrument_id,
            price_scale,
            qty_scale,
            clock,
            book,
            registry,
            max_ledger_entries,
            max_execs_per_order,
            max_seen_reports,
            allow_venue_ledger_eviction,
            ledger_used_by_order: HashMap::new(),
            total_ledger_used: 0,
            contingent,
            multileg,
            key_to_book: BTreeMap::new(),
            book_to_key: HashMap::new(),
            key_to_cl: BTreeMap::new(),
            stop_orders: BTreeMap::new(),
            expiring_orders: BTreeSet::new(),
            order_expiry: HashMap::new(),
            next_book_seq: 0,
            next_exec_seq: 0,
            next_internal_cl_seq: 0,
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
        let (exp_c_ev, exp_m_ev) = self.expire_due(ts)?;
        let cl = ClOrdId::try_new(cl_ord_id.as_bytes())?;
        let mut outcome =
            self.submit_limit_inner(cl, side, qty, price, tif, expire_at, None, UserData(0), ts)?;
        if !exp_c_ev.is_empty() {
            let mut merged = exp_c_ev;
            merged.extend(outcome.contingent_events);
            outcome.contingent_events = merged;
        }
        if !exp_m_ev.is_empty() {
            let mut merged = exp_m_ev;
            merged.extend(outcome.multileg_events);
            outcome.multileg_events = merged;
        }
        Ok(outcome)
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
        let (exp_c_ev, exp_m_ev) = self.expire_due(ts)?;
        let cl = ClOrdId::try_new(cl_ord_id.as_bytes())?;
        let mut outcome = self.submit_limit_inner(
            cl,
            side,
            total_qty,
            price,
            tif,
            None,
            Some(visible_qty),
            UserData(0),
            ts,
        )?;
        if !exp_c_ev.is_empty() {
            let mut merged = exp_c_ev;
            merged.extend(outcome.contingent_events);
            outcome.contingent_events = merged;
        }
        if !exp_m_ev.is_empty() {
            let mut merged = exp_m_ev;
            merged.extend(outcome.multileg_events);
            outcome.multileg_events = merged;
        }
        Ok(outcome)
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
        let (exp_c_ev, exp_m_ev) = self.expire_due(ts)?;
        let cl = ClOrdId::try_new(cl_ord_id.as_bytes())?;
        let mut outcome = self.submit_market_inner(cl, side, qty, UserData(0), ts)?;
        if !exp_c_ev.is_empty() {
            let mut merged = exp_c_ev;
            merged.extend(outcome.contingent_events);
            outcome.contingent_events = merged;
        }
        if !exp_m_ev.is_empty() {
            let mut merged = exp_m_ev;
            merged.extend(outcome.multileg_events);
            outcome.multileg_events = merged;
        }
        Ok(outcome)
    }

    /// Expires all resting book orders and untriggered stop orders whose `expire_at <= now`,
    /// removing them from the book, applying `EngineExpire` in `VenueRegistry`, and cascading
    /// any contingent or multi-leg updates.
    ///
    /// Expiry uses the caller-supplied `now` timestamp rather than the wall clock so backtests
    /// and deterministic replays behave identically.
    ///
    /// # Errors
    /// Returns [`BridgeError`] if expiry or cascade processing fails.
    pub fn expire_due(
        &mut self,
        now: Timestamp,
    ) -> Result<(Vec<ContingentEvent>, Vec<MultiLegEvent>), BridgeError> {
        self.clock.set_ts(now);
        if self
            .expiring_orders
            .first()
            .is_none_or(|&(exp, _)| exp > now)
        {
            return Ok((Vec::new(), Vec::new()));
        }

        let mut due_keys = Vec::new();
        while let Some(&(exp, key)) = self.expiring_orders.first() {
            if exp > now {
                break;
            }
            let _ = self.expiring_orders.pop_first();
            self.order_expiry.remove(&key);
            due_keys.push(key);
        }

        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let mut touched_keys = Vec::new();
        for key in due_keys {
            let Ok(view) = self.registry.get_order(key) else {
                continue;
            };
            if is_terminal(view.ord_status) {
                continue;
            }
            if self.stop_orders.remove(&key).is_none()
                && let Some(&ob_id) = self.key_to_book.get(&key)
            {
                let _ = self.book.cancel_order(ob_id);
            }
            let exp_exec = self.next_exec_id()?;
            let _ = self.registry.apply(
                VenueInput::EngineExpire {
                    key,
                    exec_id: exp_exec,
                    expected_deadline_rev: None,
                    ts: now,
                },
                &mut buf,
            )?;
            touched_keys.push(key);
        }

        if touched_keys.is_empty() {
            return Ok((Vec::new(), Vec::new()));
        }
        self.cascade_updates(touched_keys, now)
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
        if let Err(err) = self.preflight_match_capacity(key, side, None, qty, false) {
            self.reject_staged_order(key, OrdRejReason::Other, ts)?;
            return Err(err);
        }

        self.clock.set_ts(ts);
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
        let (mut c_ev, mut m_ev) = self.expire_due(ts)?;
        let req_cl = ClOrdId::try_new(req_cl_ord_id.as_bytes())?;
        let (c2, m2) = self.cancel_order_inner(key, req_cl, ts)?;
        c_ev.extend(c2);
        m_ev.extend(m2);
        Ok((c_ev, m_ev))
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

        if let Some(used) = self.ledger_used_by_order.remove(&key) {
            self.total_ledger_used = self.total_ledger_used.saturating_sub(used);
        }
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
        let (mut c_ev, mut m_ev) = self.expire_due(ts)?;
        let mut touched_keys = Vec::new();
        self.trigger_stops_for_prices(&[reference_price], ts, &mut touched_keys)?;
        if touched_keys.is_empty() {
            return Ok((c_ev, m_ev));
        }
        let (c2, m2) = self.cascade_updates(touched_keys, ts)?;
        c_ev.extend(c2);
        m_ev.extend(m2);
        Ok((c_ev, m_ev))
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
        if matches!(tif, TimeInForce::Day | TimeInForce::Gtd) {
            let Some(exp) = expire_at else {
                return Err(BridgeError::Unsupported(
                    "DAY and GTD orders require explicit expire_at via submit_limit_with_expiry",
                ));
            };
            if exp <= ts {
                return Err(BridgeError::Unsupported(
                    "DAY/GTD order expire_at is already in the past",
                ));
            }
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
        if let Err(err) =
            self.preflight_match_capacity(key, side, Some(price), qty, tif == TimeInForce::Fok)
        {
            self.reject_staged_order(key, OrdRejReason::Other, ts)?;
            return Err(err);
        }

        self.clock.set_ts(ts);

        // IOC limit orders match immediately without resting and must preserve partial fills
        // rather than discarding them on `InsufficientLiquidity`.
        let maybe_match: Option<ObMatchResult> = if tif == TimeInForce::Ioc {
            match self
                .book
                .match_limit_order(ob_id, qty, to_ob_side(side), price)
            {
                Ok(mr) => Some(mr),
                Err(OrderBookError::InsufficientLiquidity { .. }) => None,
                Err(err) => {
                    self.reject_staged_order(key, OrdRejReason::Other, ts)?;
                    return Err(BridgeError::OrderBook(err));
                }
            }
        } else {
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
                self.book.add_limit_order_with_result(
                    ob_id,
                    price,
                    qty,
                    to_ob_side(side),
                    ob_tif,
                    None,
                )
            };

            match book_outcome {
                Ok((_resting, maybe_trade)) => maybe_trade.map(|tr| tr.match_result),
                Err(err) => {
                    self.reject_staged_order(key, OrdRejReason::Other, ts)?;
                    return Err(BridgeError::OrderBook(err));
                }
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
        let trade_count = if let Some(mr) = maybe_match {
            let count = mr.trades().as_vec().len();
            trade_prices = self.apply_match_result(key, &mr, ts, &mut touched_keys)?;
            count
        } else {
            0
        };

        // For IOC limit orders, cancel any unfilled remainder in VenueRegistry.
        let view = self.registry.get_order(key)?;
        if tif == TimeInForce::Ioc {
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
        } else if !is_terminal(view.ord_status)
            && let Some(exp) = expire_at
        {
            self.track_expiry(key, exp);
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
        if matches!(spec.tif, TimeInForce::Day | TimeInForce::Gtd) {
            let Some(exp) = spec.expire_at else {
                return Err(BridgeError::Unsupported(
                    "DAY and GTD stop orders require explicit expire_at",
                ));
            };
            if exp <= ts {
                return Err(BridgeError::Unsupported(
                    "DAY/GTD stop order expire_at is already in the past",
                ));
            }
        }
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
        if let Some(exp) = spec.expire_at {
            self.track_expiry(key, exp);
        }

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
                let Some(&stop) = self.stop_orders.get(&key) else {
                    continue;
                };
                // Validate ledger capacity BEFORE removing the stop from `stop_orders` or
                // transitioning its state. If capacity is currently insufficient, keep the stop
                // pending rather than losing it or aborting the triggering trade's cascade.
                let limit_px_opt = match stop.ord_type {
                    OrdType::Stop => None,
                    OrdType::StopLimit => stop.limit_px,
                    _ => continue,
                };
                if self
                    .preflight_match_capacity(
                        stop.key,
                        stop.side,
                        limit_px_opt,
                        stop.qty,
                        stop.tif == TimeInForce::Fok,
                    )
                    .is_err()
                {
                    continue;
                }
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
        self.untrack_expiry(stop.key);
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
        self.clock.set_ts(ts);

        match stop.ord_type {
            OrdType::Stop => {
                let match_result = self
                    .book
                    .submit_market_order(stop.ob_id, stop.qty, to_ob_side(stop.side))
                    .ok();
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
                let Some(price) = stop.limit_px else {
                    self.close_unsolicited_if_open(stop.key, ts)?;
                    return Ok(Vec::new());
                };
                let Ok(ob_tif) = to_ob_tif(stop.tif, stop.expire_at) else {
                    self.close_unsolicited_if_open(stop.key, ts)?;
                    return Ok(Vec::new());
                };

                if stop.tif == TimeInForce::Ioc {
                    let match_result = self
                        .book
                        .match_limit_order(stop.ob_id, stop.qty, to_ob_side(stop.side), price)
                        .ok();
                    let trade_prices = if let Some(mr) = match_result {
                        self.apply_match_result(stop.key, &mr, ts, touched_keys)?
                    } else {
                        Vec::new()
                    };
                    self.close_unsolicited_if_open(stop.key, ts)?;
                    return Ok(trade_prices);
                }

                let book_outcome = if let Some(visible) = stop.display_qty {
                    let hidden = stop.qty.saturating_sub(visible);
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

                match book_outcome {
                    Ok((_resting, maybe_trade)) => {
                        let trade_prices = if let Some(tr) = maybe_trade {
                            self.apply_match_result(stop.key, &tr.match_result, ts, touched_keys)?
                        } else {
                            Vec::new()
                        };
                        let view = self.registry.get_order(stop.key)?;
                        if !is_terminal(view.ord_status)
                            && let Some(exp) = stop.expire_at
                        {
                            self.track_expiry(stop.key, exp);
                        }
                        Ok(trade_prices)
                    }
                    Err(_) => {
                        // Unfillable FOK or book rejection on a triggered stop: close the stop
                        // cleanly via unsolicited cancel so the orchestrator can react without
                        // aborting the triggering trade's cascade.
                        self.close_unsolicited_if_open(stop.key, ts)?;
                        Ok(Vec::new())
                    }
                }
            }
            _ => {
                self.close_unsolicited_if_open(stop.key, ts)?;
                Ok(Vec::new())
            }
        }
    }

    fn close_unsolicited_if_open(
        &mut self,
        key: OrderKey,
        ts: Timestamp,
    ) -> Result<(), BridgeError> {
        let view = self.registry.get_order(key)?;
        if !is_terminal(view.ord_status) {
            let mut buf = [None; MAX_OUTPUTS_PER_CALL];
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
        self.untrack_expiry(key);
        Ok(())
    }

    /// Preflights execution ledger and seen-report capacity for the taker and every resting maker
    /// that would actually trade in price-time priority, returning immediately in O(1) when the
    /// incoming order does not cross the best opposite price.
    fn preflight_match_capacity(
        &self,
        taker_key: OrderKey,
        taker_side: Side,
        taker_limit_px: Option<u128>,
        taker_qty: u64,
        is_fok: bool,
    ) -> Result<(), BridgeError> {
        let opp_side = match taker_side {
            Side::Buy => ObSide::Sell,
            Side::Sell => ObSide::Buy,
        };

        // O(1) fast path: return immediately if the book has no crossing liquidity.
        let best_opp = match taker_side {
            Side::Buy => self.book.best_ask(),
            Side::Sell => self.book.best_bid(),
        };
        let Some(best_px) = best_opp else {
            return Ok(());
        };
        if let Some(lim) = taker_limit_px {
            let crosses = match taker_side {
                Side::Buy => best_px <= lim,
                Side::Sell => best_px >= lim,
            };
            if !crosses {
                return Ok(());
            }
        }

        // Walk crossing price levels in strict price-time order, simulating iceberg visible-slice
        // replenishment and stopping as soon as `taker_qty` is covered.
        let mut remaining = taker_qty;
        let mut taker_fills: u32 = 0;
        let mut total_tracked_maker_fills: u32 = 0;
        let mut maker_fills: HashMap<OrderKey, u32> = HashMap::new();

        for level_res in self.book.levels_with_cumulative_depth(opp_side) {
            let level = level_res?;
            if let Some(lim) = taker_limit_px {
                let crosses = match taker_side {
                    Side::Buy => level.price <= lim,
                    Side::Sell => level.price >= lim,
                };
                if !crosses {
                    break;
                }
            }

            let orders = self.book.get_orders_at_price(level.price, opp_side);
            let mut fifo: VecDeque<(ObId, u64, u64)> = orders
                .into_iter()
                .map(|o| {
                    (
                        o.id(),
                        o.visible_quantity().as_u64(),
                        o.hidden_quantity().as_u64(),
                    )
                })
                .collect();

            while remaining > 0 {
                let Some((ob_id, vis, hid)) = fifo.pop_front() else {
                    break;
                };
                if vis == 0 {
                    if hid > 0 {
                        fifo.push_back((ob_id, hid, 0));
                    }
                    continue;
                }

                let consumed = remaining.min(vis);
                remaining -= consumed;
                taker_fills = taker_fills.saturating_add(1);

                if let Some(&maker_key) = self.book_to_key.get(&ob_id) {
                    let count = maker_fills.entry(maker_key).or_insert(0);
                    *count = count.saturating_add(1);
                    total_tracked_maker_fills = total_tracked_maker_fills.saturating_add(1);
                }

                if consumed == vis && hid > 0 {
                    let refresh = hid.min(vis);
                    fifo.push_back((ob_id, refresh, hid - refresh));
                }
            }

            if remaining == 0 {
                break;
            }
        }

        if taker_fills == 0 || (is_fok && remaining > 0) {
            return Ok(());
        }

        if self.allow_venue_ledger_eviction {
            if self.max_execs_per_order == 0 {
                return Err(BridgeError::Ordstate(OrdstateError::Storage(
                    StorageError::LedgerCapacityExceeded {
                        resource: "ledger_entries",
                    },
                )));
            }
            // Under eviction, an order with >= 1 existing ledger entry can self-evict its own
            // oldest entry; only orders without any ledger entry yet require a free global slot.
            let mut first_slots_needed: u32 = 1; // taker is newly staged with 0 fills
            for maker_key in maker_fills.keys() {
                if self
                    .ledger_used_by_order
                    .get(maker_key)
                    .copied()
                    .unwrap_or(0)
                    == 0
                {
                    first_slots_needed = first_slots_needed.saturating_add(1);
                }
            }
            let free_ledger_pool = self
                .max_ledger_entries
                .saturating_sub(self.total_ledger_used);
            if free_ledger_pool < first_slots_needed {
                return Err(BridgeError::Ordstate(OrdstateError::Storage(
                    StorageError::LedgerCapacityExceeded {
                        resource: "ledger_entries",
                    },
                )));
            }
            if self.max_seen_reports < self.total_ledger_used.saturating_add(first_slots_needed) {
                return Err(BridgeError::Ordstate(OrdstateError::Storage(
                    StorageError::LedgerCapacityExceeded {
                        resource: "seen_reports",
                    },
                )));
            }
            return Ok(());
        }

        let taker_view = self.registry.get_order(taker_key)?;
        if taker_view.ledger_remaining_share < taker_fills {
            return Err(BridgeError::Ordstate(OrdstateError::Storage(
                StorageError::LedgerCapacityExceeded {
                    resource: "taker_execution_ledger",
                },
            )));
        }

        for (maker_key, fills) in maker_fills {
            let maker_view = self.registry.get_order(maker_key)?;
            if maker_view.ledger_remaining_share < fills {
                return Err(BridgeError::Ordstate(OrdstateError::Storage(
                    StorageError::LedgerCapacityExceeded {
                        resource: "maker_execution_ledger",
                    },
                )));
            }
        }

        let total_ledger_needed = taker_fills.saturating_add(total_tracked_maker_fills);
        let free_ledger_pool = self
            .max_ledger_entries
            .saturating_sub(self.total_ledger_used);
        if free_ledger_pool < total_ledger_needed {
            return Err(BridgeError::Ordstate(OrdstateError::Storage(
                StorageError::LedgerCapacityExceeded {
                    resource: "ledger_entries",
                },
            )));
        }

        if taker_view.seen_reports_remaining < total_ledger_needed {
            return Err(BridgeError::Ordstate(OrdstateError::Storage(
                StorageError::LedgerCapacityExceeded {
                    resource: "seen_reports",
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
        // Immediately purge rejected submissions that never entered the book so callers
        // receiving `Err(...)` do not leak order slab slots.
        let _ = self.registry.apply(
            VenueInput::VenuePurge {
                key,
                confirm_discard_history: true,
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
        let orig_cl = self
            .registry
            .get_cl_ord_id(key)
            .ok()
            .or_else(|| self.key_to_cl.get(&key).copied())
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
        self.untrack_expiry(key);

        self.cascade_updates(vec![key], ts)
    }

    /// Cancels an active order internally via unsolicited `EngineAcceptCancel { req_cl_ord_id: None }`
    /// so internal contingent sibling cancels never collide with client `ClOrdId`s.
    fn cancel_order_unsolicited(
        &mut self,
        key: OrderKey,
        ts: Timestamp,
    ) -> Result<(), BridgeError> {
        let view = self.registry.get_order(key)?;
        if is_terminal(view.ord_status) {
            self.untrack_expiry(key);
            return Ok(());
        }

        if self.stop_orders.remove(&key).is_none()
            && let Some(&ob_id) = self.key_to_book.get(&key)
        {
            let _ = self.book.cancel_order(ob_id);
        }

        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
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
        self.untrack_expiry(key);
        Ok(())
    }

    /// Resizes an open resting book order or untriggered stop order in both `VenueRegistry` and
    /// `OrderBook` / `stop_orders`.
    fn resize_order_inner(
        &mut self,
        key: OrderKey,
        req_cl_ord_id: ClOrdId,
        new_qty: NonZeroQty,
        ts: Timestamp,
    ) -> Result<(), BridgeError> {
        let view = self.registry.get_order(key)?;
        if is_terminal(view.ord_status) {
            return Ok(());
        }
        let orig_cl = self.registry.get_cl_ord_id(key)?;
        let actual_req_cl = if self.registry.resolve_cl_ord_id(&req_cl_ord_id).is_some() {
            self.next_internal_cl_ord_id("rpl")?
        } else {
            req_cl_ord_id
        };

        let new_qty_val = Qty::try_new(new_qty.mantissa(), new_qty.scale())?;
        let new_leaves_i64 = new_qty
            .mantissa()
            .checked_sub(view.cum_executed.mantissa())
            .ok_or(BridgeError::Conversion("resize leaves qty underflow"))?;
        if new_leaves_i64 <= 0 {
            return Ok(());
        }
        let new_leaves = u64::try_from(new_leaves_i64)
            .map_err(|_| BridgeError::Conversion("negative resize leaves qty"))?;

        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let rep_id = self.next_exec_id()?;
        let res = self.registry.apply(
            VenueInput::ClientReplaceRequest {
                cl_ord_id: actual_req_cl,
                orig_cl_ord_id: orig_cl,
                report_exec_id: rep_id,
                new_qty: new_qty_val,
                new_limit_px: FieldUpdate::Keep,
                new_stop_px: FieldUpdate::Keep,
                new_expire_at: FieldUpdate::Keep,
                new_display_qty: FieldUpdate::Keep,
                new_min_qty: FieldUpdate::Keep,
                new_price_spec: FieldUpdate::Keep,
                ts,
            },
            &mut buf,
        )?;
        for out in buf.iter().take(res.outputs_written).flatten() {
            if let VenueOutput::EmitCancelReject { cxl_rej_reason, .. } = out {
                return Err(BridgeError::CancelRejected(*cxl_rej_reason));
            }
        }
        if !self.registry.get_order(key)?.has_pending_replace {
            return Err(BridgeError::CancelRejected(CxlRejReason::Other));
        }

        if let Some(stop) = self.stop_orders.get_mut(&key) {
            stop.qty = new_leaves;
        } else {
            let ob_id = *self
                .key_to_book
                .get(&key)
                .ok_or(BridgeError::UnknownOrder(key))?;
            self.clock.set_ts(ts);
            let book_res = if let Some(disp) = view.display_qty {
                let disp_u64 = u64::try_from(disp.mantissa()).unwrap_or(new_leaves);
                let price = view
                    .limit_px
                    .and_then(|p| u128::try_from(p.mantissa()).ok())
                    .ok_or(BridgeError::Conversion(
                        "missing limit_px on iceberg resize",
                    ))?;
                let vis = disp_u64.min(new_leaves);
                let hid = new_leaves.saturating_sub(vis);
                self.book.cancel_order(ob_id).and_then(|_| {
                    if hid > 0 {
                        let order = ObOrderType::IcebergOrder {
                            id: ob_id,
                            price: ObPrice::new(price),
                            visible_quantity: ObQty::new(vis),
                            hidden_quantity: ObQty::new(hid),
                            side: to_ob_side(view.side),
                            user_id: ObHash32::zero(),
                            timestamp: ObTimestampMs::new(ts.0 / 1_000_000),
                            time_in_force: ObTif::Gtc,
                            extra_fields: (),
                        };
                        self.book.add_order_with_result(order).map(|_| ())
                    } else {
                        self.book
                            .add_limit_order_with_result(
                                ob_id,
                                price,
                                new_leaves,
                                to_ob_side(view.side),
                                ObTif::Gtc,
                                None,
                            )
                            .map(|_| ())
                    }
                })
            } else {
                self.book
                    .update_order(ObOrderUpdate::UpdateQuantity {
                        order_id: ob_id,
                        new_quantity: ObQty::new(new_leaves),
                    })
                    .map(|_| ())
            };
            if let Err(err) = book_res {
                let _ = self.registry.apply(
                    VenueInput::EngineRejectReplace {
                        key,
                        req_cl_ord_id: actual_req_cl,
                        reason: CxlRejReason::Other,
                        venue_code: 0,
                        ts,
                    },
                    &mut buf,
                );
                return Err(BridgeError::OrderBook(err));
            }
        }

        let rpl_exec = self.next_exec_id()?;
        let _ = self.registry.apply(
            VenueInput::EngineAcceptReplace {
                key,
                exec_id: rpl_exec,
                req_cl_ord_id: actual_req_cl,
                new_venue_order_id: None,
                ts,
            },
            &mut buf,
        )?;
        self.key_to_cl.insert(key, actual_req_cl);
        Ok(())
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
            self.record_ledger_fill(taker_key);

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
                self.record_ledger_fill(maker_key);
                if let Ok(mv) = self.registry.get_order(maker_key)
                    && is_terminal(mv.ord_status)
                {
                    self.untrack_expiry(maker_key);
                }
                touched_keys.push(maker_key);
            }
        }
        if let Ok(tv) = self.registry.get_order(taker_key)
            && is_terminal(tv.ord_status)
        {
            self.untrack_expiry(taker_key);
        }
        Ok(trade_prices)
    }

    /// Feeds all updated `OrderKey`s into `ContingentOrchestrator` and `MultiLegTracker`,
    /// executing any emitted `SubmitOrder` / `CancelOrder` / `ResizeOrder` actions
    /// deterministically until quiescent.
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
                        // Skip submitting further legs if an earlier leg failure already
                        // transitioned this group to a terminal state.
                        if self
                            .contingent
                            .get_group(group_id)
                            .is_none_or(|g| g.status.is_terminal())
                        {
                            continue;
                        }
                        let submit_res = self.submit_contingent_child(&spec, action_ts);
                        match submit_res {
                            Ok(child_outcome) => {
                                self.contingent.bind_triggered_leg(
                                    group_id,
                                    role,
                                    child_outcome.order_key,
                                )?;
                                all_c_events.extend(child_outcome.contingent_events);
                                all_m_events.extend(child_outcome.multileg_events);
                                queue.push_back(child_outcome.order_key);
                            }
                            Err(_) => {
                                // Isolate child submission failure: cancel the group (and any
                                // already-submitted sibling legs) so the group reaches a terminal
                                // purgeable state, and emit UnprotectedPosition if the entry filled.
                                let entry_info =
                                    self.contingent.get_group(group_id).and_then(|g| {
                                        g.legs
                                            .iter()
                                            .find(|l| l.role == LegRole::Entry)
                                            .and_then(|l| l.order_key.map(|k| (k, l.cum_executed)))
                                    });
                                if let Ok(cancel_step) =
                                    self.contingent.cancel_group(group_id, action_ts)
                                {
                                    all_c_events.extend(cancel_step.events);
                                    for cxl_action in cancel_step.actions {
                                        if let ContingentAction::CancelOrder {
                                            order_key,
                                            ts: cxl_ts,
                                            ..
                                        } = cxl_action
                                            && self
                                                .cancel_order_unsolicited(order_key, cxl_ts)
                                                .is_ok()
                                        {
                                            queue.push_back(order_key);
                                        }
                                    }
                                }
                                if let Some((entry_key, executed_qty)) = entry_info
                                    && executed_qty.mantissa() > 0
                                {
                                    all_c_events.push(ContingentEvent::UnprotectedPosition {
                                        group_id,
                                        entry_key,
                                        executed_qty,
                                    });
                                }
                            }
                        }
                    }
                    ContingentAction::CancelOrder {
                        order_key,
                        ts: action_ts,
                        ..
                    } => {
                        let target_view = self.registry.get_order(order_key)?;
                        if !is_terminal(target_view.ord_status) {
                            self.cancel_order_unsolicited(order_key, action_ts)?;
                            queue.push_back(order_key);
                        }
                    }
                    ContingentAction::ResizeOrder {
                        order_key,
                        req_cl_ord_id,
                        new_qty,
                        ts: action_ts,
                        ..
                    } => {
                        if self
                            .resize_order_inner(order_key, req_cl_ord_id, new_qty, action_ts)
                            .is_ok()
                        {
                            queue.push_back(order_key);
                        }
                    }
                    _ => {
                        return Err(BridgeError::Unsupported(
                            "unsupported contingent action in cascade",
                        ));
                    }
                }
            }
        }

        Ok((all_c_events, all_m_events))
    }

    fn submit_contingent_child(
        &mut self,
        spec: &ChildOrderSpec,
        action_ts: Timestamp,
    ) -> Result<SubmitOutcome, BridgeError> {
        match spec.ord_type {
            OrdType::Limit => {
                let limit_px = spec.limit_px.ok_or(BridgeError::Unsupported(
                    "triggered Limit child order without limit_px",
                ))?;
                let price_u128 = u128::try_from(limit_px.mantissa())
                    .map_err(|_| BridgeError::Conversion("negative child limit price"))?;
                let qty_u64 = u64::try_from(spec.qty.mantissa())
                    .map_err(|_| BridgeError::Conversion("negative child qty"))?;
                let disp_u64 = match spec.display_qty {
                    Some(d) => Some(
                        u64::try_from(d.mantissa())
                            .map_err(|_| BridgeError::Conversion("negative child display_qty"))?,
                    ),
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
                )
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
                )
            }
            OrdType::Stop | OrdType::StopLimit => self.submit_stop_inner(spec, action_ts),
            _ => Err(BridgeError::Unsupported(
                "unsupported child order type in cascade",
            )),
        }
    }

    fn record_ledger_fill(&mut self, key: OrderKey) {
        let count = self.ledger_used_by_order.entry(key).or_insert(0);
        if self.allow_venue_ledger_eviction
            && (*count >= self.max_execs_per_order
                || self.total_ledger_used >= self.max_ledger_entries)
        {
            // VenueRegistry self-evicted an older entry of this order; net slot count unchanged.
            return;
        }
        *count = count.saturating_add(1);
        self.total_ledger_used = self.total_ledger_used.saturating_add(1);
    }

    fn track_expiry(&mut self, key: OrderKey, expire_at: Timestamp) {
        if let Some(prev) = self.order_expiry.insert(key, expire_at) {
            self.expiring_orders.remove(&(prev, key));
        }
        self.expiring_orders.insert((expire_at, key));
    }

    fn untrack_expiry(&mut self, key: OrderKey) {
        if let Some(exp) = self.order_expiry.remove(&key) {
            self.expiring_orders.remove(&(exp, key));
        }
    }

    fn next_internal_cl_ord_id(&mut self, tag: &str) -> Result<ClOrdId, BridgeError> {
        loop {
            self.next_internal_cl_seq = self.next_internal_cl_seq.wrapping_add(1).max(1);
            let s = format!("__{tag}-{}", self.next_internal_cl_seq);
            let cl = ClOrdId::try_new(s.as_bytes())?;
            if self.registry.resolve_cl_ord_id(&cl).is_none() {
                return Ok(cl);
            }
        }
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
        self.untrack_expiry(key);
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
        // DAY and GTD expiry is enforced deterministically in nanosecond resolution by
        // `OrderBookVenue::expire_due` using caller-supplied `Timestamp` values rather than
        // `orderbook-rs`'s wall-clock / millisecond GTD check.
        TimeInForce::Day | TimeInForce::Gtd => {
            if expire_at.is_none() {
                return Err(BridgeError::Unsupported(
                    "DAY and GTD orders require explicit expire_at",
                ));
            }
            Ok(ObTif::Gtc)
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
