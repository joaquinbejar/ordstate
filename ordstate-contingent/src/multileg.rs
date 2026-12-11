//! Native multi-leg order tracking with **per-leg fills**, ratio-balance verification,
//! *legged-out* anomaly detection, and exact fixed-point signed net cashflow accounting.
//!
//! Unlike single-order package combos (modeled as one [`ordstate_core::OrderState`] with a net
//! price), `MultiLegTracker` coordinates `N >= 2` independent leg orders in `ClientRegistry` or
//! `VenueRegistry` (e.g. vertical spreads, butterflies, iron condors, or cross-venue legs).

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use ordstate_core::prelude::{
    ClOrdId, IdError, InstrumentId, NonZeroQty, OrdStatus, OrderKey, OrderView, Price, RawNotional,
    Side, Timestamp,
};
use thiserror::Error;

use crate::types::DEFAULT_MAX_CANCEL_RETRIES;

/// Maximum byte length allowed for [`MultiLegConfig::id_prefix`].
///
/// Guarantees that `{prefix}-{u64}-{u64}` (at most `prefix.len() + 42` bytes) always
/// fits within `ordstate_core`'s 64-byte `ClOrdId` limit.
pub const MAX_MULTILEG_PREFIX_LEN: usize = 22;

/// Monotonic identifier for a registered multi-leg strategy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MultiLegId(pub u64);

/// Zero-based index of a leg within a [`MultiLegOrder`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LegId(pub u16);

/// Lifecycle status of a [`MultiLegOrder`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MultiLegStatus {
    /// No leg has recorded any fill yet and at least one leg is still open.
    Working,
    /// At least one leg has recorded fills and remaining legs are still open.
    PartiallyFilled,
    /// At least one leg closed short of the ratio achieved by another filled leg
    /// (partial-leg execution risk requiring host/risk intervention).
    LeggedOut,
    /// Every leg reached its full target quantity (`cum_qty == target_qty`).
    Filled,
    /// Every leg terminated with partial fills that are balanced across all leg ratios.
    PartiallyFilledClosed,
    /// Every leg terminated with zero fills.
    Canceled,
}

impl MultiLegStatus {
    /// Returns `true` when the status is unconditionally terminal (`Filled`,
    /// `PartiallyFilledClosed`, or `Canceled`).
    ///
    /// [`MultiLegStatus::LeggedOut`] returns `false` here because other legs may still be open;
    /// check [`MultiLegOrder::is_terminal`] to test whether a strategy (including `LeggedOut`)
    /// has all legs terminal and may be purged via [`MultiLegTracker::purge_terminal`].
    #[must_use]
    pub const fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Filled | Self::PartiallyFilledClosed | Self::Canceled
        )
    }
}

/// Specification of a single leg when registering a multi-leg strategy.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MultiLegLegSpec {
    /// Registry handle for this leg's individual order.
    pub order_key: OrderKey,
    /// Instrument identifier for this leg.
    pub instrument_id: InstrumentId,
    /// Side (`Buy` or `Sell`) of this leg.
    pub side: Side,
    /// Positive integer ratio of this leg within the strategy (e.g. `1`, `2`, `1` for a butterfly).
    pub ratio: u32,
    /// Target quantity for this leg (typically `strategy_qty * ratio`).
    pub target_qty: NonZeroQty,
}

/// Tracked per-leg execution state inside a [`MultiLegOrder`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MultiLegLegState {
    /// Zero-based leg index.
    pub leg_id: LegId,
    /// Underlying registry order handle.
    pub order_key: OrderKey,
    /// Instrument identifier.
    pub instrument_id: InstrumentId,
    /// Leg side.
    pub side: Side,
    /// Positive integer leg ratio.
    pub ratio: u32,
    /// Target quantity for this leg.
    pub target_qty: NonZeroQty,
    /// Cumulative executed quantity in `target_qty.scale()` raw units.
    pub cum_qty_raw: i64,
    /// Latest average fill price reported by `OrderView::avg_px()`.
    pub avg_px: Option<Price>,
    /// Cumulative notional (`i128`, raw fixed-point from `OrderView::notional`).
    pub notional_raw: i128,
    /// Latest observed FIX `OrdStatus`.
    pub last_status: OrdStatus,
    /// Whether this leg has reached a terminal `OrdStatus`.
    pub is_terminal: bool,
    /// Whether a cancel request has already been emitted via `cancel_remaining_legs`.
    pub cancel_requested: bool,
    /// Whether `OrderView::has_pending_cancel == true` has been observed for the current
    /// in-flight cancel request on this leg.
    pub cancel_pending_observed: bool,
    /// Number of cancel retries already performed for this leg after cancel rejections.
    pub cancel_retry_count: u32,
    /// Whether cancel retries for this leg have been exhausted and `CancelFailed` was emitted.
    pub cancel_failed: bool,
}

