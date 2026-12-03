//! Execution modifiers, trailing/pegged price specifications, tri-state replace updates,
//! and event-scoped order-term snapshots for `ordstate` v0.2.0.

use crate::types::enums::{OrdType, TimeInForce};
use crate::types::fixed::{NonZeroQty, Price, Qty};
use crate::types::time::Timestamp;

/// Maximum valid trailing offset in basis points (`9_999` = `99.99%`).
pub const MAX_TRAIL_BPS: u32 = 9_999;

/// Reference price for [`OrdType::Pegged`] orders.
///
/// In FIX 4.4 conveyed via `ExecInst` (`R`=Primary, `P`=Market, `M`=Midpoint, `L`=Last);
/// in FIX 5.0 mapped via `PegPriceType` (tag 1094).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum PegRefPrice {
    /// Near touch (best bid for Buy, best ask for Sell; FIX 4.4 `ExecInst 'R'`).
    Primary = 0,
    /// Far touch (best ask for Buy, best bid for Sell; FIX 4.4 `ExecInst 'P'`).
    Market = 1,
    /// Midpoint of best bid and best ask (FIX 4.4 `ExecInst 'M'`).
    Midpoint = 2,
    /// Last traded price (FIX 4.4 `ExecInst 'L'`).
    Last = 3,
}

impl PegRefPrice {
    /// Converts a raw ABI discriminant (`0..=3`).
    #[inline]
    #[must_use]
    pub const fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::Primary),
            1 => Some(Self::Market),
            2 => Some(Self::Midpoint),
            3 => Some(Self::Last),
            _ => None,
        }
    }
}

/// Bitflags for orthogonal execution instructions (FIX tag 18 `ExecInst`).
///
/// Unknown bits are rejected on commands and absorbed with `Anomaly::UnknownExecInst`
/// on counterparty facts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct ExecInstFlags(pub u32);

impl ExecInstFlags {
    /// No execution instructions set (`0`).
    pub const NONE: Self = Self(0);
    /// Participate-don't-initiate / post-only (adapter policy: commonly FIX 4.4 `ExecInst '6'`).
    pub const POST_ONLY: u32 = 1 << 0;
    /// All-or-none (FIX 4.4 `ExecInst 'G'`).
    pub const ALL_OR_NONE: u32 = 1 << 1;
    /// Mask of all execution instruction bits recognized in v0.2.
    pub const KNOWN_MASK: u32 = Self::POST_ONLY | Self::ALL_OR_NONE;

    /// Wraps a raw `u32` bitmask.
    #[inline]
    #[must_use]
    pub const fn from_bits(bits: u32) -> Self {
        Self(bits)
    }

    /// Returns the raw `u32` bitmask.
    #[inline]
    #[must_use]
    pub const fn bits(self) -> u32 {
        self.0
    }

    /// Returns `true` if `POST_ONLY` is set.
    #[inline]
    #[must_use]
    pub const fn is_post_only(self) -> bool {
        (self.0 & Self::POST_ONLY) != 0
    }

    /// Returns `true` if `ALL_OR_NONE` is set.
    #[inline]
    #[must_use]
    pub const fn is_all_or_none(self) -> bool {
        (self.0 & Self::ALL_OR_NONE) != 0
    }

    /// Returns `true` if any bit outside [`Self::KNOWN_MASK`] is set.
    #[inline]
    #[must_use]
    pub const fn has_unknown_bits(self) -> bool {
        (self.0 & !Self::KNOWN_MASK) != 0
    }

    /// Returns a copy with `POST_ONLY` enabled.
    #[inline]
    #[must_use]
    pub const fn with_post_only(self) -> Self {
        Self(self.0 | Self::POST_ONLY)
    }

    /// Returns a copy with `ALL_OR_NONE` enabled.
    #[inline]
    #[must_use]
    pub const fn with_all_or_none(self) -> Self {
        Self(self.0 | Self::ALL_OR_NONE)
    }
}

/// Trailing stop offset specification.
///
/// `ordstate` validates and stores the offset verbatim; the external matching
/// engine computes floating stop prices and reports them via `EngineRestate` / `EngineTriggerStop`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TrailOffset {
    /// Strictly positive absolute price offset at `term_price_scale`.
    Absolute(Price),
    /// Percentage offset in basis points (`1..=9_999`, where `100` = `1.00%`).
    Bps(u32),
}

/// Trailing specification for [`OrdType::TrailingStop`] and [`OrdType::TrailingStopLimit`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TrailSpec {
    /// Trailing distance from reference price.
    pub offset: TrailOffset,
    /// Signed limit offset from trigger price at `term_price_scale`.
    /// Required iff `OrdType::TrailingStopLimit`; must be `None` for `OrdType::TrailingStop`.
    pub limit_offset: Option<Price>,
}

