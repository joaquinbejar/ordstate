//! Domain enumerations with stable `#[repr(u8)]` ABI discriminants and FIX 4.4 byte mappings.
//!
//! Discriminants are append-only and must never be reordered or reused.

/// Order side (FIX tag 54).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Side {
    /// Buy (`FIX '1'`).
    Buy = 0,
    /// Sell (`FIX '2'`).
    Sell = 1,
}

impl Side {
    /// Converts a raw ABI discriminant (`0..=1`).
    #[inline]
    #[must_use]
    pub const fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::Buy),
            1 => Some(Self::Sell),
            _ => None,
        }
    }

    /// Maps to FIX 4.4 tag 54 ASCII byte.
    #[inline]
    #[must_use]
    pub const fn to_fix_byte(self) -> u8 {
        match self {
            Self::Buy => b'1',
            Self::Sell => b'2',
        }
    }

    /// Parses a FIX 4.4 tag 54 ASCII byte.
    #[inline]
    #[must_use]
    pub const fn from_fix_byte(b: u8) -> Option<Self> {
        match b {
            b'1' => Some(Self::Buy),
            b'2' => Some(Self::Sell),
            _ => None,
        }
    }
}

/// Order type (FIX tag 40).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum OrdType {
    /// Market order (`FIX '1'`).
    Market = 0,
    /// Limit order (`FIX '2'`).
    Limit = 1,
    /// Stop order (`FIX '3'`).
    Stop = 2,
    /// Stop-limit order (`FIX '4'`).
    StopLimit = 3,
    /// Trailing stop order (no native FIX 4.4 tag 40 byte; adapter-mapped).
    TrailingStop = 4,
    /// Trailing stop-limit order (no native FIX 4.4 tag 40 byte; adapter-mapped).
    TrailingStopLimit = 5,
    /// Pegged order (`FIX 'P'`).
    Pegged = 6,
}

impl OrdType {
    /// Converts a raw ABI discriminant (`0..=6`).
    #[inline]
    #[must_use]
    pub const fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::Market),
            1 => Some(Self::Limit),
            2 => Some(Self::Stop),
            3 => Some(Self::StopLimit),
            4 => Some(Self::TrailingStop),
            5 => Some(Self::TrailingStopLimit),
            6 => Some(Self::Pegged),
            _ => None,
        }
    }

    /// Maps to FIX 4.4 tag 40 ASCII byte (`None` for trailing types which have no
    /// dedicated FIX 4.4 tag 40 value and are mapped via `ExecInst` / adapter policy).
    #[inline]
    #[must_use]
    pub const fn to_fix_byte(self) -> Option<u8> {
        match self {
            Self::Market => Some(b'1'),
            Self::Limit => Some(b'2'),
            Self::Stop => Some(b'3'),
            Self::StopLimit => Some(b'4'),
            Self::TrailingStop | Self::TrailingStopLimit => None,
            Self::Pegged => Some(b'P'),
        }
    }

    /// Parses a FIX 4.4 tag 40 ASCII byte.
    #[inline]
    #[must_use]
    pub const fn from_fix_byte(b: u8) -> Option<Self> {
        match b {
            b'1' => Some(Self::Market),
            b'2' => Some(Self::Limit),
            b'3' => Some(Self::Stop),
            b'4' => Some(Self::StopLimit),
            b'P' => Some(Self::Pegged),
            _ => None,
        }
    }

    /// Returns `true` if this order type requires `EngineTriggerStop` before fills.
    #[inline]
    #[must_use]
    pub const fn is_stop_like(self) -> bool {
        matches!(
            self,
            Self::Stop | Self::StopLimit | Self::TrailingStop | Self::TrailingStopLimit
        )
    }

    /// Returns `true` if this order type is a trailing stop or trailing stop-limit.
    #[inline]
    #[must_use]
    pub const fn is_trailing(self) -> bool {
        matches!(self, Self::TrailingStop | Self::TrailingStopLimit)
    }
}

