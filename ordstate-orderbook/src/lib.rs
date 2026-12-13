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
use std::num::NonZeroU64;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use orderbook_rs::{
    Clock, Id as ObId, OrderBook, OrderBookError, Side as ObSide, TimeInForce as ObTif,
};
use ordstate_contingent::{
    ChildOrderSpec, ContingentAction, ContingentError, ContingentEvent, ContingentOrchestrator,
    GroupId, GroupKind, GroupStatus, LegRole, MultiLegError, MultiLegEvent, MultiLegId,
    MultiLegLegSpec, MultiLegTracker, OcoCancelPolicy, TriggerPolicy,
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
    /// New order was rejected by `VenueRegistry` before entering the order book.
    #[error("new order rejected by registry: {0:?}")]
    OrderRejected(OrdRejReason),
}

#[derive(Debug, Clone, Copy)]
struct RestingMaker {
    key: OrderKey,
    visible: u64,
    hidden: u64,
    replenish_amount: u64,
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
    arm_seq: u64,
    deferred: bool,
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
    allow_venue_ledger_eviction: bool,
    ledger_used_by_order: HashMap<OrderKey, u32>,
    total_ledger_used: u32,
    contingent: ContingentOrchestrator,
    multileg: MultiLegTracker,
    key_to_book: BTreeMap<OrderKey, ObId>,
    book_to_key: HashMap<ObId, OrderKey>,
    key_to_cl: BTreeMap<OrderKey, ClOrdId>,
    bid_levels: BTreeMap<u128, BTreeMap<u64, RestingMaker>>,
    ask_levels: BTreeMap<u128, BTreeMap<u64, RestingMaker>>,
    resting_index: HashMap<ObId, (Side, u128, u64)>,
    next_fifo_seq: u64,
    stop_orders: BTreeMap<OrderKey, RestingStopOrder>,
    buy_stop_index: BTreeMap<u128, BTreeSet<OrderKey>>,
    sell_stop_index: BTreeMap<u128, BTreeSet<OrderKey>>,
    deferred_buy_stops: BTreeMap<u128, BTreeSet<OrderKey>>,
    deferred_sell_stops: BTreeMap<u128, BTreeSet<OrderKey>>,
    deferred_buy_checked_to: Option<u128>,
    deferred_sell_checked_from: Option<u128>,
    deferred_buy_gen: u64,
    deferred_sell_gen: u64,
    next_stop_arm_seq: u64,
    expiring_orders: BTreeSet<(Timestamp, OrderKey)>,
    order_expiry: HashMap<OrderKey, Timestamp>,
    pending_contingent_events: Vec<ContingentEvent>,
    pending_multileg_events: Vec<MultiLegEvent>,
    last_ts: Timestamp,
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
            allow_venue_ledger_eviction,
            ledger_used_by_order: HashMap::new(),
            total_ledger_used: 0,
            contingent,
            multileg,
            key_to_book: BTreeMap::new(),
            book_to_key: HashMap::new(),
            key_to_cl: BTreeMap::new(),
            bid_levels: BTreeMap::new(),
            ask_levels: BTreeMap::new(),
            resting_index: HashMap::new(),
            next_fifo_seq: 0,
            stop_orders: BTreeMap::new(),
            buy_stop_index: BTreeMap::new(),
            sell_stop_index: BTreeMap::new(),
            deferred_buy_stops: BTreeMap::new(),
            deferred_sell_stops: BTreeMap::new(),
            deferred_buy_checked_to: None,
            deferred_sell_checked_from: None,
            deferred_buy_gen: 0,
            deferred_sell_gen: 0,
            next_stop_arm_seq: 0,
            expiring_orders: BTreeSet::new(),
            order_expiry: HashMap::new(),
            pending_contingent_events: Vec::new(),
            pending_multileg_events: Vec::new(),
            last_ts: Timestamp(0),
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
        let cl = ClOrdId::try_new(cl_ord_id.as_bytes())?;
        self.expire_due_internal(ts)?;
        let mut outcome = self.submit_limit_inner(
            cl,
            side,
            qty,
            price,
            tif,
            expire_at,
            None,
            UserData(0),
            ts,
            None,
        )?;
        self.prepend_pending_expiry(&mut outcome.contingent_events, &mut outcome.multileg_events);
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
        let cl = ClOrdId::try_new(cl_ord_id.as_bytes())?;
        self.expire_due_internal(ts)?;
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
            None,
        )?;
        self.prepend_pending_expiry(&mut outcome.contingent_events, &mut outcome.multileg_events);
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
        let cl = ClOrdId::try_new(cl_ord_id.as_bytes())?;
        self.expire_due_internal(ts)?;
        let mut outcome = self.submit_market_inner(cl, side, qty, UserData(0), ts, None)?;
        self.prepend_pending_expiry(&mut outcome.contingent_events, &mut outcome.multileg_events);
        Ok(outcome)
    }

    /// Drains any buffered contingent and multi-leg events (for example from confirmed
    /// expirations during a failed call or immediate cascades triggered during
    /// [`Self::register_oco`] / [`Self::register_oto`] / [`Self::register_bracket`]).
    #[must_use]
    pub fn drain_pending_events(&mut self) -> (Vec<ContingentEvent>, Vec<MultiLegEvent>) {
        self.drain_pending_expiry()
    }

    /// Expires all resting book orders and untriggered stop orders whose `expire_at <= now`,
    /// removing them from the book, applying `EngineExpire` in `VenueRegistry`, and cascading
    /// any contingent or multi-leg updates.
    ///
    /// Also drains any expiry events previously confirmed during a failed submission/cancel call
    /// so every confirmed expiry event is delivered to the caller exactly once.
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
        self.expire_due_internal(now)?;
        Ok(self.drain_pending_expiry())
    }

    fn expire_due_internal(&mut self, now: Timestamp) -> Result<(), BridgeError> {
        self.last_ts = now;
        self.clock.set_ts(now);
        if self
            .expiring_orders
            .first()
            .is_none_or(|&(exp, _)| exp > now)
        {
            return Ok(());
        }

        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let mut touched_keys = Vec::new();
        let mut first_err: Option<BridgeError> = None;
        // Pop each due key only after its registry expiration succeeds so a mid-loop error
        // never drops subsequent due keys from `expiring_orders` (#170).
        while let Some(&(exp, key)) = self.expiring_orders.first() {
            if exp > now {
                break;
            }
            let Ok(view) = self.registry.get_order(key) else {
                let _ = self.expiring_orders.pop_first();
                self.order_expiry.remove(&key);
                continue;
            };
            if is_terminal(view.ord_status) {
                let _ = self.expiring_orders.pop_first();
                self.order_expiry.remove(&key);
                continue;
            }
            let exp_exec = match self.next_exec_id() {
                Ok(id) => id,
                Err(err) => {
                    first_err = Some(err);
                    break;
                }
            };
            if let Err(err) = self.registry.apply(
                VenueInput::EngineExpire {
                    key,
                    exec_id: exp_exec,
                    expected_deadline_rev: None,
                    ts: now,
                },
                &mut buf,
            ) {
                first_err = Some(BridgeError::Ordstate(err));
                break;
            }
            let _ = self.expiring_orders.pop_first();
            self.order_expiry.remove(&key);
            if self.remove_stop_order(key).is_none()
                && let Some(&ob_id) = self.key_to_book.get(&key)
            {
                let _ = self.book.cancel_order(ob_id);
                if let Some(side) = self.remove_resting_maker(ob_id) {
                    self.on_book_side_changed(side);
                }
            }
            touched_keys.push(key);
        }

        if !touched_keys.is_empty() {
            match self.cascade_updates(touched_keys, now) {
                Ok((c_ev, m_ev)) => {
                    self.pending_contingent_events.extend(c_ev);
                    self.pending_multileg_events.extend(m_ev);
                }
                Err(err) => {
                    if first_err.is_none() {
                        first_err = Some(err);
                    }
                }
            }
        }
        if let Some(err) = first_err {
            return Err(err);
        }
        Ok(())
    }

    fn submit_market_inner(
        &mut self,
        cl: ClOrdId,
        side: Side,
        qty: u64,
        user_data: UserData,
        ts: Timestamp,
        bind_contingent: Option<(GroupId, LegRole)>,
    ) -> Result<SubmitOutcome, BridgeError> {
        let mut core = self.submit_market_core(cl, side, qty, user_data, ts, bind_contingent)?;
        let (mut contingent_events, multileg_events) =
            self.cascade_updates(core.touched_keys, ts)?;
        if !core.deferred_stop_events.is_empty() {
            core.deferred_stop_events.append(&mut contingent_events);
            contingent_events = core.deferred_stop_events;
        }
        Ok(SubmitOutcome {
            order_key: core.order_key,
            book_id: core.book_id,
            trade_count: core.trade_count,
            contingent_events,
            multileg_events,
        })
    }

    fn submit_market_core(
        &mut self,
        cl: ClOrdId,
        side: Side,
        qty: u64,
        user_data: UserData,
        ts: Timestamp,
        bind_contingent: Option<(GroupId, LegRole)>,
    ) -> Result<SubmitCoreOutcome, BridgeError> {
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
        let Some(key) = res.key else {
            return Err(BridgeError::OrderRejected(extract_order_reject_reason(
                &buf,
                res.outputs_written,
            )));
        };
        let ob_id = self.alloc_book_id(key, cl);

        // Preflight ledger capacity for taker + all reachable resting makers BEFORE mutating book.
        if let Err(err) = self.preflight_match_capacity(key, side, None, qty, false) {
            self.reject_staged_order(key, OrdRejReason::Other, ts)?;
            return Err(err);
        }

        self.last_ts = ts;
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
        // Bind contingent children immediately on acceptance — before any nested
        // stop triggers or cascades can observe a sibling fill and disarm this leg (#131).
        if let Some((group_id, role)) = bind_contingent {
            self.contingent.bind_triggered_leg(group_id, role, key)?;
        }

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
        let mut deferred_stop_events = Vec::new();
        self.trigger_stops_for_prices(
            &trade_prices,
            ts,
            &mut touched_keys,
            &mut deferred_stop_events,
            false,
        )?;

        Ok(SubmitCoreOutcome {
            order_key: key,
            book_id: ob_id,
            trade_count,
            touched_keys,
            deferred_stop_events,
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
        self.expire_due_internal(ts)?;
        let (mut c_ev, mut m_ev) = self.cancel_order_inner(key, req_cl, ts)?;
        self.prepend_pending_expiry(&mut c_ev, &mut m_ev);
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
            if used > 0 {
                self.invalidate_all_deferred_stops();
            }
        }
        self.remove_book_mapping(key);
        Ok(())
    }

    /// Registers two active resting orders as an OCO pair.
    ///
    /// If either leg has already recorded fills or reached a terminal state, the bridge
    /// immediately evaluates the contingent cascade so sibling cancellation or completion
    /// happens at once (any resulting events are buffered for [`Self::drain_pending_events`]
    /// or the next venue operation).
    ///
    /// # Errors
    /// Returns [`BridgeError::Ordstate`] if either key is unknown, or
    /// [`BridgeError::Contingent`] if registration violates OCO invariants.
    pub fn register_oco(
        &mut self,
        leg_a: OrderKey,
        leg_b: OrderKey,
        policy: OcoCancelPolicy,
    ) -> Result<GroupId, BridgeError> {
        let view_a = self.registry.get_order(leg_a)?;
        let view_b = self.registry.get_order(leg_b)?;
        let a_has_fill =
            view_a.cum_executed.mantissa() > 0 || view_a.ord_status == OrdStatus::Filled;
        let b_has_fill =
            view_b.cum_executed.mantissa() > 0 || view_b.ord_status == OrdStatus::Filled;
        let violates_policy = match policy {
            OcoCancelPolicy::OnFirstFill => a_has_fill && b_has_fill,
            OcoCancelPolicy::OnFullFill => {
                view_a.ord_status == OrdStatus::Filled && view_b.ord_status == OrdStatus::Filled
            }
        };
        if violates_policy {
            return Err(BridgeError::Unsupported(
                "both OCO legs already violate the OCO cancel policy",
            ));
        }
        let gid = self.contingent.register_oco(leg_a, leg_b, policy)?;
        let mut initial = Vec::new();
        if view_a.cum_executed.mantissa() > 0 || is_terminal(view_a.ord_status) {
            initial.push(leg_a);
        }
        if view_b.cum_executed.mantissa() > 0 || is_terminal(view_b.ord_status) {
            initial.push(leg_b);
        }
        if !initial.is_empty() {
            let (c_ev, m_ev) = self.cascade_updates(initial, self.last_ts)?;
            self.pending_contingent_events.extend(c_ev);
            self.pending_multileg_events.extend(m_ev);
        }
        Ok(gid)
    }

    /// Registers an OTO group (entry order + armed child blueprint).
    ///
    /// Validates `child` against the parameters supported by [`OrderBookVenue`] before
    /// arming the group so unsupported child specs fail before any execution. If `entry` has
    /// already recorded fills or reached a terminal state, the bridge immediately evaluates
    /// the contingent cascade so the child is submitted (or the group finalized) at once.
    ///
    /// # Errors
    /// Returns [`BridgeError::Ordstate`], [`BridgeError::Unsupported`],
    /// [`BridgeError::Conversion`], or [`BridgeError::Contingent`] if `entry` is unknown,
    /// `child` is unsupported, or registration violates OTO invariants.
    pub fn register_oto(
        &mut self,
        entry: OrderKey,
        child: ChildOrderSpec,
        policy: TriggerPolicy,
    ) -> Result<GroupId, BridgeError> {
        let view = self.registry.get_order(entry)?;
        self.validate_child_spec(&child)?;
        if self.registry.resolve_cl_ord_id(&child.cl_ord_id) == Some(entry) {
            return Err(BridgeError::Unsupported(
                "OTO child cl_ord_id must not duplicate entry cl_ord_id",
            ));
        }
        let gid = self.contingent.register_oto(entry, child, policy)?;
        if view.cum_executed.mantissa() > 0 || is_terminal(view.ord_status) {
            let (c_ev, m_ev) = self.cascade_updates(vec![entry], self.last_ts)?;
            self.pending_contingent_events.extend(c_ev);
            self.pending_multileg_events.extend(m_ev);
        }
        Ok(gid)
    }

    /// Registers a Bracket (OTOCO) group (entry order + armed Take-Profit & Stop-Loss OCO pair).
    ///
    /// Validates both `take_profit` and `stop_loss` against the parameters supported by
    /// [`OrderBookVenue`] before arming the group so unsupported child specs fail before any
    /// execution. If `entry` has already recorded fills or reached a terminal state, the
    /// bridge immediately evaluates the contingent cascade so exit legs are submitted (or
    /// the group finalized) at once.
    ///
    /// # Errors
    /// Returns [`BridgeError::Ordstate`], [`BridgeError::Unsupported`],
    /// [`BridgeError::Conversion`], or [`BridgeError::Contingent`] if `entry` is unknown,
    /// either child is unsupported, or registration violates Bracket invariants.
    pub fn register_bracket(
        &mut self,
        entry: OrderKey,
        take_profit: ChildOrderSpec,
        stop_loss: ChildOrderSpec,
        trigger_policy: TriggerPolicy,
        oco_policy: OcoCancelPolicy,
    ) -> Result<GroupId, BridgeError> {
        let view = self.registry.get_order(entry)?;
        self.validate_child_spec(&take_profit)?;
        self.validate_child_spec(&stop_loss)?;
        if take_profit.cl_ord_id == stop_loss.cl_ord_id
            || self.registry.resolve_cl_ord_id(&take_profit.cl_ord_id) == Some(entry)
            || self.registry.resolve_cl_ord_id(&stop_loss.cl_ord_id) == Some(entry)
        {
            return Err(BridgeError::Unsupported(
                "bracket legs must have distinct cl_ord_ids",
            ));
        }
        let gid = self.contingent.register_bracket(
            entry,
            take_profit,
            stop_loss,
            trigger_policy,
            oco_policy,
        )?;
        if view.cum_executed.mantissa() > 0 || is_terminal(view.ord_status) {
            let (c_ev, m_ev) = self.cascade_updates(vec![entry], self.last_ts)?;
            self.pending_contingent_events.extend(c_ev);
            self.pending_multileg_events.extend(m_ev);
        }
        Ok(gid)
    }

    /// Evaluates all untriggered resting `Stop` / `StopLimit` orders (including previously
    /// deferred stops) against `reference_price`, triggering any whose stop condition is crossed
    /// (`Sell`: `reference_price <= stop_px`, `Buy`: `reference_price >= stop_px`), executing
    /// them on the book, and cascading any contingent/multi-leg updates.
    ///
    /// Simultaneously-crossed stops activate in deterministic stop-price priority (higher stop
    /// price first for sell stops, lower stop price first for buy stops — i.e., largest distance
    /// from `reference_price` first), breaking ties by FIFO arm sequence rather than slab slot
    /// or [`OrderKey`].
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
        self.trigger_stops_for_prices(&[reference_price], ts, &mut touched_keys, &mut c_ev, true)?;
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
    /// If any leg has already recorded fills or reached a terminal state, the bridge immediately
    /// seeds the tracker from the leg's current view so the strategy reflects prior executions
    /// and can reach a terminal purgeable state.
    ///
    /// # Errors
    /// Returns [`BridgeError::Ordstate`] if any leg key is unknown, or [`BridgeError::MultiLeg`]
    /// if registration violates multi-leg invariants.
    pub fn register_multileg(
        &mut self,
        specs: &[MultiLegLegSpec],
    ) -> Result<MultiLegId, BridgeError> {
        let zero_at_book_scale = Qty::try_new(0, self.qty_scale)?;
        let mut initial = Vec::new();
        for spec in specs {
            let view = self.registry.get_order(spec.order_key)?;
            // Validate every leg's target_qty against the venue's book quantity scale at
            // registration so unwidenable targets fail atomically instead of mid-cascade (#126, #140).
            validate_multileg_seed_scale(spec.target_qty, zero_at_book_scale)?;
            validate_multileg_seed_scale(spec.target_qty, view.order_qty)?;
            if view.cum_executed.mantissa() > 0 || is_terminal(view.ord_status) {
                validate_multileg_seed_scale(spec.target_qty, view.cum_executed)?;
                initial.push(spec.order_key);
            }
        }
        let id = self.multileg.register_multileg(specs)?;
        if !initial.is_empty() {
            let (c_ev, m_ev) = self.cascade_updates(initial, self.last_ts)?;
            self.pending_contingent_events.extend(c_ev);
            self.pending_multileg_events.extend(m_ev);
        }
        Ok(id)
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
        bind_contingent: Option<(GroupId, LegRole)>,
    ) -> Result<SubmitOutcome, BridgeError> {
        let mut core = self.submit_limit_core(
            cl_ord_id,
            side,
            qty,
            price,
            tif,
            expire_at,
            display_qty,
            user_data,
            ts,
            bind_contingent,
        )?;
        let (mut contingent_events, multileg_events) =
            self.cascade_updates(core.touched_keys, ts)?;
        if !core.deferred_stop_events.is_empty() {
            core.deferred_stop_events.append(&mut contingent_events);
            contingent_events = core.deferred_stop_events;
        }
        Ok(SubmitOutcome {
            order_key: core.order_key,
            book_id: core.book_id,
            trade_count: core.trade_count,
            contingent_events,
            multileg_events,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn submit_limit_core(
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
        bind_contingent: Option<(GroupId, LegRole)>,
    ) -> Result<SubmitCoreOutcome, BridgeError> {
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

        if price == 0 {
            return Err(BridgeError::OrderRejected(OrdRejReason::InvalidOrderParams));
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
        let Some(key) = res.key else {
            return Err(BridgeError::OrderRejected(extract_order_reject_reason(
                &buf,
                res.outputs_written,
            )));
        };
        let ob_id = self.alloc_book_id(key, cl_ord_id);

        // Preflight ledger capacity BEFORE matching or resting on the book (#115).
        if !self.allow_venue_ledger_eviction
            && tif != TimeInForce::Ioc
            && self.total_ledger_used >= self.max_ledger_entries
        {
            self.reject_staged_order(key, OrdRejReason::Other, ts)?;
            return Err(BridgeError::Ordstate(OrdstateError::Storage(
                StorageError::LedgerCapacityExceeded {
                    resource: "ledger_entries",
                },
            )));
        }
        if let Err(err) =
            self.preflight_match_capacity(key, side, Some(price), qty, tif == TimeInForce::Fok)
        {
            self.reject_staged_order(key, OrdRejReason::Other, ts)?;
            return Err(err);
        }

        self.last_ts = ts;
        self.clock.set_ts(ts);

        // IOC limit orders match immediately without resting and must preserve partial fills
        // rather than discarding them on `InsufficientLiquidity`.
        let (resting_vis_hid, maybe_match): (Option<(u64, u64)>, Option<ObMatchResult>) =
            if tif == TimeInForce::Ioc {
                match self
                    .book
                    .match_limit_order(ob_id, qty, to_ob_side(side), price)
                {
                    Ok(mr) => (None, Some(mr)),
                    Err(OrderBookError::InsufficientLiquidity { .. }) => (None, None),
                    Err(err) => {
                        if tif == TimeInForce::Fok
                            && let Some((group_id, role)) = bind_contingent
                        {
                            // Unfillable FOK contingent child: resolve to terminal Rejected and
                            // bind it so the orchestrator takes the degraded path (keeping any
                            // surviving protective leg active) just like an unfilled IOC (#140).
                            let rej_exec = self.next_exec_id()?;
                            let _ = self.registry.apply(
                                VenueInput::EngineRejectNew {
                                    key,
                                    exec_id: rej_exec,
                                    reason: OrdRejReason::Other,
                                    venue_code: 0,
                                    ts,
                                },
                                &mut buf,
                            )?;
                            self.remove_book_mapping(key);
                            self.contingent.bind_triggered_leg(group_id, role, key)?;
                            return Ok(SubmitCoreOutcome {
                                order_key: key,
                                book_id: ob_id,
                                trade_count: 0,
                                touched_keys: vec![key],
                                deferred_stop_events: Vec::new(),
                            });
                        }
                        self.reject_staged_order(key, OrdRejReason::Other, ts)?;
                        return Err(BridgeError::OrderBook(err));
                    }
                }
            } else {
                // Submit to OrderBook BEFORE EngineAcceptNew so FOK / book rejections resolve cleanly
                // to terminal Rejected without leaving a live New order or active book mapping.
                let book_outcome = if let Some(visible) = display_qty {
                    let hidden = qty - visible;
                    let order = make_iceberg_order(ob_id, price, visible, hidden, side, ts, ob_tif);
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
                    Ok((resting, maybe_trade)) => (
                        Some((
                            resting.visible_quantity().as_u64(),
                            resting.hidden_quantity().as_u64(),
                        )),
                        maybe_trade.map(|tr| tr.match_result),
                    ),
                    Err(err) => {
                        if tif == TimeInForce::Fok
                            && let Some((group_id, role)) = bind_contingent
                        {
                            // Unfillable FOK contingent child: resolve to terminal Rejected and
                            // bind it so the orchestrator takes the degraded path (keeping any
                            // surviving protective leg active) just like an unfilled IOC (#140).
                            let rej_exec = self.next_exec_id()?;
                            let _ = self.registry.apply(
                                VenueInput::EngineRejectNew {
                                    key,
                                    exec_id: rej_exec,
                                    reason: OrdRejReason::Other,
                                    venue_code: 0,
                                    ts,
                                },
                                &mut buf,
                            )?;
                            self.remove_book_mapping(key);
                            self.contingent.bind_triggered_leg(group_id, role, key)?;
                            return Ok(SubmitCoreOutcome {
                                order_key: key,
                                book_id: ob_id,
                                trade_count: 0,
                                touched_keys: vec![key],
                                deferred_stop_events: Vec::new(),
                            });
                        }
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
        // Bind contingent children immediately on acceptance — before any nested
        // stop triggers or cascades can observe a sibling fill and disarm this leg (#131).
        if let Some((group_id, role)) = bind_contingent {
            self.contingent.bind_triggered_leg(group_id, role, key)?;
        }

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
        } else if !is_terminal(view.ord_status) {
            if !self.allow_venue_ledger_eviction && view.ledger_remaining_share == 0 {
                self.cancel_order_unsolicited(key, ts)?;
            } else {
                if let Some((vis, hid)) = resting_vis_hid {
                    self.sync_new_resting_order(
                        ob_id,
                        key,
                        side,
                        price,
                        vis,
                        hid,
                        display_qty.unwrap_or(0),
                    );
                }
                if let Some(exp) = expire_at {
                    self.track_expiry(key, exp);
                }
            }
        }

        // Trigger any already-resting stop orders crossed by these trades BEFORE cascading
        // new child orders from this fill.
        let mut deferred_stop_events = Vec::new();
        self.trigger_stops_for_prices(
            &trade_prices,
            ts,
            &mut touched_keys,
            &mut deferred_stop_events,
            false,
        )?;

        Ok(SubmitCoreOutcome {
            order_key: key,
            book_id: ob_id,
            trade_count,
            touched_keys,
            deferred_stop_events,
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
            if px.mantissa() <= 0 {
                return Err(BridgeError::OrderRejected(OrdRejReason::InvalidOrderParams));
            }
            u128::try_from(px.mantissa())
                .map_err(|_| BridgeError::Conversion("negative child price"))
        };

        let validate_display = |disp: Option<NonZeroQty>| -> Result<(), BridgeError> {
            if let Some(d) = disp {
                if matches!(spec.tif, TimeInForce::Ioc | TimeInForce::Fok)
                    || spec.exec_inst.is_all_or_none()
                {
                    return Err(BridgeError::Unsupported(
                        "display_qty is incompatible with IOC, FOK, and ALL_OR_NONE",
                    ));
                }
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

    fn submit_stop_core(
        &mut self,
        spec: &ChildOrderSpec,
        ts: Timestamp,
        bind_contingent: Option<(GroupId, LegRole)>,
    ) -> Result<SubmitCoreOutcome, BridgeError> {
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
        if stop_u128 == 0 {
            return Err(BridgeError::OrderRejected(OrdRejReason::InvalidOrderParams));
        }
        let limit_u128 = match spec.limit_px {
            Some(lp) => {
                let v = u128::try_from(lp.mantissa())
                    .map_err(|_| BridgeError::Conversion("negative limit price"))?;
                if v == 0 {
                    return Err(BridgeError::OrderRejected(OrdRejReason::InvalidOrderParams));
                }
                Some(v)
            }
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
        let Some(key) = res.key else {
            return Err(BridgeError::OrderRejected(extract_order_reject_reason(
                &buf,
                res.outputs_written,
            )));
        };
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
        if let Some((group_id, role)) = bind_contingent {
            self.contingent.bind_triggered_leg(group_id, role, key)?;
        }

        // Hold stop order OUTSIDE `self.book` until triggered by a crossing trade or
        // `evaluate_stops`.
        self.next_stop_arm_seq = self.next_stop_arm_seq.saturating_add(1);
        let arm_seq = self.next_stop_arm_seq;
        self.insert_stop_order(RestingStopOrder {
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
            arm_seq,
            deferred: false,
        });
        if let Some(exp) = spec.expire_at {
            self.track_expiry(key, exp);
        }

        Ok(SubmitCoreOutcome {
            order_key: key,
            book_id: ob_id,
            trade_count: 0,
            touched_keys: vec![key],
            deferred_stop_events: Vec::new(),
        })
    }

    fn trigger_stops_for_prices(
        &mut self,
        prices: &[u128],
        ts: Timestamp,
        touched_keys: &mut Vec<OrderKey>,
        deferred_events: &mut Vec<ContingentEvent>,
        force_reeval_deferred: bool,
    ) -> Result<(), BridgeError> {
        if prices.is_empty() || self.stop_orders.is_empty() {
            return Ok(());
        }

        let mut price_queue: VecDeque<u128> = prices.iter().copied().collect();
        let mut emitted_deferred: BTreeSet<OrderKey> = BTreeSet::new();
        while let Some(ref_px) = price_queue.pop_front() {
            // O(1) fast path for active (non-deferred) stops (#89).
            let has_active_buy = self
                .buy_stop_index
                .first_key_value()
                .is_some_and(|(&min_stop, _)| min_stop <= ref_px);
            let has_active_sell = self
                .sell_stop_index
                .last_key_value()
                .is_some_and(|(&max_stop, _)| max_stop >= ref_px);

            // O(1) fast path for already-deferred stops: skip on routine trade prints until
            // explicitly re-evaluated via `evaluate_stops` or until ledger capacity / opposing
            // book structure changes (#170).
            let check_deferred_buy = !self.deferred_buy_stops.is_empty()
                && self
                    .deferred_buy_stops
                    .first_key_value()
                    .is_some_and(|(&min_stop, _)| min_stop <= ref_px)
                && (force_reeval_deferred
                    || self
                        .deferred_buy_checked_to
                        .is_none_or(|checked_to| ref_px > checked_to));
            let check_deferred_sell = !self.deferred_sell_stops.is_empty()
                && self
                    .deferred_sell_stops
                    .last_key_value()
                    .is_some_and(|(&max_stop, _)| max_stop >= ref_px)
                && (force_reeval_deferred
                    || self
                        .deferred_sell_checked_from
                        .is_none_or(|checked_from| ref_px < checked_from));

            if !has_active_buy && !has_active_sell && !check_deferred_buy && !check_deferred_sell {
                continue;
            }

            let buy_gen_before = self.deferred_buy_gen;
            let sell_gen_before = self.deferred_sell_gen;

            let mut to_trigger: Vec<(u128, u64, OrderKey, bool)> = Vec::new();
            if has_active_buy {
                for (&stop_px, keys) in self.buy_stop_index.range(..=ref_px) {
                    for &key in keys {
                        if let Some(stop) = self.stop_orders.get(&key) {
                            to_trigger.push((stop_px, stop.arm_seq, key, false));
                        }
                    }
                }
            }
            if has_active_sell {
                for (&stop_px, keys) in self.sell_stop_index.range(ref_px..) {
                    for &key in keys {
                        if let Some(stop) = self.stop_orders.get(&key) {
                            to_trigger.push((stop_px, stop.arm_seq, key, false));
                        }
                    }
                }
            }
            if check_deferred_buy {
                let bounds = if force_reeval_deferred {
                    (
                        std::ops::Bound::Unbounded,
                        std::ops::Bound::Included(ref_px),
                    )
                } else if let Some(checked_to) = self.deferred_buy_checked_to {
                    (
                        std::ops::Bound::Excluded(checked_to),
                        std::ops::Bound::Included(ref_px),
                    )
                } else {
                    (
                        std::ops::Bound::Unbounded,
                        std::ops::Bound::Included(ref_px),
                    )
                };
                for (&stop_px, keys) in self.deferred_buy_stops.range(bounds) {
                    for &key in keys {
                        if let Some(stop) = self.stop_orders.get(&key) {
                            to_trigger.push((stop_px, stop.arm_seq, key, true));
                        }
                    }
                }
            }
            if check_deferred_sell {
                let bounds = if force_reeval_deferred {
                    (
                        std::ops::Bound::Included(ref_px),
                        std::ops::Bound::Unbounded,
                    )
                } else if let Some(checked_from) = self.deferred_sell_checked_from {
                    (
                        std::ops::Bound::Included(ref_px),
                        std::ops::Bound::Excluded(checked_from),
                    )
                } else {
                    (
                        std::ops::Bound::Included(ref_px),
                        std::ops::Bound::Unbounded,
                    )
                };
                for (&stop_px, keys) in self.deferred_sell_stops.range(bounds) {
                    for &key in keys {
                        if let Some(stop) = self.stop_orders.get(&key) {
                            to_trigger.push((stop_px, stop.arm_seq, key, true));
                        }
                    }
                }
            }

            // Deterministic priority independent of OrderKey / slab slot reuse (#170):
            // deeper-crossed stop price first (higher stop_px for sells, lower stop_px for buys),
            // breaking ties by monotonic FIFO arm sequence.
            if to_trigger.len() > 1 {
                to_trigger.sort_unstable_by_key(|&(stop_px, arm_seq, _, _)| {
                    (std::cmp::Reverse(stop_px.abs_diff(ref_px)), arm_seq)
                });
            }

            let mut deferred_any_buy = false;
            let mut deferred_any_sell = false;

            for (_, _, key, was_deferred) in to_trigger {
                let Some(&stop) = self.stop_orders.get(&key) else {
                    continue;
                };
                // Validate ledger capacity BEFORE removing the stop from `stop_orders` or
                // transitioning its state. If capacity is currently insufficient, keep the stop
                // pending rather than losing it or aborting the triggering trade's cascade, and
                // report `StopTriggerDeferred` once (or on explicit `evaluate_stops`) (#76, #170).
                let limit_px_opt = match stop.ord_type {
                    OrdType::Stop => None,
                    OrdType::StopLimit => stop.limit_px,
                    _ => continue,
                };
                let pool_exhausted_for_resting = !self.allow_venue_ledger_eviction
                    && stop.ord_type == OrdType::StopLimit
                    && stop.tif != TimeInForce::Ioc
                    && self.total_ledger_used >= self.max_ledger_entries;
                if pool_exhausted_for_resting
                    || self
                        .preflight_match_capacity(
                            stop.key,
                            stop.side,
                            limit_px_opt,
                            stop.qty,
                            stop.tif == TimeInForce::Fok,
                        )
                        .is_err()
                {
                    if !was_deferred {
                        self.mark_stop_deferred(stop.key);
                        match stop.side {
                            Side::Buy => deferred_any_buy = true,
                            Side::Sell => deferred_any_sell = true,
                        }
                    }
                    if (!was_deferred || force_reeval_deferred)
                        && emitted_deferred.insert(stop.key)
                        && let Some((group_id, role)) = self.contingent.group_for_order(stop.key)
                    {
                        deferred_events.push(ContingentEvent::StopTriggerDeferred {
                            group_id,
                            role,
                            order_key: stop.key,
                        });
                    }
                    continue;
                }
                let Some(stop) = self.remove_stop_order(key) else {
                    continue;
                };
                let new_prices = self.activate_triggered_stop(stop, ts, touched_keys)?;
                price_queue.extend(new_prices);
            }

            // Advance deferred-stop watermarks only if no invalidation occurred for that side
            // since this pass began scanning the deferred set. Otherwise an earlier stop in this
            // pass may have changed the opposing book (e.g., resting a new bid/ask), and previously
            // deferred stops that were skipped by the old watermark must be re-evaluated on the
            // next trigger pass.
            if (check_deferred_buy || deferred_any_buy) && self.deferred_buy_gen == buy_gen_before {
                self.deferred_buy_checked_to = Some(
                    self.deferred_buy_checked_to
                        .map_or(ref_px, |prev| prev.max(ref_px)),
                );
            }
            if (check_deferred_sell || deferred_any_sell)
                && self.deferred_sell_gen == sell_gen_before
            {
                self.deferred_sell_checked_from = Some(
                    self.deferred_sell_checked_from
                        .map_or(ref_px, |prev| prev.min(ref_px)),
                );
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
                    let order = make_iceberg_order(
                        stop.ob_id, price, visible, hidden, stop.side, ts, ob_tif,
                    );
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
                    Ok((resting, maybe_trade)) => {
                        let resting_vis = resting.visible_quantity().as_u64();
                        let resting_hid = resting.hidden_quantity().as_u64();
                        let trade_prices = if let Some(tr) = maybe_trade {
                            self.apply_match_result(stop.key, &tr.match_result, ts, touched_keys)?
                        } else {
                            Vec::new()
                        };
                        let view = self.registry.get_order(stop.key)?;
                        if !is_terminal(view.ord_status) {
                            if !self.allow_venue_ledger_eviction && view.ledger_remaining_share == 0
                            {
                                self.cancel_order_unsolicited(stop.key, ts)?;
                            } else {
                                self.sync_new_resting_order(
                                    stop.ob_id,
                                    stop.key,
                                    stop.side,
                                    price,
                                    resting_vis,
                                    resting_hid,
                                    stop.display_qty.unwrap_or(0),
                                );
                                if let Some(exp) = stop.expire_at {
                                    self.track_expiry(stop.key, exp);
                                }
                            }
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
    /// that would actually trade in exact price-time priority, returning immediately in O(1) when
    /// `allow_venue_ledger_eviction` is enabled or when the incoming order does not cross the best
    /// opposite price, and exiting as soon as any capacity bound is exceeded.
    fn preflight_match_capacity(
        &self,
        taker_key: OrderKey,
        taker_side: Side,
        taker_limit_px: Option<u128>,
        taker_qty: u64,
        is_fok: bool,
    ) -> Result<(), BridgeError> {
        if self.allow_venue_ledger_eviction {
            // VenueRegistry's degradable-history contract (`allow_venue_ledger_eviction = true`)
            // never rejects fills on ledger/seen-report exhaustion; it evicts or marks
            // `history_incomplete = true` instead.
            return Ok(());
        }

        // O(1) fast path: return immediately if the book has no crossing liquidity.
        let best_px = match taker_side {
            Side::Buy => self.ask_levels.first_key_value().map(|(&px, _)| px),
            Side::Sell => self.bid_levels.last_key_value().map(|(&px, _)| px),
        };
        let Some(best_px) = best_px else {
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

        // For FOK orders, if total crossing depth is less than `taker_qty`, orderbook-rs rejects
        // the FOK with zero fills, so no ledger capacity is consumed.
        if is_fok && !self.has_crossing_liquidity(taker_side, taker_limit_px, taker_qty) {
            return Ok(());
        }

        let taker_view = self.registry.get_order(taker_key)?;
        let taker_share = taker_view.ledger_remaining_share;
        let free_ledger_pool = self
            .max_ledger_entries
            .saturating_sub(self.total_ledger_used);
        let seen_rem = taker_view.seen_reports_remaining;

        // Walk crossing price levels lazily in strict price-time order using our bridge FIFO
        // index (zero level copies), stopping as soon as `remaining == 0` OR any capacity bound
        // is exceeded (#73, #89).
        let mut remaining = taker_qty;
        let mut taker_fills: u32 = 0;
        let mut total_tracked_maker_fills: u32 = 0;
        let mut maker_fills: HashMap<OrderKey, (u32, u32)> = HashMap::new();
        let mut requeued: VecDeque<RestingMaker> = VecDeque::new();

        let mut step_maker = |maker: RestingMaker,
                              remaining: &mut u64,
                              requeued: &mut VecDeque<RestingMaker>|
         -> Result<(), BridgeError> {
            let vis = maker.visible;
            let hid = maker.hidden;
            if vis == 0 {
                if hid > 0 {
                    requeued.push_back(RestingMaker {
                        key: maker.key,
                        visible: hid,
                        hidden: 0,
                        replenish_amount: maker.replenish_amount,
                    });
                }
                return Ok(());
            }

            let consumed = (*remaining).min(vis);
            *remaining -= consumed;
            taker_fills = taker_fills.saturating_add(1);
            if taker_fills > taker_share {
                return Err(BridgeError::Ordstate(OrdstateError::Storage(
                    StorageError::LedgerCapacityExceeded {
                        resource: "taker_execution_ledger",
                    },
                )));
            }

            let (count, maker_share) = match maker_fills.entry(maker.key) {
                std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::hash_map::Entry::Vacant(e) => {
                    let mv = self.registry.get_order(maker.key)?;
                    e.insert((0, mv.ledger_remaining_share))
                }
            };
            *count = count.saturating_add(1);
            if *count > *maker_share {
                return Err(BridgeError::Ordstate(OrdstateError::Storage(
                    StorageError::LedgerCapacityExceeded {
                        resource: "maker_execution_ledger",
                    },
                )));
            }
            total_tracked_maker_fills = total_tracked_maker_fills.saturating_add(1);

            let total_ledger_needed = taker_fills.saturating_add(total_tracked_maker_fills);
            if total_ledger_needed > free_ledger_pool {
                return Err(BridgeError::Ordstate(OrdstateError::Storage(
                    StorageError::LedgerCapacityExceeded {
                        resource: "ledger_entries",
                    },
                )));
            }
            if total_ledger_needed > seen_rem {
                return Err(BridgeError::Ordstate(OrdstateError::Storage(
                    StorageError::LedgerCapacityExceeded {
                        resource: "seen_reports",
                    },
                )));
            }

            if consumed == vis && hid > 0 {
                let tranche = if maker.replenish_amount > 0 {
                    maker.replenish_amount
                } else {
                    vis
                };
                let refresh = hid.min(tranche);
                requeued.push_back(RestingMaker {
                    key: maker.key,
                    visible: refresh,
                    hidden: hid - refresh,
                    replenish_amount: maker.replenish_amount,
                });
            }
            Ok(())
        };

        match taker_side {
            Side::Buy => {
                for (&price, level) in &self.ask_levels {
                    if let Some(lim) = taker_limit_px
                        && price > lim
                    {
                        break;
                    }
                    requeued.clear();
                    for &maker in level.values() {
                        if remaining == 0 {
                            break;
                        }
                        step_maker(maker, &mut remaining, &mut requeued)?;
                    }
                    while remaining > 0 {
                        let Some(maker) = requeued.pop_front() else {
                            break;
                        };
                        step_maker(maker, &mut remaining, &mut requeued)?;
                    }
                    if remaining == 0 {
                        break;
                    }
                }
            }
            Side::Sell => {
                for (&price, level) in self.bid_levels.iter().rev() {
                    if let Some(lim) = taker_limit_px
                        && price < lim
                    {
                        break;
                    }
                    requeued.clear();
                    for &maker in level.values() {
                        if remaining == 0 {
                            break;
                        }
                        step_maker(maker, &mut remaining, &mut requeued)?;
                    }
                    while remaining > 0 {
                        let Some(maker) = requeued.pop_front() else {
                            break;
                        };
                        step_maker(maker, &mut remaining, &mut requeued)?;
                    }
                    if remaining == 0 {
                        break;
                    }
                }
            }
        }

        Ok(())
    }

    fn has_crossing_liquidity(
        &self,
        taker_side: Side,
        taker_limit_px: Option<u128>,
        needed: u64,
    ) -> bool {
        let mut avail: u64 = 0;
        match taker_side {
            Side::Buy => {
                for (&price, level) in &self.ask_levels {
                    if let Some(lim) = taker_limit_px
                        && price > lim
                    {
                        break;
                    }
                    for maker in level.values() {
                        avail = avail
                            .saturating_add(maker.visible)
                            .saturating_add(maker.hidden);
                        if avail >= needed {
                            return true;
                        }
                    }
                }
            }
            Side::Sell => {
                for (&price, level) in self.bid_levels.iter().rev() {
                    if let Some(lim) = taker_limit_px
                        && price < lim
                    {
                        break;
                    }
                    for maker in level.values() {
                        avail = avail
                            .saturating_add(maker.visible)
                            .saturating_add(maker.hidden);
                        if avail >= needed {
                            return true;
                        }
                    }
                }
            }
        }
        avail >= needed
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
        // request (e.g. TooLateToCancel on a terminal/rejected FOK child or duplicate ClOrdId)
        // or did not stage a pending cancel, stop here (#170).
        for out in buf.iter().take(res.outputs_written).flatten() {
            if let VenueOutput::EmitCancelReject { cxl_rej_reason, .. } = out {
                return Err(BridgeError::CancelRejected(*cxl_rej_reason));
            }
        }
        if !self.registry.get_order(key)?.has_pending_cancel {
            return Err(BridgeError::CancelRejected(CxlRejReason::Other));
        }

        // Untriggered stop orders live in `self.stop_orders` rather than `self.book`.
        if self.remove_stop_order(key).is_none() {
            let Some(&ob_id) = self.key_to_book.get(&key) else {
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
                return Err(BridgeError::UnknownOrder(key));
            };
            if let Err(err) = self.book.cancel_order(ob_id) {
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
            if let Some(side) = self.remove_resting_maker(ob_id) {
                self.on_book_side_changed(side);
            }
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

        if self.remove_stop_order(key).is_none()
            && let Some(&ob_id) = self.key_to_book.get(&key)
        {
            let _ = self.book.cancel_order(ob_id);
            if let Some(side) = self.remove_resting_maker(ob_id) {
                self.on_book_side_changed(side);
            }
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
        new_display_qty: FieldUpdate<NonZeroQty>,
        new_min_qty: FieldUpdate<NonZeroQty>,
        ts: Timestamp,
    ) -> Result<(), BridgeError> {
        let view = self.registry.get_order(key)?;
        if is_terminal(view.ord_status) {
            return Ok(());
        }
        let orig_cl = self.registry.get_cl_ord_id(key)?;
        // Always allocate an internal replace ID so internal contingent resizes never
        // occupy client-namespace ClOrdIds (#88).
        let _ = req_cl_ord_id;
        let actual_req_cl = self.next_internal_cl_ord_id("rpl")?;

        let new_qty_val = Qty::try_new(new_qty.mantissa(), new_qty.scale())?;
        let new_display_val = match new_display_qty {
            FieldUpdate::Keep => FieldUpdate::Keep,
            FieldUpdate::Clear => FieldUpdate::Clear,
            FieldUpdate::Set(nz) => FieldUpdate::Set(Qty::try_new(nz.mantissa(), nz.scale())?),
        };
        let new_min_val = match new_min_qty {
            FieldUpdate::Keep => FieldUpdate::Keep,
            FieldUpdate::Clear => FieldUpdate::Clear,
            FieldUpdate::Set(nz) => FieldUpdate::Set(Qty::try_new(nz.mantissa(), nz.scale())?),
        };
        let new_leaves_i64 = new_qty
            .mantissa()
            .checked_sub(view.cum_executed.mantissa())
            .ok_or(BridgeError::Conversion("resize leaves qty underflow"))?;
        if new_leaves_i64 <= 0 {
            return Ok(());
        }
        let new_leaves = u64::try_from(new_leaves_i64)
            .map_err(|_| BridgeError::Conversion("negative resize leaves qty"))?;

        let effective_display: Option<u64> = match new_display_qty {
            FieldUpdate::Keep => view
                .display_qty
                .and_then(|d| u64::try_from(d.mantissa()).ok()),
            FieldUpdate::Clear => None,
            FieldUpdate::Set(nz) => Some(u64::try_from(nz.mantissa()).unwrap_or(new_leaves)),
        };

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
                new_display_qty: new_display_val,
                new_min_qty: new_min_val,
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
            stop.display_qty = effective_display;
            self.rearm_stop(key);
        } else {
            let ob_id = *self
                .key_to_book
                .get(&key)
                .ok_or(BridgeError::UnknownOrder(key))?;
            self.clock.set_ts(ts);
            let book_res = if let Some(disp_u64) = effective_display {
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
                        let order =
                            make_iceberg_order(ob_id, price, vis, hid, view.side, ts, ObTif::Gtc);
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
            // Synchronize our bridge FIFO with the resized resting order.
            if let Some(disp_u64) = effective_display {
                if let Some(price) = view
                    .limit_px
                    .and_then(|p| u128::try_from(p.mantissa()).ok())
                {
                    let vis = disp_u64.min(new_leaves);
                    let hid = new_leaves.saturating_sub(vis);
                    self.insert_resting_maker(
                        ob_id,
                        view.side,
                        price,
                        RestingMaker {
                            key,
                            visible: vis,
                            hidden: hid,
                            replenish_amount: if hid > 0 { disp_u64 } else { 0 },
                        },
                    );
                }
            } else if let Some((side, price, seq)) = self.resting_index.get(&ob_id).copied() {
                let levels = match side {
                    Side::Buy => &mut self.bid_levels,
                    Side::Sell => &mut self.ask_levels,
                };
                let increased = levels
                    .get(&price)
                    .and_then(|l| l.get(&seq))
                    .is_some_and(|m| new_leaves > m.visible);
                if increased {
                    self.insert_resting_maker(
                        ob_id,
                        side,
                        price,
                        RestingMaker {
                            key,
                            visible: new_leaves,
                            hidden: 0,
                            replenish_amount: 0,
                        },
                    );
                } else if let Some(m) = levels.get_mut(&price).and_then(|l| l.get_mut(&seq)) {
                    m.visible = new_leaves;
                }
            }
            self.on_book_side_changed(view.side);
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
        let trades = mr.trades().as_vec();
        let mut trade_prices = Vec::with_capacity(trades.len());
        let mut first_err: Option<BridgeError> = None;
        let mut exhausted_makers: Vec<OrderKey> = Vec::new();

        for tx in trades {
            let px_u128 = tx.price().as_u128();
            trade_prices.push(px_u128);
            let maker_ob_id = tx.maker_order_id();
            let fill_qty_u64 = tx.quantity().as_u64();
            // Advance bridge FIFO per trade in O(log N) so repeated iceberg replenishments
            // in one sweep preserve last-replenishment priority without O(N) book scans (#101, #113).
            self.apply_trade_to_resting_maker(maker_ob_id, fill_qty_u64);

            let fill_qty_i64 = match i64::try_from(fill_qty_u64) {
                Ok(v) => v,
                Err(_) => {
                    if first_err.is_none() {
                        first_err = Some(BridgeError::Conversion("fill qty exceeds i64"));
                    }
                    continue;
                }
            };
            let fill_px_i64 = match i64::try_from(px_u128) {
                Ok(v) => v,
                Err(_) => {
                    if first_err.is_none() {
                        first_err = Some(BridgeError::Conversion("fill price exceeds i64"));
                    }
                    continue;
                }
            };
            let last_qty = match NonZeroQty::try_new(fill_qty_i64, self.qty_scale) {
                Ok(v) => v,
                Err(err) => {
                    if first_err.is_none() {
                        first_err = Some(BridgeError::Ordstate(err));
                    }
                    continue;
                }
            };
            let last_px = match Price::try_new(fill_px_i64, self.price_scale) {
                Ok(v) => v,
                Err(err) => {
                    if first_err.is_none() {
                        first_err = Some(BridgeError::Math(err));
                    }
                    continue;
                }
            };

            // Taker fill (do not return early mid-loop: book trades cannot be undone, #73).
            match self.next_exec_id() {
                Ok(taker_exec) => match self.registry.apply(
                    VenueInput::EngineFill {
                        key: taker_key,
                        exec_id: taker_exec,
                        last_qty,
                        last_px,
                        ts,
                    },
                    &mut buf,
                ) {
                    Ok(_) => self.record_ledger_fill(taker_key),
                    Err(err) => {
                        if first_err.is_none() {
                            first_err = Some(BridgeError::Ordstate(err));
                        }
                    }
                },
                Err(err) => {
                    if first_err.is_none() {
                        first_err = Some(err);
                    }
                }
            }

            // Maker fill (if tracked by this venue)
            if let Some(&maker_key) = self.book_to_key.get(&maker_ob_id) {
                match self.next_exec_id() {
                    Ok(maker_exec) => match self.registry.apply(
                        VenueInput::EngineFill {
                            key: maker_key,
                            exec_id: maker_exec,
                            last_qty,
                            last_px,
                            ts,
                        },
                        &mut buf,
                    ) {
                        Ok(_) => {
                            self.record_ledger_fill(maker_key);
                            if let Ok(mv) = self.registry.get_order(maker_key) {
                                if is_terminal(mv.ord_status) {
                                    self.untrack_expiry(maker_key);
                                } else if !self.allow_venue_ledger_eviction
                                    && mv.ledger_remaining_share == 0
                                {
                                    exhausted_makers.push(maker_key);
                                }
                            }
                            touched_keys.push(maker_key);
                        }
                        Err(err) => {
                            if first_err.is_none() {
                                first_err = Some(BridgeError::Ordstate(err));
                            }
                        }
                    },
                    Err(err) => {
                        if first_err.is_none() {
                            first_err = Some(err);
                        }
                    }
                }
            }
        }

        // Unsolicited-cancel any resting maker whose execution-ledger share hit 0 so it
        // cannot freeze its price level for subsequent orders (#76).
        for maker_key in exhausted_makers {
            if let Err(err) = self.cancel_order_unsolicited(maker_key, ts)
                && first_err.is_none()
            {
                first_err = Some(err);
            }
        }

        if let Ok(tv) = self.registry.get_order(taker_key)
            && is_terminal(tv.ord_status)
        {
            self.untrack_expiry(taker_key);
        }
        if let Some(err) = first_err {
            return Err(err);
        }
        Ok(trade_prices)
    }

    /// Feeds all updated `OrderKey`s into `ContingentOrchestrator` and `MultiLegTracker`,
    /// executing any emitted `SubmitOrder` / `CancelOrder` / `ResizeOrder` actions
    /// deterministically in an explicit iterative work queue (no call-stack recursion)
    /// until quiescent (#140).
    fn cascade_updates(
        &mut self,
        initial_keys: Vec<OrderKey>,
        ts: Timestamp,
    ) -> Result<(Vec<ContingentEvent>, Vec<MultiLegEvent>), BridgeError> {
        let mut work: VecDeque<CascadeWork> = initial_keys
            .into_iter()
            .map(CascadeWork::OrderKey)
            .collect();
        let mut all_c_events = Vec::new();
        let mut all_m_events = Vec::new();

        while let Some(item) = work.pop_front() {
            match item {
                CascadeWork::OrderKey(key) => {
                    let view = self.registry.get_order(key)?;
                    let exact_notional = self.registry.order_notional(key)?;

                    // 1. Multi-leg notifications with exact execution notional (#18).
                    let m_ev =
                        self.multileg
                            .on_order_update_with_notional(key, &view, exact_notional)?;
                    all_m_events.extend(m_ev);

                    // 2. Contingent orchestrator notifications & action cascades.
                    let step = self.contingent.on_order_update(key, &view, ts)?;
                    all_c_events.extend(step.events);

                    // Prepend emitted actions in order so they execute before later queued keys.
                    for action in step.actions.into_iter().rev() {
                        work.push_front(CascadeWork::Action(action));
                    }
                }
                CascadeWork::Action(action) => match action {
                    ContingentAction::SubmitOrder {
                        group_id,
                        role,
                        mut spec,
                        ts: action_ts,
                    } => {
                        // Submit children while the group is `Active` or `Degraded` (when one
                        // protective leg closed without satisfying OCO, the remaining leg is
                        // still needed, #131) and the target leg is still unbound and non-terminal,
                        // preventing orphaned or dual-filled siblings when an earlier exit already
                        // satisfied the OCO policy synchronously (#74, #114).
                        let Some(group) = self.contingent.get_group(group_id) else {
                            continue;
                        };
                        if !matches!(group.status, GroupStatus::Active | GroupStatus::Degraded)
                            || group.legs.iter().any(|l| {
                                l.role == role && (l.order_key.is_some() || l.is_terminal())
                            })
                        {
                            continue;
                        }

                        // On the degraded bracket path, if the sibling exit leg is already
                        // terminal with a partial fill, size this exit to the remaining uncovered
                        // position (`entry.cum_executed - sibling.cum_executed`) so triggering it
                        // closes flat instead of causing a DualFillAnomaly (#140).
                        if group.kind == GroupKind::Bracket
                            && matches!(role, LegRole::TakeProfit | LegRole::StopLoss)
                        {
                            let sib_role = if role == LegRole::TakeProfit {
                                LegRole::StopLoss
                            } else {
                                LegRole::TakeProfit
                            };
                            if let (Some(entry_leg), Some(sib_leg)) = (
                                group.legs.iter().find(|l| l.role == LegRole::Entry),
                                group.legs.iter().find(|l| l.role == sib_role),
                            ) && sib_leg.is_terminal()
                                && sib_leg.cum_executed.mantissa() > 0
                            {
                                match remaining_bracket_qty(
                                    entry_leg.cum_executed,
                                    sib_leg.cum_executed,
                                    self.qty_scale,
                                ) {
                                    Some(rem) => clamp_child_spec_to_qty(&mut spec, rem),
                                    None => {
                                        // Nothing remains for this exit to protect: inform the
                                        // orchestrator rather than silently dropping SubmitOrder so
                                        // the group reaches its terminal status and can be purged
                                        // (#147).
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
                                                    work.push_back(CascadeWork::OrderKey(
                                                        order_key,
                                                    ));
                                                }
                                            }
                                        }
                                        continue;
                                    }
                                }
                            }
                        }

                        let submit_res =
                            self.submit_contingent_child(group_id, role, &spec, action_ts);
                        match submit_res {
                            Ok(core) => {
                                all_c_events.extend(core.deferred_stop_events);
                                // Stop/StopLimit children rest off-book and need one update;
                                // Limit/Market children push their touched keys to the front so
                                // immediate fills resolve before sibling SubmitOrder actions.
                                if matches!(spec.ord_type, OrdType::Stop | OrdType::StopLimit) {
                                    work.push_back(CascadeWork::OrderKey(core.order_key));
                                } else {
                                    for touched in core.touched_keys.into_iter().rev() {
                                        work.push_front(CascadeWork::OrderKey(touched));
                                    }
                                }
                            }
                            Err(_) => {
                                // Isolate child submission failure: cancel the group (and any
                                // already-submitted sibling legs) so the group reaches a terminal
                                // purgeable state; the orchestrator emits UnprotectedPosition if
                                // the entry filled (#74, #78).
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
                                            work.push_back(CascadeWork::OrderKey(order_key));
                                        }
                                    }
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
                            work.push_back(CascadeWork::OrderKey(order_key));
                        }
                    }
                    ContingentAction::ResizeOrder {
                        order_key,
                        req_cl_ord_id,
                        new_qty,
                        new_display_qty,
                        new_min_qty,
                        ts: action_ts,
                        ..
                    } => {
                        match self.resize_order_inner(
                            order_key,
                            req_cl_ord_id,
                            new_qty,
                            new_display_qty,
                            new_min_qty,
                            action_ts,
                        ) {
                            Ok(()) => {
                                work.push_back(CascadeWork::OrderKey(order_key));
                            }
                            Err(_) => {
                                // Route synchronous bridge resize failure through the same
                                // bounded recovery/notification path (#107).
                                let rej_step =
                                    self.contingent.on_resize_rejected(order_key, action_ts)?;
                                all_c_events.extend(rej_step.events);
                                for rej_action in rej_step.actions.into_iter().rev() {
                                    work.push_front(CascadeWork::Action(rej_action));
                                }
                            }
                        }
                    }
                    _ => {
                        return Err(BridgeError::Unsupported(
                            "unsupported contingent action in cascade",
                        ));
                    }
                },
            }
        }

        Ok((all_c_events, all_m_events))
    }

    fn submit_contingent_child(
        &mut self,
        group_id: GroupId,
        role: LegRole,
        spec: &ChildOrderSpec,
        action_ts: Timestamp,
    ) -> Result<SubmitCoreOutcome, BridgeError> {
        let bind = Some((group_id, role));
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
                self.submit_limit_core(
                    spec.cl_ord_id,
                    spec.side,
                    qty_u64,
                    price_u128,
                    spec.tif,
                    spec.expire_at,
                    disp_u64,
                    spec.user_data,
                    action_ts,
                    bind,
                )
            }
            OrdType::Market => {
                let qty_u64 = u64::try_from(spec.qty.mantissa())
                    .map_err(|_| BridgeError::Conversion("negative child qty"))?;
                self.submit_market_core(
                    spec.cl_ord_id,
                    spec.side,
                    qty_u64,
                    spec.user_data,
                    action_ts,
                    bind,
                )
            }
            OrdType::Stop | OrdType::StopLimit => self.submit_stop_core(spec, action_ts, bind),
            _ => Err(BridgeError::Unsupported(
                "unsupported child order type in cascade",
            )),
        }
    }

    fn record_ledger_fill(&mut self, key: OrderKey) {
        if self.allow_venue_ledger_eviction {
            return;
        }
        let count = self.ledger_used_by_order.entry(key).or_insert(0);
        *count = count.saturating_add(1);
        self.total_ledger_used = self.total_ledger_used.saturating_add(1);
    }

    fn insert_resting_maker(&mut self, ob_id: ObId, side: Side, price: u128, maker: RestingMaker) {
        self.remove_resting_maker(ob_id);
        self.next_fifo_seq = self.next_fifo_seq.saturating_add(1);
        let seq = self.next_fifo_seq;
        let levels = match side {
            Side::Buy => &mut self.bid_levels,
            Side::Sell => &mut self.ask_levels,
        };
        levels.entry(price).or_default().insert(seq, maker);
        self.resting_index.insert(ob_id, (side, price, seq));
    }

    fn remove_resting_maker(&mut self, ob_id: ObId) -> Option<Side> {
        if let Some((side, price, seq)) = self.resting_index.remove(&ob_id) {
            let levels = match side {
                Side::Buy => &mut self.bid_levels,
                Side::Sell => &mut self.ask_levels,
            };
            if let Some(level) = levels.get_mut(&price) {
                level.remove(&seq);
                if level.is_empty() {
                    levels.remove(&price);
                }
            }
            return Some(side);
        }
        None
    }

    fn apply_trade_to_resting_maker(&mut self, ob_id: ObId, fill_qty: u64) {
        if fill_qty == 0 {
            return;
        }
        let Some((side, price, seq)) = self.resting_index.get(&ob_id).copied() else {
            return;
        };
        let levels = match side {
            Side::Buy => &mut self.bid_levels,
            Side::Sell => &mut self.ask_levels,
        };
        let Some(old) = levels.get(&price).and_then(|l| l.get(&seq)).copied() else {
            return;
        };
        if fill_qty < old.visible {
            if let Some(entry) = levels.get_mut(&price).and_then(|l| l.get_mut(&seq)) {
                entry.visible -= fill_qty;
            }
        } else {
            let excess = fill_qty - old.visible;
            let remaining_hidden = old.hidden.saturating_sub(excess);
            if remaining_hidden > 0 {
                let take = if old.replenish_amount > 0 {
                    old.replenish_amount.min(remaining_hidden)
                } else {
                    remaining_hidden
                };
                self.insert_resting_maker(
                    ob_id,
                    side,
                    price,
                    RestingMaker {
                        key: old.key,
                        visible: take,
                        hidden: remaining_hidden - take,
                        replenish_amount: old.replenish_amount,
                    },
                );
            } else {
                self.remove_resting_maker(ob_id);
            }
        }
        self.on_book_side_changed(side);
    }

    #[allow(clippy::too_many_arguments)]
    fn sync_new_resting_order(
        &mut self,
        ob_id: ObId,
        key: OrderKey,
        side: Side,
        price: u128,
        visible: u64,
        hidden: u64,
        replenish_amount: u64,
    ) {
        if visible > 0 || hidden > 0 {
            self.insert_resting_maker(
                ob_id,
                side,
                price,
                RestingMaker {
                    key,
                    visible,
                    hidden,
                    replenish_amount,
                },
            );
            self.on_book_side_changed(side);
        }
    }

    fn stop_index_mut(
        &mut self,
        side: Side,
        deferred: bool,
    ) -> &mut BTreeMap<u128, BTreeSet<OrderKey>> {
        match (side, deferred) {
            (Side::Buy, false) => &mut self.buy_stop_index,
            (Side::Sell, false) => &mut self.sell_stop_index,
            (Side::Buy, true) => &mut self.deferred_buy_stops,
            (Side::Sell, true) => &mut self.deferred_sell_stops,
        }
    }

    fn insert_stop_order(&mut self, stop: RestingStopOrder) {
        if let Some(prev) = self.stop_orders.insert(stop.key, stop) {
            let prev_idx = self.stop_index_mut(prev.side, prev.deferred);
            if let Some(bucket) = prev_idx.get_mut(&prev.stop_px) {
                bucket.remove(&prev.key);
                if bucket.is_empty() {
                    prev_idx.remove(&prev.stop_px);
                }
            }
        }
        let idx = self.stop_index_mut(stop.side, stop.deferred);
        idx.entry(stop.stop_px).or_default().insert(stop.key);
    }

    fn remove_stop_order(&mut self, key: OrderKey) -> Option<RestingStopOrder> {
        let stop = self.stop_orders.remove(&key)?;
        let idx = self.stop_index_mut(stop.side, stop.deferred);
        if let Some(bucket) = idx.get_mut(&stop.stop_px) {
            bucket.remove(&key);
            if bucket.is_empty() {
                idx.remove(&stop.stop_px);
            }
        }
        Some(stop)
    }

    fn mark_stop_deferred(&mut self, key: OrderKey) {
        let Some((side, stop_px)) = self.stop_orders.get_mut(&key).and_then(|s| {
            if s.deferred {
                None
            } else {
                s.deferred = true;
                Some((s.side, s.stop_px))
            }
        }) else {
            return;
        };
        let active = self.stop_index_mut(side, false);
        if let Some(bucket) = active.get_mut(&stop_px) {
            bucket.remove(&key);
            if bucket.is_empty() {
                active.remove(&stop_px);
            }
        }
        self.stop_index_mut(side, true)
            .entry(stop_px)
            .or_default()
            .insert(key);
    }

    fn rearm_stop(&mut self, key: OrderKey) {
        let Some((side, stop_px)) = self.stop_orders.get_mut(&key).and_then(|s| {
            if !s.deferred {
                None
            } else {
                s.deferred = false;
                Some((s.side, s.stop_px))
            }
        }) else {
            return;
        };
        let deferred = self.stop_index_mut(side, true);
        if let Some(bucket) = deferred.get_mut(&stop_px) {
            bucket.remove(&key);
            if bucket.is_empty() {
                deferred.remove(&stop_px);
            }
        }
        self.stop_index_mut(side, false)
            .entry(stop_px)
            .or_default()
            .insert(key);
    }

    fn on_book_side_changed(&mut self, book_side: Side) {
        // A change on the bid side can unblock deferred sell stops; a change on the ask side
        // can unblock deferred buy stops.
        match book_side {
            Side::Buy => {
                self.deferred_sell_checked_from = None;
                self.deferred_sell_gen = self.deferred_sell_gen.wrapping_add(1);
            }
            Side::Sell => {
                self.deferred_buy_checked_to = None;
                self.deferred_buy_gen = self.deferred_buy_gen.wrapping_add(1);
            }
        }
    }

    fn invalidate_all_deferred_stops(&mut self) {
        self.deferred_buy_checked_to = None;
        self.deferred_sell_checked_from = None;
        self.deferred_buy_gen = self.deferred_buy_gen.wrapping_add(1);
        self.deferred_sell_gen = self.deferred_sell_gen.wrapping_add(1);
    }

    fn drain_pending_expiry(&mut self) -> (Vec<ContingentEvent>, Vec<MultiLegEvent>) {
        (
            std::mem::take(&mut self.pending_contingent_events),
            std::mem::take(&mut self.pending_multileg_events),
        )
    }

    fn prepend_pending_expiry(
        &mut self,
        contingent_events: &mut Vec<ContingentEvent>,
        multileg_events: &mut Vec<MultiLegEvent>,
    ) {
        if !self.pending_contingent_events.is_empty() {
            let mut merged = std::mem::take(&mut self.pending_contingent_events);
            merged.append(contingent_events);
            *contingent_events = merged;
        }
        if !self.pending_multileg_events.is_empty() {
            let mut merged = std::mem::take(&mut self.pending_multileg_events);
            merged.append(multileg_events);
            *multileg_events = merged;
        }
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
            if let Some(side) = self.remove_resting_maker(ob_id) {
                self.on_book_side_changed(side);
            }
        }
        self.key_to_cl.remove(&key);
        let _ = self.remove_stop_order(key);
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

fn extract_order_reject_reason(
    buf: &[Option<VenueOutput>; MAX_OUTPUTS_PER_CALL],
    written: usize,
) -> OrdRejReason {
    for out in buf.iter().take(written).flatten() {
        if let VenueOutput::EmitExecReport {
            ord_rej_reason: Some(reason),
            ..
        } = out
        {
            return *reason;
        }
    }
    OrdRejReason::Other
}

fn make_iceberg_order(
    id: ObId,
    price: u128,
    visible: u64,
    hidden: u64,
    side: Side,
    ts: Timestamp,
    tif: ObTif,
) -> ObOrderType<()> {
    ObOrderType::ReserveOrder {
        id,
        price: ObPrice::new(price),
        visible_quantity: ObQty::new(visible),
        hidden_quantity: ObQty::new(hidden),
        side: to_ob_side(side),
        user_id: ObHash32::zero(),
        timestamp: ObTimestampMs::new(ts.0 / 1_000_000),
        time_in_force: tif,
        replenish_threshold: ObQty::new(0),
        replenish_amount: NonZeroU64::new(visible),
        auto_replenish: true,
        extra_fields: (),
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

fn validate_multileg_seed_scale(
    target_qty: NonZeroQty,
    cum_executed: Qty,
) -> Result<(), MultiLegError> {
    let expected = target_qty.scale();
    let found = cum_executed.scale();
    match found.cmp(&expected) {
        std::cmp::Ordering::Equal => Ok(()),
        std::cmp::Ordering::Greater => {
            let factor = 10_i64
                .checked_pow(u32::from(found - expected))
                .ok_or(MultiLegError::ScaleMismatch { expected, found })?;
            let widened = target_qty
                .mantissa()
                .checked_mul(factor)
                .ok_or(MultiLegError::ScaleMismatch { expected, found })?;
            NonZeroQty::try_new(widened, found)
                .map(|_| ())
                .map_err(|_| MultiLegError::ScaleMismatch { expected, found })
        }
        std::cmp::Ordering::Less => {
            let factor = 10_i64
                .checked_pow(u32::from(expected - found))
                .ok_or(MultiLegError::ScaleMismatch { expected, found })?;
            cum_executed
                .mantissa()
                .checked_mul(factor)
                .map(|_| ())
                .ok_or(MultiLegError::ScaleMismatch { expected, found })
        }
    }
}

struct SubmitCoreOutcome {
    order_key: OrderKey,
    book_id: ObId,
    trade_count: usize,
    touched_keys: Vec<OrderKey>,
    deferred_stop_events: Vec<ContingentEvent>,
}

enum CascadeWork {
    OrderKey(OrderKey),
    Action(ContingentAction),
}

fn remaining_bracket_qty(entry_cum: Qty, sib_cum: Qty, book_scale: u8) -> Option<NonZeroQty> {
    let s = entry_cum.scale().max(sib_cum.scale()).max(book_scale);
    let e_m = i128::from(entry_cum.mantissa())
        .saturating_mul(10_i128.pow(u32::from(s - entry_cum.scale())));
    let sib_m =
        i128::from(sib_cum.mantissa()).saturating_mul(10_i128.pow(u32::from(s - sib_cum.scale())));
    let rem = e_m.saturating_sub(sib_m);
    if rem <= 0 {
        return None;
    }
    let rem_i64 = i64::try_from(rem).ok()?;
    NonZeroQty::try_new(rem_i64, s).ok()
}

fn clamp_child_spec_to_qty(spec: &mut ChildOrderSpec, rem: NonZeroQty) {
    let cmp_gt = |a: NonZeroQty, b: NonZeroQty| -> bool {
        let s = a.scale().max(b.scale());
        let a_m = i128::from(a.mantissa()).saturating_mul(10_i128.pow(u32::from(s - a.scale())));
        let b_m = i128::from(b.mantissa()).saturating_mul(10_i128.pow(u32::from(s - b.scale())));
        a_m > b_m
    };
    if cmp_gt(spec.qty, rem) {
        spec.qty = rem;
        spec.term_qty_scale = rem.scale();
    }
    if let Some(disp) = spec.display_qty
        && cmp_gt(disp, spec.qty)
    {
        spec.display_qty = Some(spec.qty);
    }
    if let Some(min) = spec.min_qty
        && cmp_gt(min, spec.qty)
    {
        spec.min_qty = Some(spec.qty);
    }
}

const fn is_terminal(status: OrdStatus) -> bool {
    matches!(
        status,
        OrdStatus::Filled | OrdStatus::Canceled | OrdStatus::Rejected | OrdStatus::Expired
    )
}