/// Peg specification for [`OrdType::Pegged`] orders.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PegSpec {
    /// Reference price benchmark.
    pub ref_price: PegRefPrice,
    /// Optional signed offset from reference price at `term_price_scale`.
    pub offset: Option<Price>,
}

/// Mutually exclusive price specification for trailing or pegged orders.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PriceSpec {
    /// Standard order (`Market`, `Limit`, `Stop`, `StopLimit`).
    #[default]
    None,
    /// Trailing stop specification (`TrailingStop`, `TrailingStopLimit`).
    Trail(TrailSpec),
    /// Peg specification (`Pegged`).
    Peg(PegSpec),
}

/// Explicit tri-state field update used in cancel/replace requests and `OnReplaced`.
///
/// Resolved at commit time (`EngineAcceptReplace`) rather than at staging time so
/// concurrent `EngineRestate` or `EngineTriggerStop` updates are never overwritten.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum FieldUpdate<T> {
    /// Preserve the current live value (in `OnReplaced`: not reported by broker).
    #[default]
    Keep,
    /// Set or overwrite the field with the given value.
    Set(T),
    /// Clear the optional field to `None`.
    Clear,
}

impl<T> FieldUpdate<T> {
    /// Maps `Some(v)` to [`Self::Set`] and `None` to [`Self::Keep`].
    #[inline]
    #[must_use]
    pub fn from_option(opt: Option<T>) -> Self {
        match opt {
            Some(v) => Self::Set(v),
            None => Self::Keep,
        }
    }

    /// Transforms the inner value if [`Self::Set`], preserving [`Self::Keep`] and [`Self::Clear`].
    #[inline]
    #[must_use]
    pub fn map<U>(self, f: impl FnOnce(T) -> U) -> FieldUpdate<U> {
        match self {
            Self::Keep => FieldUpdate::Keep,
            Self::Set(v) => FieldUpdate::Set(f(v)),
            Self::Clear => FieldUpdate::Clear,
        }
    }

    /// Returns `true` if this update is [`Self::Keep`].
    #[inline]
    #[must_use]
    pub const fn is_keep(&self) -> bool {
        matches!(self, Self::Keep)
    }

    /// Applies this update to an `Option<T>`, producing the resulting value.
    #[inline]
    #[must_use]
    pub fn apply_to(self, current: Option<T>) -> Option<T> {
        match self {
            Self::Keep => current,
            Self::Set(v) => Some(v),
            Self::Clear => None,
        }
    }
}

/// Immutable event-scoped order terms attached to `EmitExecReport` and `SendNewOrder`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EventTerms {
    /// Order type.
    pub ord_type: OrdType,
    /// Time in force.
    pub tif: TimeInForce,
    /// Whether a stop or trailing-stop order has triggered.
    pub is_triggered: bool,
    /// Execution instruction flags.
    pub exec_inst: ExecInstFlags,
    /// Active order quantity at the moment of the event.
    pub order_qty: Qty,
    /// Active limit price (or cap/floor for `Pegged`, activated limit for `TrailingStopLimit`).
    pub limit_px: Option<Price>,
    /// Active stop price (initial, restated, or locked at trigger).
    pub stop_px: Option<Price>,
    /// Optional iceberg display quantity (`MaxFloor`).
    pub display_qty: Option<Qty>,
    /// Optional minimum execution quantity (`MinQty`).
    pub min_qty: Option<Qty>,
    /// Trailing or pegged price specification.
    pub price_spec: PriceSpec,
    /// Optional effective order expiration timestamp.
    pub expire_at: Option<Timestamp>,
}

/// Immutable tri-state replace intent attached to `ClientOutput::SendReplaceRequest`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReplaceTerms {
    /// Requested new order quantity.
    pub new_qty: NonZeroQty,
    /// Tri-state update for `limit_px`.
    pub new_limit_px: FieldUpdate<Price>,
    /// Tri-state update for `stop_px`.
    pub new_stop_px: FieldUpdate<Price>,
    /// Tri-state update for `expire_at`.
    pub new_expire_at: FieldUpdate<Timestamp>,
    /// Tri-state update for `display_qty`.
    pub new_display_qty: FieldUpdate<NonZeroQty>,
    /// Tri-state update for `min_qty`.
    pub new_min_qty: FieldUpdate<NonZeroQty>,
    /// Tri-state update for `price_spec`.
    pub new_price_spec: FieldUpdate<PriceSpec>,
}