/// Time in force (FIX tag 59).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum TimeInForce {
    /// Good for the trading day (`FIX '0'`, requires `expire_at`).
    Day = 0,
    /// Good till cancel (`FIX '1'`).
    Gtc = 1,
    /// Good till date (`FIX '6'`, requires `expire_at`).
    Gtd = 2,
    /// Immediate or cancel (`FIX '3'`).
    Ioc = 3,
    /// Fill or kill (`FIX '4'`).
    Fok = 4,
    /// At the opening auction (`FIX '2'`, `expire_at` optional — effective expiry only).
    AtTheOpen = 5,
    /// At the close auction (`FIX '7'`, `expire_at` optional — effective expiry only).
    AtTheClose = 6,
}

impl TimeInForce {
    /// Converts a raw ABI discriminant (`0..=6`).
    #[inline]
    #[must_use]
    pub const fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::Day),
            1 => Some(Self::Gtc),
            2 => Some(Self::Gtd),
            3 => Some(Self::Ioc),
            4 => Some(Self::Fok),
            5 => Some(Self::AtTheOpen),
            6 => Some(Self::AtTheClose),
            _ => None,
        }
    }

    /// Maps to FIX 4.4 tag 59 ASCII byte.
    #[inline]
    #[must_use]
    pub const fn to_fix_byte(self) -> u8 {
        match self {
            Self::Day => b'0',
            Self::Gtc => b'1',
            Self::Gtd => b'6',
            Self::Ioc => b'3',
            Self::Fok => b'4',
            Self::AtTheOpen => b'2',
            Self::AtTheClose => b'7',
        }
    }

    /// Parses a FIX 4.4 tag 59 ASCII byte.
    #[inline]
    #[must_use]
    pub const fn from_fix_byte(b: u8) -> Option<Self> {
        match b {
            b'0' => Some(Self::Day),
            b'1' => Some(Self::Gtc),
            b'6' => Some(Self::Gtd),
            b'3' => Some(Self::Ioc),
            b'4' => Some(Self::Fok),
            b'2' => Some(Self::AtTheOpen),
            b'7' => Some(Self::AtTheClose),
            _ => None,
        }
    }

    /// Returns `true` if this TIF requires an explicit `expire_at` timestamp.
    #[inline]
    #[must_use]
    pub const fn requires_expire_at(self) -> bool {
        matches!(self, Self::Day | Self::Gtd)
    }

    /// Returns `true` if this TIF targets an opening or closing auction.
    #[inline]
    #[must_use]
    pub const fn is_auction(self) -> bool {
        matches!(self, Self::AtTheOpen | Self::AtTheClose)
    }
}

/// Projected 9-value order status (FIX tag 39).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum OrdStatus {
    /// Pending venue acknowledgement (`FIX 'A'`).
    PendingNew = 0,
    /// Acknowledged and open with zero executed quantity (`FIX '0'`).
    New = 1,
    /// Open with partial execution (`FIX '1'`).
    PartiallyFilled = 2,
    /// Fully filled (`FIX '2'`).
    Filled = 3,
    /// Cancel request in flight (`FIX '6'`).
    PendingCancel = 4,
    /// Canceled (`FIX '4'`).
    Canceled = 5,
    /// Replace request in flight (`FIX 'E'`).
    PendingReplace = 6,
    /// Rejected (`FIX '8'`).
    Rejected = 7,
    /// Expired (`FIX 'C'`).
    Expired = 8,
}