impl MultiLegLegState {
    /// Returns the number of complete strategy spread units executed on this leg
    /// (`cum_qty_raw / ratio`).
    #[must_use]
    pub fn completed_units(&self) -> i64 {
        self.cum_qty_raw / i64::from(self.ratio)
    }

    /// Returns the remaining unfilled raw quantity for this leg.
    #[must_use]
    pub fn remaining_qty_raw(&self) -> i64 {
        (self.target_qty.mantissa() - self.cum_qty_raw).max(0)
    }

    /// Returns `true` when this leg has filled at least its full `target_qty`.
    #[must_use]
    pub fn is_fully_filled(&self) -> bool {
        self.cum_qty_raw >= self.target_qty.mantissa()
    }
}

/// Immutable snapshot of a tracked multi-leg strategy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MultiLegOrder {
    /// Unique multi-leg identifier.
    pub id: MultiLegId,
    /// Current aggregate lifecycle status.
    pub status: MultiLegStatus,
    /// Ordered per-leg state snapshots.
    pub legs: Vec<MultiLegLegState>,
}

impl MultiLegOrder {
    /// Returns `true` when the strategy is in a terminal state and all legs have terminated,
    /// matching the exact precondition required by [`MultiLegTracker::purge_terminal`].
    #[must_use]
    pub fn is_terminal(&self) -> bool {
        matches!(
            self.status,
            MultiLegStatus::Filled
                | MultiLegStatus::PartiallyFilledClosed
                | MultiLegStatus::Canceled
                | MultiLegStatus::LeggedOut
        ) && self.legs.iter().all(|l| l.is_terminal)
    }

    /// Returns `(min_completed_units, max_completed_units)` across all legs.
    #[must_use]
    pub fn unit_bounds(&self) -> (i64, i64) {
        let mut min_u = i64::MAX;
        let mut max_u = i64::MIN;
        for leg in &self.legs {
            let u = leg.completed_units();
            if u < min_u {
                min_u = u;
            }
            if u > max_u {
                max_u = u;
            }
        }
        (min_u, max_u)
    }

    /// Returns `true` if all legs have exact ratio-balanced cumulative quantities
    /// (`cum_a * ratio_b == cum_b * ratio_a` after aligning per-leg quantity scales).
    #[must_use]
    pub fn is_ratio_balanced(&self) -> bool {
        self.legs
            .windows(2)
            .all(|w| compare_leg_progress(&w[0], &w[1]) == Ordering::Equal)
    }

    /// Computes exact signed net cashflow notional across all legs (`Sell` adds, `Buy` subtracts)
    /// in raw `i128` units, returning `None` on overflow.
    ///
    /// Callers must ensure all legs share compatible accounting scales before comparing magnitudes.
    #[must_use]
    pub fn signed_net_notional_raw(&self) -> Option<i128> {
        let mut acc: i128 = 0;
        for leg in &self.legs {
            let signed = match leg.side {
                Side::Buy => leg.notional_raw.checked_neg()?,
                Side::Sell => leg.notional_raw,
            };
            acc = acc.checked_add(signed)?;
        }
        Some(acc)
    }
}

/// Deterministic event emitted by [`MultiLegTracker::on_order_update`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum MultiLegEvent {
    /// A leg advanced its cumulative executed quantity.
    LegFillProgress {
        /// Owning multi-leg strategy.
        multi_leg_id: MultiLegId,
        /// Index of the leg that filled.
        leg_id: LegId,
        /// Registry handle of the leg.
        order_key: OrderKey,
        /// Updated cumulative executed quantity (raw units).
        cum_qty_raw: i64,
        /// Target quantity (raw units).
        target_qty_raw: i64,
    },
    /// Legs currently have unequal completed spread units (`max_units > min_units`).
    RatioImbalance {
        /// Owning multi-leg strategy.
        multi_leg_id: MultiLegId,
        /// Minimum completed spread units across all legs.
        min_units: i64,
        /// Maximum completed spread units across all legs.
        max_units: i64,
    },
    /// Critical risk event: at least one leg terminated without matching the executed ratio of
    /// another filled leg (*legged-out* execution).
    LeggedOut {
        /// Affected multi-leg strategy.
        multi_leg_id: MultiLegId,
        /// Number of legs that recorded fills.
        filled_legs: u16,
        /// Number of legs that terminated short of the strategy's executed ratio.
        short_legs: u16,
    },
    /// Every leg reached its full target quantity.
    MultiLegFilled {
        /// Completed multi-leg strategy.
        multi_leg_id: MultiLegId,
    },
    /// Every leg terminated with partial fills that are ratio-balanced across all legs.
    MultiLegPartiallyFilledClosed {
        /// Closed partially-filled multi-leg strategy.
        multi_leg_id: MultiLegId,
    },
    /// Every leg terminated with zero fills.
    MultiLegCanceled {
        /// Canceled multi-leg strategy.
        multi_leg_id: MultiLegId,
    },
    /// Cancel retries for an open leg reached the configured maximum (`max_cancel_retries`)
    /// without terminating the leg. No further automatic cancel retries will be permitted;
    /// the host/risk engine must intervene.
    CancelFailed {
        /// Affected multi-leg strategy.
        multi_leg_id: MultiLegId,
        /// Zero-based leg index within the strategy.
        leg_id: LegId,
        /// Registry handle of the leg whose cancel failed.
        order_key: OrderKey,
        /// Total cancel attempts emitted (initial attempt plus retries).
        attempts: u32,
    },
}

