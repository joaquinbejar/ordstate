//! Domain types for contingent order groups (OCO, OTO, and Bracket / OTOCO).

use ordstate_core::prelude::{
    ClOrdId, ExecInstFlags, InstrumentId, NonZeroQty, OrdType, OrderKey, Price, PriceSpec, Side,
    TimeInForce, Timestamp, UserData,
};

/// Monotonic identifier for a contingent order group.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GroupId(pub u64);

/// Kind of contingent relationship managed by a group.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GroupKind {
    /// **One-Cancels-Other**: two resting sibling orders (`OcoA`, `OcoB`); filling one cancels the other.
    Oco,
    /// **One-Triggers-Other**: an `Entry` order whose fill triggers submission of one `Child` order.
    Oto,
    /// **Bracket (OTOCO)**: an `Entry` order whose fill triggers an OCO pair (`TakeProfit` + `StopLoss`).
    Bracket,
}

/// Lifecycle status of a contingent order group.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GroupStatus {
    /// Entry order is active; child/exit leg(s) are armed and not yet submitted (OTO / Bracket).
    Armed,
    /// OCO pair (or OTO child) is active and being monitored.
    Active,
    /// One OCO leg filled; sibling cancellation has been requested and awaits confirmation.
    CancelingSibling,
    /// Explicit group cancellation was requested; open legs are being canceled.
    CancelingGroup,
    /// Group finished cleanly (filled + sibling canceled, or OTO child completed).
    Completed,
    /// Group ended without execution (e.g., entry rejected/canceled/expired or explicit cancel completed).
    Canceled,
    /// Both OCO legs recorded fills before sibling cancellation could take effect.
    DualFillAnomaly,
}

impl GroupStatus {
    /// Returns `true` if the group is in a terminal state and may be purged.
    #[inline]
    #[must_use]
    pub const fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Completed | Self::Canceled | Self::DualFillAnomaly
        )
    }
}

/// Role of a leg within a contingent group.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LegRole {
    /// First sibling in a standalone OCO pair.
    OcoA,
    /// Second sibling in a standalone OCO pair.
    OcoB,
    /// Entry order in an OTO or Bracket group.
    Entry,
    /// Triggered child order in an OTO group.
    Child,
    /// Take-profit exit leg in a Bracket group.
    TakeProfit,
    /// Stop-loss exit leg in a Bracket group.
    StopLoss,
}

/// Policy controlling when an OCO group requests cancellation of the sibling leg.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum OcoCancelPolicy {
    /// Cancel the sibling as soon as the winning leg receives any fill (`cum_executed > 0`).
    #[default]
    OnFirstFill,
    /// Keep the sibling open until the winning leg is completely filled (`OrdStatus::Filled`).
    OnFullFill,
}

/// Policy controlling when an OTO or Bracket entry order triggers its child leg(s).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TriggerPolicy {
    /// Trigger child leg(s) only once the entry order is completely filled (`OrdStatus::Filled`).
    #[default]
    OnFullFill,
    /// Trigger child leg(s) on the first fill of the entry order (`cum_executed > 0`).
    OnFirstFill,
}

/// Blueprint for a child order held armed until triggered by an OTO or Bracket entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChildOrderSpec {
    /// `ClOrdId` to assign when the child order is submitted.
    pub cl_ord_id: ClOrdId,
    /// Instrument or package identifier.
    pub instrument_id: InstrumentId,
    /// Order side.
    pub side: Side,
    /// Order type (`Limit`, `Stop`, `StopLimit`, `TrailingStop`, etc.).
    pub ord_type: OrdType,
    /// Time in force.
    pub tif: TimeInForce,
    /// Orthogonal execution instructions (`POST_ONLY`, `ALL_OR_NONE`).
    pub exec_inst: ExecInstFlags,
    /// Immutable command price scale (`0..=12`).
    pub term_price_scale: u8,
    /// Immutable command quantity scale (`0..=12`).
    pub term_qty_scale: u8,
    /// Order quantity (`> 0`).
    pub qty: NonZeroQty,
    /// Optional limit price.
    pub limit_px: Option<Price>,
    /// Optional stop price.
    pub stop_px: Option<Price>,
    /// Optional iceberg display quantity.
    pub display_qty: Option<NonZeroQty>,
    /// Optional minimum execution quantity.
    pub min_qty: Option<NonZeroQty>,
    /// Trailing or pegged price specification.
    pub price_spec: PriceSpec,
    /// Optional expiration timestamp.
    pub expire_at: Option<Timestamp>,
    /// Opaque caller metadata.
    pub user_data: UserData,
}