impl OrdStatus {
    /// Converts a raw ABI discriminant (`0..=8`).
    #[inline]
    #[must_use]
    pub const fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::PendingNew),
            1 => Some(Self::New),
            2 => Some(Self::PartiallyFilled),
            3 => Some(Self::Filled),
            4 => Some(Self::PendingCancel),
            5 => Some(Self::Canceled),
            6 => Some(Self::PendingReplace),
            7 => Some(Self::Rejected),
            8 => Some(Self::Expired),
            _ => None,
        }
    }

    /// Maps to FIX 4.4 tag 39 ASCII byte.
    #[inline]
    #[must_use]
    pub const fn to_fix_byte(self) -> u8 {
        match self {
            Self::PendingNew => b'A',
            Self::New => b'0',
            Self::PartiallyFilled => b'1',
            Self::Filled => b'2',
            Self::PendingCancel => b'6',
            Self::Canceled => b'4',
            Self::PendingReplace => b'E',
            Self::Rejected => b'8',
            Self::Expired => b'C',
        }
    }

    /// Parses a FIX 4.4 tag 39 ASCII byte into one of the 9 core statuses.
    #[inline]
    #[must_use]
    pub const fn from_fix_byte(b: u8) -> Option<Self> {
        match b {
            b'A' => Some(Self::PendingNew),
            b'0' => Some(Self::New),
            b'1' => Some(Self::PartiallyFilled),
            b'2' => Some(Self::Filled),
            b'6' => Some(Self::PendingCancel),
            b'4' => Some(Self::Canceled),
            b'E' => Some(Self::PendingReplace),
            b'8' => Some(Self::Rejected),
            b'C' => Some(Self::Expired),
            _ => None,
        }
    }
}

/// Raw FIX 4.4 tag 39 byte reported by a counterparty.
///
/// Accepts the full FIX tag 39 set (including non-core statuses such as
/// `DoneForDay` `'3'`, `Stopped` `'7'`, `Suspended` `'9'`, `Calculated` `'B'`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ReportedStatus(pub u8);

impl ReportedStatus {
    /// Wraps a raw FIX 4.4 tag 39 ASCII byte.
    #[inline]
    #[must_use]
    pub const fn new(fix_byte: u8) -> Self {
        Self(fix_byte)
    }

    /// Returns the raw FIX tag 39 ASCII byte.
    #[inline]
    #[must_use]
    pub const fn fix_byte(self) -> u8 {
        self.0
    }

    /// Maps to a core [`OrdStatus`] if the byte is one of the 9 supported statuses.
    #[inline]
    #[must_use]
    pub const fn to_ord_status(self) -> Option<OrdStatus> {
        OrdStatus::from_fix_byte(self.0)
    }
}

/// Execution report type (FIX tag 150).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ExecType {
    /// New (`FIX '0'`).
    New = 0,
    /// Canceled (`FIX '4'`).
    Canceled = 1,
    /// Replaced (`FIX '5'`).
    Replaced = 2,
    /// Pending cancel (`FIX '6'`).
    PendingCancel = 3,
    /// Rejected (`FIX '8'`).
    Rejected = 4,
    /// Expired (`FIX 'C'`).
    Expired = 5,
    /// Restated (`FIX 'D'`).
    Restated = 6,
    /// Trade (`FIX 'F'`).
    Trade = 7,
    /// Trade correct (`FIX 'G'`).
    TradeCorrect = 8,
    /// Trade cancel / bust (`FIX 'H'`).
    TradeCancel = 9,
    /// Order status (`FIX 'I'`).
    OrderStatus = 10,
}