/// Deterministic action emitted by [`MultiLegTracker`] for the host to execute against
/// `ClientRegistry` or `VenueRegistry`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum MultiLegAction {
    /// Request cancellation of an active leg order belonging to a multi-leg strategy.
    CancelLeg {
        /// Owning multi-leg strategy identifier.
        multi_leg_id: MultiLegId,
        /// Zero-based leg index within the strategy.
        leg_id: LegId,
        /// Target order handle in the registry.
        order_key: OrderKey,
        /// Deterministic cancel request `ClOrdId`.
        req_cl_ord_id: ClOrdId,
        /// Caller-supplied timestamp.
        ts: Timestamp,
    },
}

/// Configuration and persistable counter state for [`MultiLegTracker`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MultiLegConfig {
    /// Prefix used when formatting deterministic cancel `ClOrdId`s (default: `"MLCXL"`).
    /// Must be non-empty and at most [`MAX_MULTILEG_PREFIX_LEN`] bytes.
    pub id_prefix: String,
    /// Next `MultiLegId` sequence number to allocate (clamped to `>= 1`, default: `1`).
    pub next_id: u64,
    /// Next cancel request sequence number to allocate (clamped to `>= 1`, default: `1`).
    pub next_cancel_seq: u64,
    /// Maximum number of automatic cancel retries per leg after cancel rejections (default: `3`).
    pub max_cancel_retries: u32,
}

impl Default for MultiLegConfig {
    fn default() -> Self {
        Self {
            id_prefix: String::from("MLCXL"),
            next_id: 1,
            next_cancel_seq: 1,
            max_cancel_retries: DEFAULT_MAX_CANCEL_RETRIES,
        }
    }
}

/// Maximum number of legs supported in a single [`MultiLegOrder`] (`u16::MAX = 65_535`).
///
/// Bounding at `u16::MAX` ensures zero-based [`LegId`] indices and `u16` leg counters in
/// [`MultiLegEvent::LeggedOut`] can never wrap or overflow.
pub const MAX_MULTILEG_LEGS: usize = u16::MAX as usize;