/// Tracked state of one leg inside a [`ContingentGroup`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LegState {
    /// Role of this leg within its group.
    pub role: LegRole,
    /// Bound `OrderKey` once submitted and registered (`None` while still armed/unsubmitted).
    pub order_key: Option<OrderKey>,
    /// Stored child order blueprint (present for armed OTO/Bracket children until triggered).
    pub spec: Option<ChildOrderSpec>,
    /// Whether this leg has observed any fill (`cum_executed > 0`).
    pub has_fill: bool,
    /// Whether this leg reached `OrdStatus::Filled`.
    pub is_filled: bool,
    /// Whether this leg reached a closed non-fill terminal status (`Canceled`, `Rejected`, `Expired`).
    pub is_closed: bool,
    /// Whether a cancel request has already been emitted for this leg by the orchestrator.
    pub cancel_requested: bool,
}

impl LegState {
    /// Creates an active, already-submitted leg bound to `key`.
    #[must_use]
    pub const fn bound(role: LegRole, key: OrderKey) -> Self {
        Self {
            role,
            order_key: Some(key),
            spec: None,
            has_fill: false,
            is_filled: false,
            is_closed: false,
            cancel_requested: false,
        }
    }

    /// Creates an armed, not-yet-submitted child leg holding `spec`.
    #[must_use]
    pub const fn armed(role: LegRole, spec: ChildOrderSpec) -> Self {
        Self {
            role,
            order_key: None,
            spec: Some(spec),
            has_fill: false,
            is_filled: false,
            is_closed: false,
            cancel_requested: false,
        }
    }

    /// Returns `true` if this leg has reached any terminal state (filled or closed).
    #[inline]
    #[must_use]
    pub const fn is_terminal(&self) -> bool {
        self.is_filled || self.is_closed
    }
}

/// Snapshot of a contingent group's configuration and leg states.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContingentGroup {
    /// Unique group identifier.
    pub id: GroupId,
    /// Group kind (`Oco`, `Oto`, `Bracket`).
    pub kind: GroupKind,
    /// Current lifecycle status.
    pub status: GroupStatus,
    /// Policy for canceling the OCO sibling (applies to `Oco` and `Bracket`).
    pub oco_policy: OcoCancelPolicy,
    /// Policy for triggering child leg(s) (applies to `Oto` and `Bracket`).
    pub trigger_policy: TriggerPolicy,
    /// Legs belonging to this group (2 for OCO/OTO, 3 for Bracket).
    pub legs: Vec<LegState>,
}

/// Deterministic action emitted by [`crate::ContingentOrchestrator`] for the host to execute
/// against `ClientRegistry` or `VenueRegistry`.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ContingentAction {
    /// Submit an armed child order into the registry, then bind its allocated `OrderKey`
    /// via [`crate::ContingentOrchestrator::bind_triggered_leg`].
    SubmitOrder {
        /// Owning group.
        group_id: GroupId,
        /// Role of the leg being submitted.
        role: LegRole,
        /// Order blueprint to submit.
        spec: Box<ChildOrderSpec>,
        /// Caller-supplied timestamp carried from the triggering event.
        ts: Timestamp,
    },
    /// Request cancellation of an active leg in the registry.
    CancelOrder {
        /// Owning group.
        group_id: GroupId,
        /// Role of the leg being canceled.
        role: LegRole,
        /// Target order handle in the registry.
        order_key: OrderKey,
        /// Deterministic cancel request `ClOrdId`.
        req_cl_ord_id: ClOrdId,
        /// Caller-supplied timestamp carried from the triggering event.
        ts: Timestamp,
    },
}

/// Deterministic notification/anomaly emitted by [`crate::ContingentOrchestrator`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ContingentEvent {
    /// An OTO or Bracket entry order satisfied its trigger policy and armed child leg(s).
    GroupTriggered {
        /// Triggered group.
        group_id: GroupId,
        /// Entry order key that triggered the group.
        entry_key: OrderKey,
    },
    /// A contingent group reached `GroupStatus::Completed`.
    GroupCompleted {
        /// Completed group.
        group_id: GroupId,
    },
    /// A contingent group reached `GroupStatus::Canceled`.
    GroupCanceled {
        /// Canceled group.
        group_id: GroupId,
    },
    /// Both legs of an OCO pair (standalone or Bracket exits) recorded fills before
    /// sibling cancellation could take effect. The host/risk engine must intervene.
    DualFillAnomaly {
        /// Affected group.
        group_id: GroupId,
        /// First filled OCO leg.
        leg_a: OrderKey,
        /// Second filled OCO leg.
        leg_b: OrderKey,
    },
}

/// Output returned by orchestrator state-update and cancel calls.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StepOutput {
    /// Deterministic actions for the host to execute on the underlying registry.
    pub actions: Vec<ContingentAction>,
    /// Deterministic notifications and anomalies produced by this step.
    pub events: Vec<ContingentEvent>,
}

impl StepOutput {
    /// Returns `true` if no actions and no events were emitted in this step.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.actions.is_empty() && self.events.is_empty()
    }
}