impl ExecType {
    /// Converts a raw ABI discriminant (`0..=10`).
    #[inline]
    #[must_use]
    pub const fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::New),
            1 => Some(Self::Canceled),
            2 => Some(Self::Replaced),
            3 => Some(Self::PendingCancel),
            4 => Some(Self::Rejected),
            5 => Some(Self::Expired),
            6 => Some(Self::Restated),
            7 => Some(Self::Trade),
            8 => Some(Self::TradeCorrect),
            9 => Some(Self::TradeCancel),
            10 => Some(Self::OrderStatus),
            _ => None,
        }
    }

    /// Maps to FIX 4.4 tag 150 ASCII byte.
    #[inline]
    #[must_use]
    pub const fn to_fix_byte(self) -> u8 {
        match self {
            Self::New => b'0',
            Self::Canceled => b'4',
            Self::Replaced => b'5',
            Self::PendingCancel => b'6',
            Self::Rejected => b'8',
            Self::Expired => b'C',
            Self::Restated => b'D',
            Self::Trade => b'F',
            Self::TradeCorrect => b'G',
            Self::TradeCancel => b'H',
            Self::OrderStatus => b'I',
        }
    }

    /// Parses a FIX 4.4 tag 150 ASCII byte.
    #[inline]
    #[must_use]
    pub const fn from_fix_byte(b: u8) -> Option<Self> {
        match b {
            b'0' => Some(Self::New),
            b'4' => Some(Self::Canceled),
            b'5' => Some(Self::Replaced),
            b'6' => Some(Self::PendingCancel),
            b'8' => Some(Self::Rejected),
            b'C' => Some(Self::Expired),
            b'D' => Some(Self::Restated),
            b'F' => Some(Self::Trade),
            b'G' => Some(Self::TradeCorrect),
            b'H' => Some(Self::TradeCancel),
            b'I' => Some(Self::OrderStatus),
            _ => None,
        }
    }
}

/// Venue acknowledgement component of the orthogonal product state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum AckState {
    /// Order has not yet been acknowledged by the venue.
    Unacknowledged = 0,
    /// Order has been acknowledged by the venue.
    Acknowledged = 1,
}

impl AckState {
    /// Converts a raw ABI discriminant (`0..=1`).
    #[inline]
    #[must_use]
    pub const fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::Unacknowledged),
            1 => Some(Self::Acknowledged),
            _ => None,
        }
    }
}

/// Non-fill closure component of the orthogonal product state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ClosureState {
    /// Order is open (including filled orders, which may still receive busts/corrects).
    Open = 0,
    /// Order was rejected.
    Rejected = 1,
    /// Order was canceled.
    Canceled = 2,
    /// Order expired.
    Expired = 3,
}

impl ClosureState {
    /// Converts a raw ABI discriminant (`0..=3`).
    #[inline]
    #[must_use]
    pub const fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::Open),
            1 => Some(Self::Rejected),
            2 => Some(Self::Canceled),
            3 => Some(Self::Expired),
            _ => None,
        }
    }

    /// Returns `true` if the order is closed (`Rejected`, `Canceled`, or `Expired`).
    #[inline]
    #[must_use]
    pub const fn is_closed(self) -> bool {
        !matches!(self, Self::Open)
    }
}

/// Provenance of a non-fill closure (`None` maps to ABI discriminant `0`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ClosureSource {
    /// Closure was confirmed by an authoritative venue fact.
    VenueFact = 1,
    /// Closure was inferred locally (e.g., `SendFailed` or `OrderNotFound`) and is reversible.
    LocalInference = 2,
}

impl ClosureSource {
    /// Converts an ABI discriminant (`0` -> `Ok(None)`, `1` -> `VenueFact`, `2` -> `LocalInference`).
    #[inline]
    #[must_use]
    pub const fn from_abi_u8(v: u8) -> Option<Option<Self>> {
        match v {
            0 => Some(None),
            1 => Some(Some(Self::VenueFact)),
            2 => Some(Some(Self::LocalInference)),
            _ => None,
        }
    }

    /// Maps an `Option<ClosureSource>` to its ABI `u8` discriminant (`0..=2`).
    #[inline]
    #[must_use]
    pub const fn to_abi_u8(src: Option<Self>) -> u8 {
        match src {
            None => 0,
            Some(Self::VenueFact) => 1,
            Some(Self::LocalInference) => 2,
        }
    }
}

/// Reason a client registry emitted `Effect::QueryOrder`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
#[non_exhaustive]
pub enum QueryReason {
    /// Local timer passed `expire_at` without a venue expiry report.
    ExpiryOverdue = 0,
    /// Reconciliation is required after an uncertain or inconsistent observation.
    ReconciliationRequired = 1,
    /// Transport delivery outcome was ambiguous (`SendAmbiguous`).
    AmbiguousDelivery = 2,
    /// Venue rejected a cancel/replace with `UnknownOrder` on an acknowledged order.
    CancelRejectUnknownOrder = 3,
}

