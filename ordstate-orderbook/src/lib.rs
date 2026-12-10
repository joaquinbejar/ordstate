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
//!        │
//!        ▼
//! orderbook_rs::OrderBook<()>        (L3 price-time priority matching engine)
//!        │  TradeResult / cancel
//!        ▼
//! VenueRegistry::EngineFill / Accept (exact fixed-point updates)
//!        │  OrderView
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
    ClOrdId, ExecId, ExecInstFlags, IdError, InstrumentId, MAX_OUTPUTS_PER_CALL, MathError,
    NonZeroQty, OrdStatus, OrdType, OrderKey, OrderView, OrdstateError, Price, PriceSpec, Qty,
    RegistryConfig, Side, TimeInForce, Timestamp, UserData, VenueInput, VenueOrderId,
    VenueRegistry,
};
use pricelevel::MatchResult as ObMatchResult;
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
    /// # Errors
    /// Returns [`BridgeError`] if admission, matching, or cascade processing fails.
    pub fn submit_limit(
        &mut self,
        cl_ord_id: &str,
        side: Side,
        qty: u64,
        price: u128,
        tif: TimeInForce,
        ts: Timestamp,
    ) -> Result<SubmitOutcome, BridgeError> {
        let cl = ClOrdId::try_new(cl_ord_id.as_bytes())?;
        self.submit_limit_inner(cl, side, qty, price, tif, None, ts)
    }

    /// Submits an iceberg limit order (`visible_qty` displayed + `hidden_qty` reserve) through
    /// `VenueRegistry` and `OrderBook`.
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
        self.submit_limit_inner(cl, side, total_qty, price, tif, Some(visible_qty), ts)
    }

    /// Submits a market order through `VenueRegistry` and `OrderBook`, applying all maker/taker
    /// fills, canceling any unfilled remainder, and cascading contingent/multi-leg actions.
    ///
    /// # Errors
    /// Returns [`BridgeError`] if admission, matching, or cascade processing fails.
    pub fn submit_market(
        &mut self,
        cl_ord_id: &str,
        side: Side,
        qty: u64,
        ts: Timestamp,
    ) -> Result<SubmitOutcome, BridgeError> {
        let cl = ClOrdId::try_new(cl_ord_id.as_bytes())?;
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
                user_data: UserData(0),
                ts,
            },
            &mut buf,
        )?;
        let key = res
            .key
            .ok_or(BridgeError::Conversion("missing order key"))?;
        let ob_id = self.alloc_book_id(key, cl);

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

        let mut touched_keys = Vec::new();
        touched_keys.push(key);
        let trade_count = match self.book.submit_market_order(ob_id, qty, to_ob_side(side)) {
            Ok(mr) => {
                let count = mr.trades().as_vec().len();
                self.apply_match_result(key, &mr, ts, &mut touched_keys)?;
                count
            }
            Err(OrderBookError::InsufficientLiquidity { .. }) => 0,
            Err(err) => return Err(BridgeError::OrderBook(err)),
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
    /// # Errors
    /// Returns [`BridgeError::Contingent`] if registration violates OTO invariants.
    pub fn register_oto(
        &mut self,
        entry: OrderKey,
        child: ChildOrderSpec,
        policy: TriggerPolicy,
    ) -> Result<GroupId, BridgeError> {
        Ok(self.contingent.register_oto(entry, child, policy)?)
    }

    /// Registers a Bracket (OTOCO) group (entry order + armed Take-Profit & Stop-Loss OCO pair).
    ///
    /// # Errors
    /// Returns [`BridgeError::Contingent`] if registration violates Bracket invariants.
    pub fn register_bracket(
        &mut self,
        entry: OrderKey,
        take_profit: ChildOrderSpec,
        stop_loss: ChildOrderSpec,
        trigger_policy: TriggerPolicy,
        oco_policy: OcoCancelPolicy,
    ) -> Result<GroupId, BridgeError> {
        Ok(self.contingent.register_bracket(
            entry,
            take_profit,
            stop_loss,
            trigger_policy,
            oco_policy,
        )?)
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

    #[allow(clippy::too_many_arguments)]
    fn submit_limit_inner(
        &mut self,
        cl_ord_id: ClOrdId,
        side: Side,
        qty: u64,
        price: u128,
        tif: TimeInForce,
        display_qty: Option<u64>,
        ts: Timestamp,
    ) -> Result<SubmitOutcome, BridgeError> {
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
        let ob_tif = to_ob_tif(tif)?;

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
                expire_at: None,
                exec_inst: ExecInstFlags::NONE,
                display_qty: disp_qty,
                min_qty: None,
                price_spec: PriceSpec::None,
                user_data: UserData(0),
                ts,
            },
            &mut buf,
        )?;
        let key = res
            .key
            .ok_or(BridgeError::Conversion("missing order key"))?;
        let ob_id = self.alloc_book_id(key, cl_ord_id);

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
        let trade_count = if let Some(visible) = display_qty {
            let hidden = qty - visible;
            let _ = self.book.add_iceberg_order(
                ob_id,
                price,
                visible,
                hidden,
                to_ob_side(side),
                ob_tif,
                None,
            )?;
            0
        } else {
            let (_resting, maybe_trade) = self.book.add_limit_order_with_result(
                ob_id,
                price,
                qty,
                to_ob_side(side),
                ob_tif,
                None,
            )?;
            if let Some(tr) = maybe_trade {
                let count = tr.match_result.trades().as_vec().len();
                self.apply_match_result(key, &tr.match_result, ts, &mut touched_keys)?;
                count
            } else {
                0
            }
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

        let (contingent_events, multileg_events) = self.cascade_updates(touched_keys, ts)?;
        Ok(SubmitOutcome {
            order_key: key,
            book_id: ob_id,
            trade_count,
            contingent_events,
            multileg_events,
        })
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
        let _ = self.registry.apply(
            VenueInput::ClientCancelRequest {
                cl_ord_id: req_cl_ord_id,
                orig_cl_ord_id: orig_cl,
                report_exec_id: rep_id,
                ts,
            },
            &mut buf,
        )?;

        let _ = self.book.cancel_order(ob_id)?;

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
    ) -> Result<(), BridgeError> {
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        for tx in mr.trades().as_vec() {
            let fill_qty_i64 = i64::try_from(tx.quantity().as_u64())
                .map_err(|_| BridgeError::Conversion("fill qty exceeds i64"))?;
            let fill_px_i64 = i64::try_from(tx.price().as_u128())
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
        Ok(())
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

            // 1. Multi-leg notifications
            let m_ev = self.multileg.on_order_update(key, &view)?;
            all_m_events.extend(m_ev);

            // 2. Contingent orchestrator notifications & action cascades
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
                        let limit_px = spec.limit_px.ok_or(BridgeError::Unsupported(
                            "triggered child order without limit_px",
                        ))?;
                        let price_u128 = u128::try_from(limit_px.mantissa())
                            .map_err(|_| BridgeError::Conversion("negative child limit price"))?;
                        let qty_u64 = u64::try_from(spec.qty.mantissa())
                            .map_err(|_| BridgeError::Conversion("negative child qty"))?;
                        let child_outcome = self.submit_limit_inner(
                            spec.cl_ord_id,
                            spec.side,
                            qty_u64,
                            price_u128,
                            spec.tif,
                            None,
                            action_ts,
                        )?;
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

fn to_ob_tif(tif: TimeInForce) -> Result<ObTif, BridgeError> {
    match tif {
        TimeInForce::Gtc => Ok(ObTif::Gtc),
        TimeInForce::Ioc => Ok(ObTif::Ioc),
        TimeInForce::Fok => Ok(ObTif::Fok),
        TimeInForce::Day => Ok(ObTif::Day),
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