/// Errors returned by [`MultiLegTracker`].
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum MultiLegError {
    /// Multi-leg strategies require at least 2 legs.
    #[error("multi-leg strategy requires at least 2 legs, got {count}")]
    TooFewLegs {
        /// Number of legs supplied.
        count: usize,
    },
    /// Multi-leg strategies support at most [`MAX_MULTILEG_LEGS`] legs.
    #[error("multi-leg strategy exceeds maximum of {max} legs, got {count}")]
    TooManyLegs {
        /// Number of legs supplied.
        count: usize,
        /// Maximum supported leg count (`MAX_MULTILEG_LEGS`).
        max: usize,
    },
    /// A leg was registered with `ratio == 0`.
    #[error("leg at index {leg_index} has ratio 0")]
    ZeroRatio {
        /// Zero-based leg index.
        leg_index: usize,
    },
    /// The same `OrderKey` was supplied twice in one registration call.
    #[error("duplicate order key {0:?} in multi-leg registration")]
    DuplicateOrderKey(OrderKey),
    /// An `OrderKey` is already tracked by an active multi-leg strategy.
    #[error("order key {key:?} is already bound to multi-leg {existing:?}")]
    OrderAlreadyBound {
        /// Conflicting order key.
        key: OrderKey,
        /// Existing owning multi-leg ID.
        existing: MultiLegId,
    },
    /// The referenced multi-leg ID does not exist.
    #[error("unknown multi-leg id {0:?}")]
    UnknownMultiLeg(MultiLegId),
    /// Cannot purge a multi-leg strategy while it is still active.
    #[error("multi-leg {0:?} is not in a terminal state")]
    NotTerminal(MultiLegId),
    /// Quantity scale of an observed `OrderView` did not match the leg's `target_qty` scale.
    #[error("leg quantity scale mismatch: expected {expected}, found {found}")]
    ScaleMismatch {
        /// Expected scale from `target_qty`.
        expected: u8,
        /// Observed scale from `OrderView::cum_executed`.
        found: u8,
    },
    /// Deterministic cancel ID formatting failed.
    #[error("failed to construct cancel ClOrdId: {0}")]
    Id(#[from] IdError),
}

/// Pure, deterministic tracker for native multi-leg strategies with per-leg fills.
#[derive(Debug, Clone)]
pub struct MultiLegTracker {
    id_prefix: Option<String>,
    next_id: u64,
    next_cancel_seq: u64,
    max_cancel_retries: u32,
    orders: BTreeMap<MultiLegId, MultiLegOrder>,
    order_index: BTreeMap<OrderKey, (MultiLegId, LegId)>,
    pending_events: BTreeMap<MultiLegId, Vec<MultiLegEvent>>,
}

impl Default for MultiLegTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl MultiLegTracker {
    /// Creates an empty [`MultiLegTracker`] with default prefix `"MLCXL"` and counters
    /// starting at `1`.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            id_prefix: None,
            next_id: 1,
            next_cancel_seq: 1,
            max_cancel_retries: DEFAULT_MAX_CANCEL_RETRIES,
            orders: BTreeMap::new(),
            order_index: BTreeMap::new(),
            pending_events: BTreeMap::new(),
        }
    }

    /// Creates an empty [`MultiLegTracker`] with a custom `ClOrdId` prefix to prevent cancel
    /// ID collisions across multiple tracker instances on the same registry or session.
    ///
    /// # Errors
    /// Returns [`MultiLegError::Id`] if `prefix` is empty or exceeds
    /// [`MAX_MULTILEG_PREFIX_LEN`] bytes (leaving room for `-{u64}-{u64}`).
    pub fn with_id_prefix(prefix: impl Into<String>) -> Result<Self, MultiLegError> {
        let prefix = prefix.into();
        validate_multileg_prefix(&prefix)?;
        Ok(Self {
            id_prefix: Some(prefix),
            next_id: 1,
            next_cancel_seq: 1,
            max_cancel_retries: DEFAULT_MAX_CANCEL_RETRIES,
            orders: BTreeMap::new(),
            order_index: BTreeMap::new(),
            pending_events: BTreeMap::new(),
        })
    }

    /// Creates an empty [`MultiLegTracker`] from a persisted [`MultiLegConfig`], restoring its
    /// prefix and monotonic sequence counters after a restart.
    ///
    /// # Errors
    /// Returns [`MultiLegError::Id`] if `config.id_prefix` is empty or exceeds
    /// [`MAX_MULTILEG_PREFIX_LEN`] bytes (leaving room for `-{u64}-{u64}`).
    pub fn with_config(config: MultiLegConfig) -> Result<Self, MultiLegError> {
        validate_multileg_prefix(&config.id_prefix)?;
        Ok(Self {
            id_prefix: Some(config.id_prefix),
            next_id: config.next_id.max(1),
            next_cancel_seq: config.next_cancel_seq.max(1),
            max_cancel_retries: config.max_cancel_retries,
            orders: BTreeMap::new(),
            order_index: BTreeMap::new(),
            pending_events: BTreeMap::new(),
        })
    }

    /// Exports the current prefix and sequence counters for persistence across restarts.
    #[must_use]
    pub fn config(&self) -> MultiLegConfig {
        MultiLegConfig {
            id_prefix: self
                .id_prefix
                .clone()
                .unwrap_or_else(|| String::from("MLCXL")),
            next_id: self.next_id,
            next_cancel_seq: self.next_cancel_seq,
            max_cancel_retries: self.max_cancel_retries,
        }
    }

    /// Registers a multi-leg strategy consisting of `2..=MAX_MULTILEG_LEGS` already-submitted leg orders.
    ///
    /// # Errors
    /// Returns [`MultiLegError::TooFewLegs`], [`MultiLegError::TooManyLegs`],
    /// [`MultiLegError::ZeroRatio`], [`MultiLegError::DuplicateOrderKey`], or
    /// [`MultiLegError::OrderAlreadyBound`].
    pub fn register_multileg(
        &mut self,
        specs: &[MultiLegLegSpec],
    ) -> Result<MultiLegId, MultiLegError> {
        if specs.len() < 2 {
            return Err(MultiLegError::TooFewLegs { count: specs.len() });
        }
        if specs.len() > MAX_MULTILEG_LEGS {
            return Err(MultiLegError::TooManyLegs {
                count: specs.len(),
                max: MAX_MULTILEG_LEGS,
            });
        }

        let mut seen = BTreeSet::new();
        for (idx, spec) in specs.iter().enumerate() {
            if spec.ratio == 0 {
                return Err(MultiLegError::ZeroRatio { leg_index: idx });
            }
            if !seen.insert(spec.order_key) {
                return Err(MultiLegError::DuplicateOrderKey(spec.order_key));
            }
            if let Some(&(existing, _)) = self.order_index.get(&spec.order_key) {
                return Err(MultiLegError::OrderAlreadyBound {
                    key: spec.order_key,
                    existing,
                });
            }
        }

        let id = MultiLegId(self.next_id);
        self.next_id = self.next_id.saturating_add(1);

        let mut legs = Vec::with_capacity(specs.len());
        for (idx, spec) in specs.iter().enumerate() {
            let leg_idx = u16::try_from(idx).map_err(|_| MultiLegError::TooManyLegs {
                count: specs.len(),
                max: MAX_MULTILEG_LEGS,
            })?;
            let leg_id = LegId(leg_idx);
            self.order_index.insert(spec.order_key, (id, leg_id));
            legs.push(MultiLegLegState {
                leg_id,
                order_key: spec.order_key,
                instrument_id: spec.instrument_id,
                side: spec.side,
                ratio: spec.ratio,
                target_qty: spec.target_qty,
                cum_qty_raw: 0,
                avg_px: None,
                notional_raw: 0,
                last_status: OrdStatus::PendingNew,
                is_terminal: false,
                cancel_requested: false,
                cancel_pending_observed: false,
                cancel_retry_count: 0,
                cancel_failed: false,
            });
        }

        self.orders.insert(
            id,
            MultiLegOrder {
                id,
                status: MultiLegStatus::Working,
                legs,
            },
        );
        Ok(id)
    }

    /// Returns a tracked multi-leg strategy by ID.
    #[must_use]
    pub fn get(&self, id: MultiLegId) -> Option<&MultiLegOrder> {
        self.orders.get(&id)
    }

    /// Returns the multi-leg ID owning `order_key`, if any.
    #[must_use]
    pub fn multi_leg_for_order(&self, order_key: OrderKey) -> Option<MultiLegId> {
        self.order_index.get(&order_key).map(|&(id, _)| id)
    }

    /// Returns the number of tracked multi-leg strategies.
    #[must_use]
    pub fn active_count(&self) -> usize {
        self.orders.len()
    }

    /// Feeds an updated [`OrderView`] for `order_key` into the tracker.
    ///
    /// When exact cashflow accounting is required across non-integer average fill prices, prefer
    /// [`Self::on_order_update_with_notional`] using `registry.order_notional(order_key)`.
    ///
    /// Automatic cancel-rejection detection via `on_order_update` observes transitions where
    /// `view.has_pending_cancel` is first seen as `true` and later clears to `false` while the
    /// leg remains open. Hosts that only feed views on venue reports (without feeding the
    /// intermediate `PendingCancel` view after sending a cancel) must call
    /// [`Self::on_cancel_rejected_with_event`] or [`Self::on_cancel_rejected`] explicitly.
    ///
    /// Orders not belonging to any registered multi-leg strategy are ignored and return an empty
    /// event list.
    ///
    /// # Errors
    /// Returns [`MultiLegError::ScaleMismatch`] if `view.cum_executed.scale()` differs from the
    /// leg's registered `target_qty.scale()`.
    pub fn on_order_update(
        &mut self,
        order_key: OrderKey,
        view: &OrderView,
    ) -> Result<Vec<MultiLegEvent>, MultiLegError> {
        self.on_order_update_inner(order_key, view, None)
    }

    /// Feeds an updated [`OrderView`] together with the exact cumulative execution notional
    /// (`registry.order_notional(order_key)`) into the tracker, avoiding average-price rounding
    /// drift in [`MultiLegOrder::signed_net_notional_raw`].
    ///
    /// # Errors
    /// Returns [`MultiLegError::ScaleMismatch`] if `view.cum_executed.scale()` differs from the
    /// leg's registered `target_qty.scale()`.
    pub fn on_order_update_with_notional(
        &mut self,
        order_key: OrderKey,
        view: &OrderView,
        exact_notional: RawNotional,
    ) -> Result<Vec<MultiLegEvent>, MultiLegError> {
        self.on_order_update_inner(order_key, view, Some(exact_notional))
    }

    fn on_order_update_inner(
        &mut self,
        order_key: OrderKey,
        view: &OrderView,
        exact_notional: Option<RawNotional>,
    ) -> Result<Vec<MultiLegEvent>, MultiLegError> {
        let mut events = Vec::new();
        let Some(&(id, leg_id)) = self.order_index.get(&order_key) else {
            return Ok(events);
        };
        if let Some(pending) = self.pending_events.remove(&id) {
            events.extend(pending);
        }
        let max_cancel_retries = self.max_cancel_retries;
        let Some(order) = self.orders.get_mut(&id) else {
            return Ok(events);
        };
        let prev_status = order.status;

        let leg = &mut order.legs[usize::from(leg_id.0)];
        let expected_scale = leg.target_qty.scale();
        let found_scale = view.cum_executed.scale();

        let new_cum =
            match found_scale.cmp(&expected_scale) {
                Ordering::Equal => view.cum_executed.mantissa(),
                Ordering::Greater => {
                    // Accounting scale widened (e.g. fractional fill): widen leg's target_qty and
                    // prior cum_qty_raw to match found_scale losslessly.
                    let factor = 10_i64
                        .checked_pow(u32::from(found_scale - expected_scale))
                        .ok_or(MultiLegError::ScaleMismatch {
                            expected: expected_scale,
                            found: found_scale,
                        })?;
                    let widened_target_m = leg.target_qty.mantissa().checked_mul(factor).ok_or(
                        MultiLegError::ScaleMismatch {
                            expected: expected_scale,
                            found: found_scale,
                        },
                    )?;
                    let widened_target = NonZeroQty::try_new(widened_target_m, found_scale)
                        .map_err(|_| MultiLegError::ScaleMismatch {
                            expected: expected_scale,
                            found: found_scale,
                        })?;
                    let widened_prev_cum = leg.cum_qty_raw.checked_mul(factor).ok_or(
                        MultiLegError::ScaleMismatch {
                            expected: expected_scale,
                            found: found_scale,
                        },
                    )?;
                    leg.target_qty = widened_target;
                    leg.cum_qty_raw = widened_prev_cum;
                    view.cum_executed.mantissa()
                }
                Ordering::Less => {
                    // View has a coarser scale than the leg's widened scale: rescale view up.
                    let factor = 10_i64
                        .checked_pow(u32::from(expected_scale - found_scale))
                        .ok_or(MultiLegError::ScaleMismatch {
                            expected: expected_scale,
                            found: found_scale,
                        })?;
                    view.cum_executed.mantissa().checked_mul(factor).ok_or(
                        MultiLegError::ScaleMismatch {
                            expected: expected_scale,
                            found: found_scale,
                        },
                    )?
                }
            };

        let prev_cum = leg.cum_qty_raw;
        let prev_terminal = leg.is_terminal;
        let new_notional = match exact_notional {
            Some(n) => n.get(),
            None => view
                .avg_px
                .map_or(0, |px| i128::from(new_cum) * i128::from(px.mantissa())),
        };
        let new_terminal = matches!(
            view.ord_status,
            OrdStatus::Filled | OrdStatus::Canceled | OrdStatus::Rejected | OrdStatus::Expired
        );

        leg.cum_qty_raw = new_cum;
        leg.avg_px = view.avg_px;
        leg.notional_raw = new_notional;
        leg.last_status = view.ord_status;
        leg.is_terminal = new_terminal;

        // Clear the cancel latch only after a pending cancel has actually been observed in
        // flight for this request and has then disappeared (e.g. CancelReject or SendFailed),
        // and respect the configured retry cap.
        if leg.cancel_requested && !new_terminal {
            if view.has_pending_cancel {
                leg.cancel_pending_observed = true;
            } else if leg.cancel_pending_observed {
                leg.cancel_pending_observed = false;
                if leg.cancel_retry_count < max_cancel_retries {
                    leg.cancel_retry_count = leg.cancel_retry_count.saturating_add(1);
                    leg.cancel_requested = false;
                } else if !leg.cancel_failed {
                    leg.cancel_failed = true;
                    events.push(MultiLegEvent::CancelFailed {
                        multi_leg_id: id,
                        leg_id,
                        order_key,
                        attempts: leg.cancel_retry_count.saturating_add(1),
                    });
                }
            }
        }

        // O(1) fast path: if neither cumulative execution quantity nor terminal state changed,
        // aggregate multi-leg status and unit bounds are invariant.
        if new_cum == prev_cum && new_terminal == prev_terminal {
            return Ok(events);
        }

        if new_cum > prev_cum {
            events.push(MultiLegEvent::LegFillProgress {
                multi_leg_id: id,
                leg_id,
                order_key,
                cum_qty_raw: new_cum,
                target_qty_raw: leg.target_qty.mantissa(),
            });
        }

        // Single-pass aggregate scan over all legs.
        let mut all_filled = true;
        let mut all_terminal = true;
        let mut any_terminal = false;
        let mut filled_legs: u16 = 0;
        let mut min_units = i64::MAX;
        let mut max_units = i64::MIN;
        let mut max_progress_idx: usize = 0;

        for (idx, l) in order.legs.iter().enumerate() {
            if !l.is_fully_filled() {
                all_filled = false;
            }
            if l.is_terminal {
                any_terminal = true;
            } else {
                all_terminal = false;
            }
            if l.cum_qty_raw > 0 {
                filled_legs = filled_legs.saturating_add(1);
            }
            let u = l.completed_units();
            if u < min_units {
                min_units = u;
            }
            if u > max_units {
                max_units = u;
            }
            if compare_leg_progress(l, &order.legs[max_progress_idx]) == Ordering::Greater {
                max_progress_idx = idx;
            }
        }

        let any_fill = filled_legs > 0;

        if all_filled {
            order.status = MultiLegStatus::Filled;
            if prev_status != MultiLegStatus::Filled {
                events.push(MultiLegEvent::MultiLegFilled { multi_leg_id: id });
            }
            return Ok(events);
        }

        if all_terminal && !any_fill {
            order.status = MultiLegStatus::Canceled;
            if prev_status != MultiLegStatus::Canceled {
                events.push(MultiLegEvent::MultiLegCanceled { multi_leg_id: id });
            }
            return Ok(events);
        }

        // Check for legged-out condition using exact cross-multiplied ratio progress
        // (avoids floor-division masking imbalances like 1:2 with fills 1 and 3).
        if any_fill && any_terminal {
            let max_leg = order.legs[max_progress_idx];
            let short_legs = order
                .legs
                .iter()
                .filter(|l| l.is_terminal && compare_leg_progress(l, &max_leg) == Ordering::Less)
                .count() as u16;
            if short_legs > 0 {
                let was_legged_out = prev_status == MultiLegStatus::LeggedOut;
                order.status = MultiLegStatus::LeggedOut;
                if !was_legged_out {
                    events.push(MultiLegEvent::LeggedOut {
                        multi_leg_id: id,
                        filled_legs,
                        short_legs,
                    });
                }
                return Ok(events);
            }
        }

        // All legs terminal, partially filled, and ratio-balanced -> terminal PartiallyFilledClosed.
        if all_terminal && any_fill {
            order.status = MultiLegStatus::PartiallyFilledClosed;
            if prev_status != MultiLegStatus::PartiallyFilledClosed {
                events.push(MultiLegEvent::MultiLegPartiallyFilledClosed { multi_leg_id: id });
            }
            return Ok(events);
        }

        if any_fill {
            order.status = MultiLegStatus::PartiallyFilled;
            if !order.is_ratio_balanced() {
                events.push(MultiLegEvent::RatioImbalance {
                    multi_leg_id: id,
                    min_units,
                    max_units,
                });
            }
        } else {
            order.status = MultiLegStatus::Working;
        }

        Ok(events)
    }

    /// Explicitly notifies the tracker that a previously requested cancel for `order_key`
    /// was rejected or failed to send, clearing its `cancel_requested` latch so a subsequent
    /// [`Self::cancel_remaining_legs`] call emits a fresh cancel action with a new `ClOrdId`,
    /// provided the leg has not exceeded `max_cancel_retries`.
    ///
    /// Returns `(retry_allowed, event)`:
    /// - `(true, None)` if the latch was cleared and a retry is allowed;
    /// - `(false, Some(MultiLegEvent::CancelFailed { .. }))` on the call that exhausts retries;
    /// - `(false, None)` otherwise (unknown key, terminal leg, no cancel in flight, or already failed).
    pub fn on_cancel_rejected_with_event(
        &mut self,
        order_key: OrderKey,
    ) -> (bool, Option<MultiLegEvent>) {
        let max_cancel_retries = self.max_cancel_retries;
        let Some(&(id, leg_id)) = self.order_index.get(&order_key) else {
            return (false, None);
        };
        let Some(order) = self.orders.get_mut(&id) else {
            return (false, None);
        };
        let leg = &mut order.legs[usize::from(leg_id.0)];
        if leg.cancel_requested && !leg.is_terminal {
            leg.cancel_pending_observed = false;
            if leg.cancel_retry_count < max_cancel_retries {
                leg.cancel_retry_count = leg.cancel_retry_count.saturating_add(1);
                leg.cancel_requested = false;
                return (true, None);
            }
            if !leg.cancel_failed {
                leg.cancel_failed = true;
                return (
                    false,
                    Some(MultiLegEvent::CancelFailed {
                        multi_leg_id: id,
                        leg_id,
                        order_key,
                        attempts: leg.cancel_retry_count.saturating_add(1),
                    }),
                );
            }
        }
        (false, None)
    }

    /// Explicitly notifies the tracker that a previously requested cancel for `order_key`
    /// was rejected or failed to send, clearing its `cancel_requested` latch so a subsequent
    /// [`Self::cancel_remaining_legs`] call emits a fresh cancel action with a new `ClOrdId`,
    /// provided the leg has not exceeded `max_cancel_retries`.
    ///
    /// Returns `true` if `order_key` was an open tracked leg with `cancel_requested == true`
    /// and remaining retry budget. If retries are exhausted, the resulting
    /// [`MultiLegEvent::CancelFailed`] event is buffered and can be retrieved via
    /// [`Self::drain_pending_events`] (or on the next [`Self::on_order_update`] for this
    /// strategy). Callers that want the event inline should prefer
    /// [`Self::on_cancel_rejected_with_event`].
    pub fn on_cancel_rejected(&mut self, order_key: OrderKey) -> bool {
        let (retry_allowed, event) = self.on_cancel_rejected_with_event(order_key);
        if let Some(ev) = event
            && let Some(&(id, _)) = self.order_index.get(&order_key)
        {
            self.pending_events.entry(id).or_default().push(ev);
        }
        retry_allowed
    }

    /// Drains any buffered [`MultiLegEvent`]s (such as [`MultiLegEvent::CancelFailed`] queued by
    /// [`Self::on_cancel_rejected`]) in deterministic [`MultiLegId`] order.
    #[must_use]
    pub fn drain_pending_events(&mut self) -> Vec<MultiLegEvent> {
        let mut out = Vec::new();
        for (_, evs) in std::mem::take(&mut self.pending_events) {
            out.extend(evs);
        }
        out
    }

    /// Emits deterministic [`MultiLegAction::CancelLeg`] actions for all non-terminal legs
    /// of `id` that have not already been requested to cancel (for example, to unwind remaining
    /// open legs after a `LeggedOut` event or an operator cancel).
    ///
    /// # Errors
    /// Returns [`MultiLegError::UnknownMultiLeg`] or [`MultiLegError::Id`].
    pub fn cancel_remaining_legs(
        &mut self,
        id: MultiLegId,
        ts: Timestamp,
    ) -> Result<Vec<MultiLegAction>, MultiLegError> {
        let to_cancel: Vec<(usize, LegId, OrderKey)> = {
            let order = self
                .orders
                .get(&id)
                .ok_or(MultiLegError::UnknownMultiLeg(id))?;
            order
                .legs
                .iter()
                .enumerate()
                .filter_map(|(idx, leg)| {
                    if !leg.is_terminal && !leg.cancel_requested {
                        Some((idx, leg.leg_id, leg.order_key))
                    } else {
                        None
                    }
                })
                .collect()
        };

        // Build all deterministic cancel ClOrdIds BEFORE mutating any leg state or sequence.
        let prefix = self.id_prefix.as_deref().unwrap_or("MLCXL");
        let mut seq = self.next_cancel_seq;
        let mut req_ids = Vec::with_capacity(to_cancel.len());
        for _ in 0..to_cancel.len() {
            let raw = format!("{prefix}-{}-{seq}", id.0);
            req_ids.push(ClOrdId::try_new(raw.as_bytes())?);
            seq = seq.saturating_add(1);
        }

        self.next_cancel_seq = seq;
        if let Some(order) = self.orders.get_mut(&id) {
            for &(idx, _, _) in &to_cancel {
                order.legs[idx].cancel_requested = true;
                order.legs[idx].cancel_pending_observed = false;
            }
        }

        let mut actions = Vec::with_capacity(to_cancel.len());
        for ((_, leg_id, order_key), req_cl_ord_id) in to_cancel.into_iter().zip(req_ids) {
            actions.push(MultiLegAction::CancelLeg {
                multi_leg_id: id,
                leg_id,
                order_key,
                req_cl_ord_id,
                ts,
            });
        }
        Ok(actions)
    }

    /// Purges a terminal multi-leg strategy (`Filled`, `PartiallyFilledClosed`, `Canceled`,
    /// or `LeggedOut` with all legs terminal) from memory and releases its `OrderKey` bindings.
    ///
    /// # Errors
    /// Returns [`MultiLegError::UnknownMultiLeg`] or [`MultiLegError::NotTerminal`].
    pub fn purge_terminal(&mut self, id: MultiLegId) -> Result<(), MultiLegError> {
        let Some(order) = self.orders.get(&id) else {
            return Err(MultiLegError::UnknownMultiLeg(id));
        };
        if !order.is_terminal() {
            return Err(MultiLegError::NotTerminal(id));
        }
        self.pending_events.remove(&id);
        if let Some(removed) = self.orders.remove(&id) {
            for leg in removed.legs {
                self.order_index.remove(&leg.order_key);
            }
        }
        Ok(())
    }
}