impl QueryReason {
    /// Converts a raw ABI discriminant (`0..=3`).
    #[inline]
    #[must_use]
    pub const fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::ExpiryOverdue),
            1 => Some(Self::ReconciliationRequired),
            2 => Some(Self::AmbiguousDelivery),
            3 => Some(Self::CancelRejectUnknownOrder),
            _ => None,
        }
    }
}

/// Reason a client registry emitted `Anomaly::ReconciliationRequired`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
#[non_exhaustive]
pub enum ReconcileReason {
    /// Post-eviction / post-anchor execution or correction lacked freshness proof.
    EvictedLedgerUnproven = 0,
    /// Correction referenced an unknown execution ID.
    UnknownExecRef = 1,
    /// Correction targeted a pre-anchor entry without `predecessor_proven`.
    UntrustedCorrectionBase = 2,
    /// Duplicate `ExecId` carried a conflicting payload.
    ConflictingExecId = 3,
    /// Conflicting or superseded correction.
    ConflictingCorrection = 4,
    /// Unordered snapshot attempted to regress state or erase cutover.
    UnorderedSnapshotRollback = 5,
    /// `OrderNotFound` could not safely close the order.
    AmbiguousOrderNotFound = 6,
    /// Non-unsolicited `OnReplaced` referenced an unknown request ID.
    UnknownReplaceRequest = 7,
    /// Alias on a fact collided with a different live order.
    AliasCollision = 8,
    /// Fact widening overflowed `i64` or `i128`.
    NumericOverflow = 9,
    /// Transport delivery was ambiguous (`SendAmbiguous`).
    AmbiguousDelivery = 10,
    /// `OnRejectNew` arrived after the order was already acknowledged or closed.
    PostAckReject = 11,
    /// `OnCancelReject(UnknownOrder)` arrived on an open acknowledged order.
    CancelRejectUnknownOrder = 12,
    /// Client alias table was full when binding an incoming alias.
    AliasCapacityExceeded = 13,
    /// Unexpected non-terminal fact arrived on a `VenueFact`-closed order.
    UnexpectedFactOnClosed = 14,
}

impl ReconcileReason {
    /// Converts a raw ABI discriminant (`0..=14`).
    #[inline]
    #[must_use]
    pub const fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::EvictedLedgerUnproven),
            1 => Some(Self::UnknownExecRef),
            2 => Some(Self::UntrustedCorrectionBase),
            3 => Some(Self::ConflictingExecId),
            4 => Some(Self::ConflictingCorrection),
            5 => Some(Self::UnorderedSnapshotRollback),
            6 => Some(Self::AmbiguousOrderNotFound),
            7 => Some(Self::UnknownReplaceRequest),
            8 => Some(Self::AliasCollision),
            9 => Some(Self::NumericOverflow),
            10 => Some(Self::AmbiguousDelivery),
            11 => Some(Self::PostAckReject),
            12 => Some(Self::CancelRejectUnknownOrder),
            13 => Some(Self::AliasCapacityExceeded),
            14 => Some(Self::UnexpectedFactOnClosed),
            _ => None,
        }
    }
}

/// Order reject reason (FIX tag 103).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
#[non_exhaustive]
pub enum OrdRejReason {
    /// Other / unspecified reason.
    Other = 0,
    /// Unknown symbol.
    UnknownSymbol = 1,
    /// Exchange closed.
    ExchangeClosed = 2,
    /// Order exceeds limit.
    OrderExceedsLimit = 3,
    /// Too late to enter.
    TooLateToEnter = 4,
    /// Unknown order.
    UnknownOrder = 5,
    /// Duplicate order (`ClOrdId`).
    DuplicateOrder = 6,
    /// Invalid order parameters.
    InvalidOrderParams = 7,
}

