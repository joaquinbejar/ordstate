//! Domain types for contingent order groups (OCO, OTO, and Bracket / OTOCO).

use ordstate_core::prelude::{
    ClOrdId, ExecInstFlags, FieldUpdate, InstrumentId, NonZeroQty, OrdType, OrderKey, Price,
    PriceSpec, Qty, Side, TimeInForce, Timestamp, UserData,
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
    /// One protective exit leg of a Bracket group terminated without filling completely
    /// (`Canceled`, `Rejected`, or `Expired`) while the sibling exit leg remains open.
    Degraded,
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
    /// Entry order in an OTO or Bracket group recorded fills and terminated without
    /// submitting protective child leg(s). The host/risk engine must intervene.
    UnprotectedPosition,
}

impl GroupStatus {
    /// Returns `true` if the group is in a terminal state and may be purged.
    #[inline]
    #[must_use]
    pub const fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Completed | Self::Canceled | Self::DualFillAnomaly | Self::UnprotectedPosition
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
    /// Whether `OrderView::has_pending_cancel == true` has been observed for the current
    /// in-flight cancel request on this leg.
    pub cancel_pending_observed: bool,
    /// Number of cancel retries already performed for this leg after cancel rejections.
    pub cancel_retry_count: u32,
    /// Whether cancel retries for this leg have been exhausted and `CancelFailed` was emitted.
    pub cancel_failed: bool,
    /// Latest observed cumulative executed quantity for this leg.
    pub cum_executed: Qty,
    /// Cumulative executed quantity at the time a cancel request was emitted for this leg.
    pub cum_at_cancel_request: Option<Qty>,
    /// Original blueprint quantity for armed/triggered child legs.
    pub blueprint_qty: Option<NonZeroQty>,
    /// Immutable command quantity scale (`0..=12`) for armed/triggered child legs.
    pub term_qty_scale: Option<u8>,
    /// Original blueprint iceberg display quantity for armed/triggered child legs.
    pub blueprint_display_qty: Option<NonZeroQty>,
    /// Original blueprint minimum execution quantity for armed/triggered child legs.
    pub blueprint_min_qty: Option<NonZeroQty>,
    /// Latest observed (or initially submitted) active iceberg display quantity for this leg.
    pub active_display_qty: Option<Qty>,
    /// Latest observed (or initially submitted) active minimum execution quantity for this leg.
    pub active_min_qty: Option<Qty>,
    /// Last submitted or resize-requested quantity for a child leg.
    pub synced_qty: Option<NonZeroQty>,
    /// Latest confirmed active order quantity for a child leg.
    pub confirmed_qty: Option<NonZeroQty>,
    /// Target quantity of the currently in-flight `ResizeOrder` request, if any.
    pub resize_requested_qty: Option<NonZeroQty>,
    /// Whether `OrderView::has_pending_replace == true` has been observed for the current
    /// in-flight resize request on this leg.
    pub resize_pending_observed: bool,
    /// Number of resize retries already performed for this leg after resize rejections.
    pub resize_retry_count: u32,
    /// Whether resize retries for this leg have been exhausted and `ResizeFailed` was emitted.
    pub resize_failed: bool,
    /// Target quantity of the last rejected or failed resize, so changing targets resets the
    /// per-target retry budget and allows a new desired quantity to retry.
    pub last_failed_resize_qty: Option<NonZeroQty>,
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
            cancel_pending_observed: false,
            cancel_retry_count: 0,
            cancel_failed: false,
            cum_executed: Qty::ZERO,
            cum_at_cancel_request: None,
            blueprint_qty: None,
            term_qty_scale: None,
            blueprint_display_qty: None,
            blueprint_min_qty: None,
            active_display_qty: None,
            active_min_qty: None,
            synced_qty: None,
            confirmed_qty: None,
            resize_requested_qty: None,
            resize_pending_observed: false,
            resize_retry_count: 0,
            resize_failed: false,
            last_failed_resize_qty: None,
        }
    }

    /// Creates an armed, not-yet-submitted child leg holding `spec`.
    #[must_use]
    pub const fn armed(role: LegRole, spec: ChildOrderSpec) -> Self {
        let blueprint_qty = Some(spec.qty);
        let term_qty_scale = Some(spec.term_qty_scale);
        let blueprint_display_qty = spec.display_qty;
        let blueprint_min_qty = spec.min_qty;
        Self {
            role,
            order_key: None,
            spec: Some(spec),
            has_fill: false,
            is_filled: false,
            is_closed: false,
            cancel_requested: false,
            cancel_pending_observed: false,
            cancel_retry_count: 0,
            cancel_failed: false,
            cum_executed: Qty::ZERO,
            cum_at_cancel_request: None,
            blueprint_qty,
            term_qty_scale,
            blueprint_display_qty,
            blueprint_min_qty,
            active_display_qty: None,
            active_min_qty: None,
            synced_qty: None,
            confirmed_qty: None,
            resize_requested_qty: None,
            resize_pending_observed: false,
            resize_retry_count: 0,
            resize_failed: false,
            last_failed_resize_qty: None,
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
    /// Entry executed quantity for which an active over-execution `UnprotectedPosition` alert
    /// has already been emitted (prevents duplicate alerts on cancel retries).
    pub over_exec_notified_qty: Option<Qty>,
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
    /// Request resizing an active child order (e.g. after additional entry fills under
    /// [`TriggerPolicy::OnFirstFill`]) so protective exit quantity tracks the entry's
    /// executed quantity up to the original blueprint quantity.
    ResizeOrder {
        /// Owning group.
        group_id: GroupId,
        /// Role of the leg being resized.
        role: LegRole,
        /// Target order handle in the registry.
        order_key: OrderKey,
        /// Deterministic replace request `ClOrdId`.
        req_cl_ord_id: ClOrdId,
        /// Updated target quantity.
        new_qty: NonZeroQty,
        /// Updated iceberg display quantity (`FieldUpdate::Keep` when unchanged,
        /// `FieldUpdate::Set(clamped)` when `new_qty` drops below the active `display_qty` or
        /// rises toward the blueprint's `display_qty`).
        new_display_qty: FieldUpdate<NonZeroQty>,
        /// Updated minimum execution quantity (`FieldUpdate::Keep` when unchanged,
        /// `FieldUpdate::Set(clamped)` when `new_qty` drops below the active `min_qty` or
        /// rises toward the blueprint's `min_qty`).
        new_min_qty: FieldUpdate<NonZeroQty>,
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
    ///
    /// May be emitted again if a still-working OCO leg records additional executions while
    /// post-anomaly cancellation cleanup is in flight (#160).
    DualFillAnomaly {
        /// Affected group.
        group_id: GroupId,
        /// First filled OCO leg.
        leg_a: OrderKey,
        /// Second filled OCO leg.
        leg_b: OrderKey,
    },
    /// An OTO or Bracket entry recorded fills and terminated without submitting protective
    /// child leg(s). The host/risk engine must manage the resulting open position.
    UnprotectedPosition {
        /// Affected group.
        group_id: GroupId,
        /// Entry order key that recorded fills.
        entry_key: OrderKey,
        /// Cumulative executed quantity on the entry order.
        executed_qty: Qty,
    },
    /// A previously requested cancel on an open leg is no longer in flight (rejected or
    /// failed to send); the orchestrator cleared the cancel latch and re-emitted a cancel.
    CancelRejected {
        /// Affected group.
        group_id: GroupId,
        /// Role of the leg whose cancel was rejected.
        role: LegRole,
        /// Order key of the leg whose cancel was rejected.
        order_key: OrderKey,
    },
    /// Cancel retries for an open leg reached the configured maximum (`max_cancel_retries`)
    /// without terminating the leg. No further automatic cancel requests will be emitted;
    /// the host/risk engine must intervene by canceling or closing the leg directly (and for
    /// a group in [`GroupStatus::DualFillAnomaly`], [`crate::ContingentOrchestrator::purge_terminal_group`]
    /// will continue returning `GroupNotTerminal` until every bound leg is closed).
    CancelFailed {
        /// Affected group.
        group_id: GroupId,
        /// Role of the leg whose cancel failed.
        role: LegRole,
        /// Order key of the leg whose cancel failed.
        order_key: OrderKey,
        /// Total cancel attempts emitted (initial attempt plus retries).
        attempts: u32,
    },
    /// A protective exit leg of a Bracket group terminated without filling completely while the
    /// sibling exit leg remains open (group transitioned to [`GroupStatus::Degraded`]).
    ProtectiveLegClosed {
        /// Affected group.
        group_id: GroupId,
        /// Role of the protective leg that closed without a full fill.
        role: LegRole,
        /// Order key of the closed protective leg.
        order_key: OrderKey,
    },
    /// A stop order belonging to a contingent group was crossed by market price, but its
    /// execution was deferred (for example due to execution-ledger capacity limits) and the
    /// stop remains pending. The host/risk engine must intervene.
    StopTriggerDeferred {
        /// Affected group.
        group_id: GroupId,
        /// Role of the deferred stop leg.
        role: LegRole,
        /// Order key of the deferred stop order.
        order_key: OrderKey,
    },
    /// A previously requested resize on an open child leg was rejected or failed to apply;
    /// the orchestrator invalidated the optimistic quantity and re-emitted a bounded retry
    /// [`ContingentAction::ResizeOrder`].
    ResizeRejected {
        /// Affected group.
        group_id: GroupId,
        /// Role of the leg whose resize was rejected.
        role: LegRole,
        /// Order key of the leg whose resize was rejected.
        order_key: OrderKey,
        /// Target quantity requested by the rejected resize.
        requested_qty: NonZeroQty,
        /// Confirmed active quantity remaining on the leg.
        active_qty: Qty,
    },
    /// Resize retries for an open child leg reached the configured maximum
    /// (`max_cancel_retries`) without taking effect. No further automatic resize requests
    /// will be emitted for this target quantity; the host/risk engine must intervene.
    ResizeFailed {
        /// Affected group.
        group_id: GroupId,
        /// Role of the leg whose resize failed.
        role: LegRole,
        /// Order key of the leg whose resize failed.
        order_key: OrderKey,
        /// Target quantity that failed to apply.
        requested_qty: NonZeroQty,
        /// Confirmed active quantity remaining on the leg.
        active_qty: Qty,
        /// Total resize attempts emitted (initial attempt plus retries).
        attempts: u32,
    },
}

/// Default maximum number of automatic cancel retries per leg after cancel rejections.
pub const DEFAULT_MAX_CANCEL_RETRIES: u32 = 3;

/// Maximum byte length allowed for [`OrchestratorConfig::id_prefix`].
///
/// Guarantees that `{prefix}-cxl-g{u64}-{u64}` and `{prefix}-rpl-g{u64}-{u64}` (at most
/// `prefix.len() + 47` bytes) always fit within `ordstate_core`'s 64-byte `ClOrdId` limit.
pub const MAX_ORCHESTRATOR_PREFIX_LEN: usize = 17;

/// Configuration and persistable counter state for [`crate::ContingentOrchestrator`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrchestratorConfig {
    /// Prefix used when formatting deterministic cancel/replace `ClOrdId`s (default: `"cxl"`).
    /// Must be non-empty and at most [`MAX_ORCHESTRATOR_PREFIX_LEN`] bytes.
    pub id_prefix: String,
    /// Next `GroupId` sequence number to allocate (`Some(v)` clamped to `>= 1`, `None` when
    /// exhausted; default: `Some(1)`).
    pub next_group_id: Option<u64>,
    /// Next cancel/replace request sequence number to allocate (`Some(v)` clamped to `>= 1`,
    /// `None` when exhausted; default: `Some(1)`).
    pub next_cancel_seq: Option<u64>,
    /// Maximum number of automatic cancel retries per leg after cancel rejections (default: `3`).
    pub max_cancel_retries: u32,
}

impl Default for OrchestratorConfig {
    fn default() -> Self {
        Self {
            id_prefix: String::from("cxl"),
            next_group_id: Some(1),
            next_cancel_seq: Some(1),
            max_cancel_retries: DEFAULT_MAX_CANCEL_RETRIES,
        }
    }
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