fn validate_multileg_prefix(prefix: &str) -> Result<(), MultiLegError> {
    if prefix.is_empty() {
        return Err(MultiLegError::Id(IdError::EmptyId { field: "id_prefix" }));
    }
    if prefix.len() > MAX_MULTILEG_PREFIX_LEN {
        return Err(MultiLegError::Id(IdError::IdTooLong {
            len: prefix.len(),
            max: MAX_MULTILEG_PREFIX_LEN,
        }));
    }
    Ok(())
}

/// Compares exact executed ratio progress `a.cum_qty / a.ratio` vs `b.cum_qty / b.ratio`
/// after aligning per-leg quantity scales, avoiding integer floor-division distortion.
fn compare_leg_progress(a: &MultiLegLegState, b: &MultiLegLegState) -> Ordering {
    let sa = a.target_qty.scale();
    let sb = b.target_qty.scale();
    let (ca, cb) = match sa.cmp(&sb) {
        Ordering::Equal => (i128::from(a.cum_qty_raw), i128::from(b.cum_qty_raw)),
        Ordering::Greater => (
            i128::from(a.cum_qty_raw),
            i128::from(b.cum_qty_raw).saturating_mul(10_i128.pow(u32::from(sa - sb))),
        ),
        Ordering::Less => (
            i128::from(a.cum_qty_raw).saturating_mul(10_i128.pow(u32::from(sb - sa))),
            i128::from(b.cum_qty_raw),
        ),
    };
    let lhs = ca.saturating_mul(i128::from(b.ratio));
    let rhs = cb.saturating_mul(i128::from(a.ratio));
    lhs.cmp(&rhs)
}