impl OrdRejReason {
    /// Converts a raw ABI discriminant (`0..=7`).
    #[inline]
    #[must_use]
    pub const fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::Other),
            1 => Some(Self::UnknownSymbol),
            2 => Some(Self::ExchangeClosed),
            3 => Some(Self::OrderExceedsLimit),
            4 => Some(Self::TooLateToEnter),
            5 => Some(Self::UnknownOrder),
            6 => Some(Self::DuplicateOrder),
            7 => Some(Self::InvalidOrderParams),
            _ => None,
        }
    }
}

/// Cancel/replace reject reason (FIX tag 102).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
#[non_exhaustive]
pub enum CxlRejReason {
    /// Too late to cancel or replace.
    TooLateToCancel = 0,
    /// Unknown order.
    UnknownOrder = 1,
    /// Broker / exchange option.
    BrokerOption = 2,
    /// Order already in pending cancel or pending replace.
    AlreadyPending = 3,
    /// Duplicate `ClOrdId`.
    DuplicateClOrdId = 4,
    /// Other reason.
    Other = 5,
}

impl CxlRejReason {
    /// Converts a raw ABI discriminant (`0..=5`).
    #[inline]
    #[must_use]
    pub const fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::TooLateToCancel),
            1 => Some(Self::UnknownOrder),
            2 => Some(Self::BrokerOption),
            3 => Some(Self::AlreadyPending),
            4 => Some(Self::DuplicateClOrdId),
            5 => Some(Self::Other),
            _ => None,
        }
    }
}

/// Message type referenced by a cancel reject (FIX tag 434).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum CxlRejResponseTo {
    /// Order Cancel Request (`35=F`, FIX `'1'`).
    Cancel = 0,
    /// Order Cancel/Replace Request (`35=G`, FIX `'2'`).
    CancelReplace = 1,
}

impl CxlRejResponseTo {
    /// Converts a raw ABI discriminant (`0..=1`).
    #[inline]
    #[must_use]
    pub const fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::Cancel),
            1 => Some(Self::CancelReplace),
            _ => None,
        }
    }

    /// Maps to FIX 4.4 tag 434 ASCII byte.
    #[inline]
    #[must_use]
    pub const fn to_fix_byte(self) -> u8 {
        match self {
            Self::Cancel => b'1',
            Self::CancelReplace => b'2',
        }
    }
}

/// Execution restatement reason (FIX tag 378).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
#[non_exhaustive]
pub enum ExecRestatementReason {
    /// Other / unspecified reason.
    Other = 0,
    /// GT corporate action.
    GtCorporateAction = 1,
    /// GT renewal / restatement.
    GtRenewal = 2,
    /// Verbal change.
    VerbalChange = 3,
    /// Repricing of order.
    Repricing = 4,
    /// Broker option.
    BrokerOption = 5,
    /// Partial decline of `OrderQty`.
    PartialDecline = 6,
    /// Trailing stop triggered and activated.
    TriggerActivated = 7,
}

impl ExecRestatementReason {
    /// Converts a raw ABI discriminant (`0..=7`).
    #[inline]
    #[must_use]
    pub const fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::Other),
            1 => Some(Self::GtCorporateAction),
            2 => Some(Self::GtRenewal),
            3 => Some(Self::VerbalChange),
            4 => Some(Self::Repricing),
            5 => Some(Self::BrokerOption),
            6 => Some(Self::PartialDecline),
            7 => Some(Self::TriggerActivated),
            _ => None,
        }
    }
}

/// Local transport rejection reason for `SendFailed`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
#[non_exhaustive]
pub enum LocalRejectReason {
    /// Transport session disconnected before send.
    TransportDisconnected = 0,
    /// Synchronous transport write error.
    SendError = 1,
    /// Local pre-send validation failure.
    LocalValidation = 2,
    /// Other local failure.
    Other = 3,
}

impl LocalRejectReason {
    /// Converts a raw ABI discriminant (`0..=3`).
    #[inline]
    #[must_use]
    pub const fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::TransportDisconnected),
            1 => Some(Self::SendError),
            2 => Some(Self::LocalValidation),
            3 => Some(Self::Other),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_all_enum_discriminants_and_fix_bytes_roundtrip() {
        for v in 0u8..=1 {
            let s = Side::from_u8(v).expect("side");
            assert_eq!(s as u8, v);
            assert_eq!(Side::from_fix_byte(s.to_fix_byte()), Some(s));
        }
        assert_eq!(Side::from_u8(2), None);

        for v in 0u8..=6 {
            let t = OrdType::from_u8(v).expect("ord_type");
            assert_eq!(t as u8, v);
            if let Some(b) = t.to_fix_byte() {
                assert_eq!(OrdType::from_fix_byte(b), Some(t));
            } else {
                assert!(t.is_trailing());
            }
        }
        assert_eq!(OrdType::from_u8(7), None);

        for v in 0u8..=6 {
            let tif = TimeInForce::from_u8(v).expect("tif");
            assert_eq!(tif as u8, v);
            assert_eq!(TimeInForce::from_fix_byte(tif.to_fix_byte()), Some(tif));
        }
        assert_eq!(TimeInForce::from_u8(7), None);

        for v in 0u8..=8 {
            let st = OrdStatus::from_u8(v).expect("ord_status");
            assert_eq!(st as u8, v);
            assert_eq!(OrdStatus::from_fix_byte(st.to_fix_byte()), Some(st));
        }
        assert_eq!(OrdStatus::from_u8(9), None);
        assert_eq!(ReportedStatus::new(b'3').to_ord_status(), None); // DoneForDay
        assert_eq!(
            ReportedStatus::new(b'2').to_ord_status(),
            Some(OrdStatus::Filled)
        );

        for v in 0u8..=10 {
            let et = ExecType::from_u8(v).expect("exec_type");
            assert_eq!(et as u8, v);
            assert_eq!(ExecType::from_fix_byte(et.to_fix_byte()), Some(et));
        }
        assert_eq!(ExecType::from_u8(11), None);

        for v in 0u8..=1 {
            assert_eq!(AckState::from_u8(v).expect("ack") as u8, v);
        }
        assert_eq!(AckState::from_u8(2), None);

        for v in 0u8..=3 {
            assert_eq!(ClosureState::from_u8(v).expect("closure") as u8, v);
        }
        assert_eq!(ClosureState::from_u8(4), None);

        assert_eq!(ClosureSource::from_abi_u8(0), Some(None));
        assert_eq!(
            ClosureSource::from_abi_u8(1),
            Some(Some(ClosureSource::VenueFact))
        );
        assert_eq!(
            ClosureSource::from_abi_u8(2),
            Some(Some(ClosureSource::LocalInference))
        );
        assert_eq!(ClosureSource::from_abi_u8(3), None);
        assert_eq!(ClosureSource::to_abi_u8(None), 0);
        assert_eq!(ClosureSource::to_abi_u8(Some(ClosureSource::VenueFact)), 1);
        assert_eq!(
            ClosureSource::to_abi_u8(Some(ClosureSource::LocalInference)),
            2
        );

        for v in 0u8..=3 {
            assert_eq!(QueryReason::from_u8(v).expect("query") as u8, v);
        }
        for v in 0u8..=14 {
            assert_eq!(ReconcileReason::from_u8(v).expect("reconcile") as u8, v);
        }
        for v in 0u8..=7 {
            assert_eq!(OrdRejReason::from_u8(v).expect("ord_rej") as u8, v);
        }
        for v in 0u8..=5 {
            assert_eq!(CxlRejReason::from_u8(v).expect("cxl_rej") as u8, v);
        }
        for v in 0u8..=1 {
            assert_eq!(CxlRejResponseTo::from_u8(v).expect("resp_to") as u8, v);
        }
        for v in 0u8..=6 {
            assert_eq!(
                ExecRestatementReason::from_u8(v).expect("restatement") as u8,
                v
            );
        }
        for v in 0u8..=3 {
            assert_eq!(LocalRejectReason::from_u8(v).expect("local_rej") as u8, v);
        }
    }
}
