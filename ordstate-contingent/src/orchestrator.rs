//! Deterministic contingent order orchestrator (`ContingentOrchestrator`).

use std::collections::BTreeMap;

use ordstate_core::prelude::{
    ClOrdId, IdError, NonZeroQty, OrdStatus, OrderKey, OrderView, Qty, Timestamp,
};

use crate::error::ContingentError;
use crate::types::{
    ChildOrderSpec, ContingentAction, ContingentEvent, ContingentGroup, DEFAULT_MAX_CANCEL_RETRIES,
    GroupId, GroupKind, GroupStatus, LegRole, LegState, MAX_ORCHESTRATOR_PREFIX_LEN,
    OcoCancelPolicy, OrchestratorConfig, StepOutput, TriggerPolicy,
};

/// Pure, deterministic orchestrator for **OCO**, **OTO**, and **Bracket (OTOCO)** groups.
///
/// Uses `BTreeMap` internally so iteration and action ordering are 100% deterministic.
/// Performs no I/O, reads no wall clocks, and works identically with both
/// [`ordstate_core::ClientRegistry`] and [`ordstate_core::VenueRegistry`].
#[derive(Debug, Clone)]
pub struct ContingentOrchestrator {
    id_prefix: Option<String>,
    next_group_id: u64,
    next_cancel_seq: u64,
    max_cancel_retries: u32,
    groups: BTreeMap<GroupId, ContingentGroup>,
    order_to_group: BTreeMap<OrderKey, (GroupId, LegRole)>,
}

impl Default for ContingentOrchestrator {
    fn default() -> Self {
        Self::new()
    }
}

impl ContingentOrchestrator {
    /// Creates an empty [`ContingentOrchestrator`] with default prefix `"cxl"` and counters
    /// starting at `1`.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            id_prefix: None,
            next_group_id: 1,
            next_cancel_seq: 1,
            max_cancel_retries: DEFAULT_MAX_CANCEL_RETRIES,
            groups: BTreeMap::new(),
            order_to_group: BTreeMap::new(),
        }
    }

    /// Creates an empty [`ContingentOrchestrator`] with a custom `ClOrdId` prefix to prevent
    /// cancel/replace ID collisions across multiple instances on the same registry or session.
    ///
    /// # Errors
    /// Returns [`ContingentError::Id`] if `prefix` is empty or exceeds
    /// [`MAX_ORCHESTRATOR_PREFIX_LEN`] bytes (leaving room for `-rpl-g{u64}-{u64}`).
    pub fn with_id_prefix(prefix: impl Into<String>) -> Result<Self, ContingentError> {
        let prefix = prefix.into();
        validate_orchestrator_prefix(&prefix)?;
        Ok(Self {
            id_prefix: Some(prefix),
            next_group_id: 1,
            next_cancel_seq: 1,
            max_cancel_retries: DEFAULT_MAX_CANCEL_RETRIES,
            groups: BTreeMap::new(),
            order_to_group: BTreeMap::new(),
        })
    }

    /// Creates an empty [`ContingentOrchestrator`] from a persisted [`OrchestratorConfig`],
    /// restoring its prefix and monotonic sequence counters after a restart.
    ///
    /// # Errors
    /// Returns [`ContingentError::Id`] if `config.id_prefix` is empty or exceeds
    /// [`MAX_ORCHESTRATOR_PREFIX_LEN`] bytes (leaving room for `-rpl-g{u64}-{u64}`).
    pub fn with_config(config: OrchestratorConfig) -> Result<Self, ContingentError> {
        validate_orchestrator_prefix(&config.id_prefix)?;
        Ok(Self {
            id_prefix: Some(config.id_prefix),
            next_group_id: config.next_group_id.max(1),
            next_cancel_seq: config.next_cancel_seq.max(1),
            max_cancel_retries: config.max_cancel_retries,
            groups: BTreeMap::new(),
            order_to_group: BTreeMap::new(),
        })
    }

    /// Exports the current prefix and sequence counters for persistence across restarts.
    #[must_use]
    pub fn config(&self) -> OrchestratorConfig {
        OrchestratorConfig {
            id_prefix: self
                .id_prefix
                .clone()
                .unwrap_or_else(|| String::from("cxl")),
            next_group_id: self.next_group_id,
            next_cancel_seq: self.next_cancel_seq,
            max_cancel_retries: self.max_cancel_retries,
        }
    }

    /// Returns the number of tracked groups (including unpurged terminal groups).
    #[inline]
    #[must_use]
    pub fn len(&self) -> usize {
        self.groups.len()
    }

    /// Returns `true` if no groups are tracked.
    #[inline]
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }

    /// Returns the number of non-terminal groups.
    #[must_use]
    pub fn active_group_count(&self) -> usize {
        self.groups
            .values()
            .filter(|g| !g.status.is_terminal())
            .count()
    }

    /// Looks up a group by [`GroupId`].
    #[inline]
    #[must_use]
    pub fn get_group(&self, id: GroupId) -> Option<&ContingentGroup> {
        self.groups.get(&id)
    }

    /// Returns the `(GroupId, LegRole)` owning `order_key`, if any.
    #[inline]
    #[must_use]
    pub fn group_for_order(&self, order_key: OrderKey) -> Option<(GroupId, LegRole)> {
        self.order_to_group.get(&order_key).copied()
    }

    /// Registers a **One-Cancels-Other (OCO)** group over two already-submitted sibling orders.
    ///
    /// # Errors
    /// Returns [`ContingentError::DuplicateLegKey`] if `leg_a == leg_b`, or
    /// [`ContingentError::OrderAlreadyBound`] if either key is already owned by another group.
    pub fn register_oco(
        &mut self,
        leg_a: OrderKey,
        leg_b: OrderKey,
        oco_policy: OcoCancelPolicy,
    ) -> Result<GroupId, ContingentError> {
        if leg_a == leg_b {
            return Err(ContingentError::DuplicateLegKey(leg_a));
        }
        self.ensure_unbound(leg_a)?;
        self.ensure_unbound(leg_b)?;

        let id = self.alloc_group_id();
        let group = ContingentGroup {
            id,
            kind: GroupKind::Oco,
            status: GroupStatus::Active,
            oco_policy,
            trigger_policy: TriggerPolicy::OnFullFill,
            legs: vec![
                LegState::bound(LegRole::OcoA, leg_a),
                LegState::bound(LegRole::OcoB, leg_b),
            ],
        };
        self.groups.insert(id, group);
        self.order_to_group.insert(leg_a, (id, LegRole::OcoA));
        self.order_to_group.insert(leg_b, (id, LegRole::OcoB));
        Ok(id)
    }

    /// Registers a **One-Triggers-Other (OTO)** group with an already-submitted `entry_key`
    /// and an armed `child_spec` blueprint.
    ///
    /// # Errors
    /// Returns [`ContingentError::OrderAlreadyBound`] if `entry_key` is already bound.
    pub fn register_oto(
        &mut self,
        entry_key: OrderKey,
        child_spec: ChildOrderSpec,
        trigger_policy: TriggerPolicy,
    ) -> Result<GroupId, ContingentError> {
        self.ensure_unbound(entry_key)?;

        let id = self.alloc_group_id();
        let group = ContingentGroup {
            id,
            kind: GroupKind::Oto,
            status: GroupStatus::Armed,
            oco_policy: OcoCancelPolicy::OnFirstFill,
            trigger_policy,
            legs: vec![
                LegState::bound(LegRole::Entry, entry_key),
                LegState::armed(LegRole::Child, child_spec),
            ],
        };
        self.groups.insert(id, group);
        self.order_to_group.insert(entry_key, (id, LegRole::Entry));
        Ok(id)
    }

    /// Registers a **Bracket (OTOCO)** group with an already-submitted `entry_key` and two
    /// armed exit blueprints (`take_profit` and `stop_loss`) linked as an OCO pair once triggered.
    ///
    /// # Errors
    /// Returns [`ContingentError::OrderAlreadyBound`] if `entry_key` is already bound.
    pub fn register_bracket(
        &mut self,
        entry_key: OrderKey,
        take_profit: ChildOrderSpec,
        stop_loss: ChildOrderSpec,
        trigger_policy: TriggerPolicy,
        oco_policy: OcoCancelPolicy,
    ) -> Result<GroupId, ContingentError> {
        self.ensure_unbound(entry_key)?;

        let id = self.alloc_group_id();
        let group = ContingentGroup {
            id,
            kind: GroupKind::Bracket,
            status: GroupStatus::Armed,
            oco_policy,
            trigger_policy,
            legs: vec![
                LegState::bound(LegRole::Entry, entry_key),
                LegState::armed(LegRole::TakeProfit, take_profit),
                LegState::armed(LegRole::StopLoss, stop_loss),
            ],
        };
        self.groups.insert(id, group);
        self.order_to_group.insert(entry_key, (id, LegRole::Entry));
        Ok(id)
    }

    /// Binds the [`OrderKey`] allocated by the host registry after executing a
    /// [`ContingentAction::SubmitOrder`] action.
    ///
    /// # Errors
    /// Returns [`ContingentError::UnknownGroup`], [`ContingentError::OrderAlreadyBound`], or
    /// [`ContingentError::InvalidLegBinding`].
    pub fn bind_triggered_leg(
        &mut self,
        group_id: GroupId,
        role: LegRole,
        order_key: OrderKey,
    ) -> Result<(), ContingentError> {
        self.ensure_unbound(order_key)?;
        let group = self
            .groups
            .get_mut(&group_id)
            .ok_or(ContingentError::UnknownGroup(group_id))?;
        if group.status == GroupStatus::CancelingGroup || group.status.is_terminal() {
            return Err(ContingentError::InvalidLegBinding { group_id, role });
        }
        let leg = group
            .legs
            .iter_mut()
            .find(|l| l.role == role)
            .ok_or(ContingentError::InvalidLegBinding { group_id, role })?;
        if leg.order_key.is_some() || leg.is_terminal() {
            return Err(ContingentError::InvalidLegBinding { group_id, role });
        }
        leg.order_key = Some(order_key);
        leg.spec = None;
        self.order_to_group.insert(order_key, (group_id, role));
        Ok(())
    }

    /// Processes an updated [`OrderView`] for `order_key` and returns any deterministic
    /// actions and events produced by the group.
    ///
    /// If `order_key` does not belong to any contingent group, returns an empty [`StepOutput`].
    ///
    /// Automatic cancel-rejection detection via `on_order_update` observes transitions where
    /// `view.has_pending_cancel` is first seen as `true` and later clears to `false` while the
    /// leg remains open. Hosts that only feed views on venue reports (without feeding the
    /// intermediate `PendingCancel` view after sending a cancel) must call
    /// [`Self::on_cancel_rejected`] explicitly when a cancel is rejected or fails to send.
    ///
    /// # Errors
    /// Returns [`ContingentError::Id`] if a deterministic cancel `ClOrdId` cannot be formatted.
    pub fn on_order_update(
        &mut self,
        order_key: OrderKey,
        view: &OrderView,
        ts: Timestamp,
    ) -> Result<StepOutput, ContingentError> {
        let mut out = StepOutput::default();
        let Some(&(group_id, role)) = self.order_to_group.get(&order_key) else {
            return Ok(out);
        };

        let max_cancel_retries = self.max_cancel_retries;
        let Some(group) = self.groups.get_mut(&group_id) else {
            return Ok(out);
        };
        if group.status.is_terminal() {
            return Ok(out);
        }

        // Update tracked leg state from the authoritative OrderView.
        if let Some(leg) = group.legs.iter_mut().find(|l| l.role == role) {
            leg.cum_executed = view.cum_executed;
            leg.has_fill = view.cum_executed.mantissa() > 0
                || view.cum_accounted.mantissa() > 0
                || matches!(view.ord_status, OrdStatus::Filled);
            match view.ord_status {
                OrdStatus::Filled => {
                    leg.is_filled = true;
                    leg.is_closed = false;
                }
                OrdStatus::Canceled | OrdStatus::Rejected | OrdStatus::Expired => {
                    leg.is_filled = false;
                    leg.is_closed = true;
                }
                OrdStatus::PendingNew
                | OrdStatus::New
                | OrdStatus::PartiallyFilled
                | OrdStatus::PendingCancel
                | OrdStatus::PendingReplace => {
                    leg.is_filled = false;
                    leg.is_closed = false;
                }
            }
            // Clear the cancel latch only after a pending cancel has actually been observed
            // in flight for this request and has then disappeared (e.g. CancelReject or
            // SendFailed), even if a partial fill coalesced into the same update, and respect
            // the configured retry cap.
            if leg.cancel_requested && !leg.is_terminal() {
                if view.has_pending_cancel {
                    leg.cancel_pending_observed = true;
                } else if leg.cancel_pending_observed {
                    leg.cancel_pending_observed = false;
                    if leg.cancel_retry_count < max_cancel_retries {
                        leg.cancel_retry_count = leg.cancel_retry_count.saturating_add(1);
                        leg.cancel_requested = false;
                        out.events.push(ContingentEvent::CancelRejected {
                            group_id,
                            role,
                            order_key,
                        });
                    } else if !leg.cancel_failed {
                        leg.cancel_failed = true;
                        out.events.push(ContingentEvent::CancelFailed {
                            group_id,
                            role,
                            order_key,
                            attempts: leg.cancel_retry_count.saturating_add(1),
                        });
                    }
                }
            }
        }

        let kind = group.kind;
        match kind {
            GroupKind::Oco => {
                self.advance_oco(group_id, LegRole::OcoA, LegRole::OcoB, ts, &mut out)?;
            }
            GroupKind::Oto => {
                self.advance_oto(group_id, ts, &mut out)?;
            }
            GroupKind::Bracket => {
                self.advance_bracket(group_id, ts, &mut out)?;
            }
        }

        Ok(out)
    }

    /// Explicitly notifies the orchestrator that a previously requested cancel for `order_key`
    /// was rejected or failed to send, clearing its cancel latch and re-emitting a fresh
    /// [`ContingentAction::CancelOrder`] with a new `ClOrdId` if the leg is still open.
    ///
    /// # Errors
    /// Returns [`ContingentError::Id`] if a deterministic cancel `ClOrdId` cannot be formatted.
    pub fn on_cancel_rejected(
        &mut self,
        order_key: OrderKey,
        ts: Timestamp,
    ) -> Result<StepOutput, ContingentError> {
        let mut out = StepOutput::default();
        let Some(&(group_id, role)) = self.order_to_group.get(&order_key) else {
            return Ok(out);
        };
        let max_cancel_retries = self.max_cancel_retries;
        let Some(group) = self.groups.get_mut(&group_id) else {
            return Ok(out);
        };
        if group.status.is_terminal() {
            return Ok(out);
        }

        let mut cleared = false;
        if let Some(leg) = group.legs.iter_mut().find(|l| l.role == role)
            && leg.cancel_requested
            && !leg.is_terminal()
        {
            leg.cancel_pending_observed = false;
            if leg.cancel_retry_count < max_cancel_retries {
                leg.cancel_retry_count = leg.cancel_retry_count.saturating_add(1);
                leg.cancel_requested = false;
                cleared = true;
                out.events.push(ContingentEvent::CancelRejected {
                    group_id,
                    role,
                    order_key,
                });
            } else if !leg.cancel_failed {
                leg.cancel_failed = true;
                out.events.push(ContingentEvent::CancelFailed {
                    group_id,
                    role,
                    order_key,
                    attempts: leg.cancel_retry_count.saturating_add(1),
                });
            }
        }
        if !cleared {
            return Ok(out);
        }

        let kind = group.kind;
        match kind {
            GroupKind::Oco => {
                self.advance_oco(group_id, LegRole::OcoA, LegRole::OcoB, ts, &mut out)?;
            }
            GroupKind::Oto => {
                self.advance_oto(group_id, ts, &mut out)?;
            }
            GroupKind::Bracket => {
                self.advance_bracket(group_id, ts, &mut out)?;
            }
        }

        Ok(out)
    }

    /// Requests cancellation of an entire contingent group, disarming any unsubmitted child
    /// orders and emitting [`ContingentAction::CancelOrder`] for every active non-terminal leg.
    ///
    /// # Errors
    /// Returns [`ContingentError::UnknownGroup`] or [`ContingentError::Id`].
    pub fn cancel_group(
        &mut self,
        group_id: GroupId,
        ts: Timestamp,
    ) -> Result<StepOutput, ContingentError> {
        let mut out = StepOutput::default();
        let to_cancel: Vec<(usize, LegRole, OrderKey)> = {
            let group = self
                .groups
                .get(&group_id)
                .ok_or(ContingentError::UnknownGroup(group_id))?;
            if group.status.is_terminal() {
                return Ok(out);
            }
            group
                .legs
                .iter()
                .enumerate()
                .filter_map(|(idx, leg)| {
                    if !leg.is_terminal()
                        && !leg.cancel_requested
                        && let Some(key) = leg.order_key
                    {
                        Some((idx, leg.role, key))
                    } else {
                        None
                    }
                })
                .collect()
        };

        // Build all deterministic cancel ClOrdIds BEFORE mutating any group or leg state.
        let req_ids = self.alloc_cancel_cl_ord_ids(group_id, to_cancel.len())?;

        let group = self
            .groups
            .get_mut(&group_id)
            .ok_or(ContingentError::UnknownGroup(group_id))?;

        for leg in &mut group.legs {
            if leg.order_key.is_none() {
                leg.spec = None;
                leg.is_closed = true;
            }
        }
        for &(idx, _, _) in &to_cancel {
            let leg = &mut group.legs[idx];
            leg.cancel_requested = true;
            leg.cancel_pending_observed = false;
            if leg.cum_at_cancel_request.is_none() {
                leg.cum_at_cancel_request = Some(leg.cum_executed);
            }
        }

        if to_cancel.is_empty() && group.legs.iter().all(LegState::is_terminal) {
            let unprotected_entry = match group.kind {
                GroupKind::Oco => None,
                GroupKind::Oto => {
                    let entry = group.legs[0];
                    let child = group.legs[1];
                    if entry.has_fill && child.order_key.is_none() {
                        entry.order_key.map(|k| (k, entry.cum_executed))
                    } else {
                        None
                    }
                }
                GroupKind::Bracket => {
                    let entry = group.legs[0];
                    let tp = group.legs[1];
                    let sl = group.legs[2];
                    if entry.has_fill
                        && (tp.order_key.is_none() || sl.order_key.is_none())
                        && !tp.has_fill
                        && !sl.has_fill
                    {
                        entry.order_key.map(|k| (k, entry.cum_executed))
                    } else {
                        None
                    }
                }
            };
            if let Some((entry_key, executed_qty)) = unprotected_entry {
                group.status = GroupStatus::UnprotectedPosition;
                out.events.push(ContingentEvent::UnprotectedPosition {
                    group_id,
                    entry_key,
                    executed_qty,
                });
            } else {
                group.status = GroupStatus::Canceled;
                out.events.push(ContingentEvent::GroupCanceled { group_id });
            }
            return Ok(out);
        }

        group.status = GroupStatus::CancelingGroup;
        for ((_, role, order_key), req_cl_ord_id) in to_cancel.into_iter().zip(req_ids) {
            out.actions.push(ContingentAction::CancelOrder {
                group_id,
                role,
                order_key,
                req_cl_ord_id,
                ts,
            });
        }

        Ok(out)
    }

    /// Purges a terminal group and releases all its order-key bindings.
    ///
    /// # Errors
    /// Returns [`ContingentError::UnknownGroup`] or [`ContingentError::GroupNotTerminal`].
    pub fn purge_terminal_group(&mut self, group_id: GroupId) -> Result<(), ContingentError> {
        let Some(group) = self.groups.get(&group_id) else {
            return Err(ContingentError::UnknownGroup(group_id));
        };
        if !group.status.is_terminal() {
            return Err(ContingentError::GroupNotTerminal(group_id));
        }
        if let Some(removed) = self.groups.remove(&group_id) {
            for leg in removed.legs {
                if let Some(key) = leg.order_key {
                    self.order_to_group.remove(&key);
                }
            }
        }
        Ok(())
    }

    fn alloc_group_id(&mut self) -> GroupId {
        let id = GroupId(self.next_group_id);
        self.next_group_id = self.next_group_id.saturating_add(1);
        id
    }

    fn alloc_cancel_cl_ord_ids(
        &mut self,
        group_id: GroupId,
        count: usize,
    ) -> Result<Vec<ClOrdId>, ContingentError> {
        let prefix = self.id_prefix.as_deref().unwrap_or("cxl");
        let mut seq = self.next_cancel_seq;
        let mut ids = Vec::with_capacity(count);
        for _ in 0..count {
            let s = format!("{prefix}-g{}-{seq}", group_id.0);
            ids.push(ClOrdId::try_new(s.as_bytes())?);
            seq = seq.saturating_add(1);
        }
        self.next_cancel_seq = seq;
        Ok(ids)
    }

    fn alloc_replace_cl_ord_ids(
        &mut self,
        group_id: GroupId,
        count: usize,
    ) -> Result<Vec<ClOrdId>, ContingentError> {
        let prefix = self.id_prefix.as_deref().unwrap_or("cxl");
        let mut seq = self.next_cancel_seq;
        let mut ids = Vec::with_capacity(count);
        for _ in 0..count {
            let s = format!("{prefix}-rpl-g{}-{seq}", group_id.0);
            ids.push(ClOrdId::try_new(s.as_bytes())?);
            seq = seq.saturating_add(1);
        }
        self.next_cancel_seq = seq;
        Ok(ids)
    }

    fn next_cancel_cl_ord_id(&mut self, group_id: GroupId) -> Result<ClOrdId, ContingentError> {
        let prefix = self.id_prefix.as_deref().unwrap_or("cxl");
        let seq = self.next_cancel_seq;
        let s = format!("{prefix}-g{}-{seq}", group_id.0);
        let id = ClOrdId::try_new(s.as_bytes())?;
        self.next_cancel_seq = seq.saturating_add(1);
        Ok(id)
    }

    fn next_replace_cl_ord_id(&mut self, group_id: GroupId) -> Result<ClOrdId, ContingentError> {
        let prefix = self.id_prefix.as_deref().unwrap_or("cxl");
        let seq = self.next_cancel_seq;
        let s = format!("{prefix}-rpl-g{}-{seq}", group_id.0);
        let id = ClOrdId::try_new(s.as_bytes())?;
        self.next_cancel_seq = seq.saturating_add(1);
        Ok(id)
    }

    fn reemit_group_cancels(
        &mut self,
        group_id: GroupId,
        ts: Timestamp,
        out: &mut StepOutput,
    ) -> Result<(), ContingentError> {
        let to_cancel: Vec<(usize, LegRole, OrderKey)> = match self.groups.get(&group_id) {
            Some(group) => group
                .legs
                .iter()
                .enumerate()
                .filter_map(|(idx, leg)| {
                    if !leg.is_terminal()
                        && !leg.cancel_requested
                        && let Some(key) = leg.order_key
                    {
                        Some((idx, leg.role, key))
                    } else {
                        None
                    }
                })
                .collect(),
            None => return Ok(()),
        };
        if to_cancel.is_empty() {
            return Ok(());
        }
        let req_ids = self.alloc_cancel_cl_ord_ids(group_id, to_cancel.len())?;
        if let Some(group) = self.groups.get_mut(&group_id) {
            for &(idx, _, _) in &to_cancel {
                let leg = &mut group.legs[idx];
                leg.cancel_requested = true;
                leg.cancel_pending_observed = false;
                if leg.cum_at_cancel_request.is_none() {
                    leg.cum_at_cancel_request = Some(leg.cum_executed);
                }
            }
        }
        for ((_, role, order_key), req_cl_ord_id) in to_cancel.into_iter().zip(req_ids) {
            out.actions.push(ContingentAction::CancelOrder {
                group_id,
                role,
                order_key,
                req_cl_ord_id,
                ts,
            });
        }
        Ok(())
    }

    fn ensure_unbound(&self, key: OrderKey) -> Result<(), ContingentError> {
        if let Some(&(existing_group, _)) = self.order_to_group.get(&key) {
            return Err(ContingentError::OrderAlreadyBound {
                key,
                existing_group,
            });
        }
        Ok(())
    }

    fn advance_oco(
        &mut self,
        group_id: GroupId,
        role_a: LegRole,
        role_b: LegRole,
        ts: Timestamp,
        out: &mut StepOutput,
    ) -> Result<(), ContingentError> {
        let Some(group) = self.groups.get_mut(&group_id) else {
            return Ok(());
        };

        let (a_idx, b_idx) = match (
            group.legs.iter().position(|l| l.role == role_a),
            group.legs.iter().position(|l| l.role == role_b),
        ) {
            (Some(a), Some(b)) => (a, b),
            _ => return Ok(()),
        };

        let leg_a = group.legs[a_idx];
        let leg_b = group.legs[b_idx];
        let oco_policy = group.oco_policy;

        // Dual-fill race check:
        // - Under OnFirstFill, any fill on both OCO legs is a dual-fill anomaly.
        // - Under OnFullFill, partial fills on both legs are normal while Active, and a single-leg
        //   fill during CancelingGroup is NOT a dual fill; an anomaly is raised only if both legs
        //   reach Filled or a sibling executes after its cancel was requested because the other
        //   leg already reached Filled.
        let is_dual_fill = match oco_policy {
            OcoCancelPolicy::OnFirstFill => leg_a.has_fill && leg_b.has_fill,
            OcoCancelPolicy::OnFullFill => {
                (leg_a.is_filled && leg_b.is_filled)
                    || (leg_b.is_filled && executed_after_cancel(&leg_a))
                    || (leg_a.is_filled && executed_after_cancel(&leg_b))
            }
        };
        if is_dual_fill {
            group.status = GroupStatus::DualFillAnomaly;
            if let (Some(ka), Some(kb)) = (leg_a.order_key, leg_b.order_key) {
                out.events.push(ContingentEvent::DualFillAnomaly {
                    group_id,
                    leg_a: ka,
                    leg_b: kb,
                });
            }
            return Ok(());
        }

        // If group cancellation is in flight: re-emit cancels for any leg whose cancel was
        // rejected, or finish as Canceled once all legs are terminal.
        if group.status == GroupStatus::CancelingGroup {
            if group.legs.iter().all(LegState::is_terminal) {
                group.status = GroupStatus::Canceled;
                out.events.push(ContingentEvent::GroupCanceled { group_id });
                return Ok(());
            }
            self.reemit_group_cancels(group_id, ts, out)?;
            return Ok(());
        }

        let triggered = |leg: &LegState| -> bool {
            match oco_policy {
                OcoCancelPolicy::OnFirstFill => leg.has_fill,
                OcoCancelPolicy::OnFullFill => leg.is_filled,
            }
        };

        let a_won = triggered(&leg_a);
        let b_won = triggered(&leg_b);

        let mut sibling_to_cancel: Option<(usize, LegRole, OrderKey)> = None;
        if a_won && !leg_b.is_terminal() && !leg_b.cancel_requested {
            if let Some(kb) = leg_b.order_key {
                sibling_to_cancel = Some((b_idx, role_b, kb));
            }
        } else if b_won
            && !leg_a.is_terminal()
            && !leg_a.cancel_requested
            && let Some(ka) = leg_a.order_key
        {
            sibling_to_cancel = Some((a_idx, role_a, ka));
        }

        if let Some((idx, role, order_key)) = sibling_to_cancel {
            // Build ClOrdId BEFORE mutating group/leg state.
            let req_cl_ord_id = self.next_cancel_cl_ord_id(group_id)?;
            if let Some(group) = self.groups.get_mut(&group_id) {
                group.legs[idx].cancel_requested = true;
                group.legs[idx].cancel_pending_observed = false;
                if group.legs[idx].cum_at_cancel_request.is_none() {
                    group.legs[idx].cum_at_cancel_request = Some(group.legs[idx].cum_executed);
                }
                group.status = GroupStatus::CancelingSibling;
            }
            out.actions.push(ContingentAction::CancelOrder {
                group_id,
                role,
                order_key,
                req_cl_ord_id,
                ts,
            });
            return Ok(());
        }

        // For Bracket groups while Active: detect when one protective exit leg terminates
        // without executing (Canceled/Rejected/Expired) while the sibling exit leg is still open.
        let group = match self.groups.get_mut(&group_id) {
            Some(g) => g,
            None => return Ok(()),
        };
        let kind = group.kind;
        let trigger_policy = group.trigger_policy;
        let la = group.legs[a_idx];
        let lb = group.legs[b_idx];

        if kind == GroupKind::Bracket && group.status == GroupStatus::Active {
            let a_closed_short = la.is_closed && !la.cancel_requested;
            let b_closed_short = lb.is_closed && !lb.cancel_requested;
            if a_closed_short && !lb.is_terminal() {
                group.status = GroupStatus::Degraded;
                if let Some(ka) = la.order_key {
                    out.events.push(ContingentEvent::ProtectiveLegClosed {
                        group_id,
                        role: role_a,
                        order_key: ka,
                    });
                }
            } else if b_closed_short && !la.is_terminal() {
                group.status = GroupStatus::Degraded;
                if let Some(kb) = lb.order_key {
                    out.events.push(ContingentEvent::ProtectiveLegClosed {
                        group_id,
                        role: role_b,
                        order_key: kb,
                    });
                }
            }
        }

        // Re-check terminal completion.
        if la.is_terminal() && lb.is_terminal() {
            if kind == GroupKind::Bracket {
                let entry = group.legs[0];
                // Under OnFirstFill, the entry may still be open when both exits finish:
                // cancel the entry remainder and keep the group alive until the entry terminates.
                if !entry.is_terminal() {
                    if !entry.cancel_requested
                        && let Some(entry_key) = entry.order_key
                    {
                        let req_cl_ord_id = self.next_cancel_cl_ord_id(group_id)?;
                        if let Some(g) = self.groups.get_mut(&group_id) {
                            g.legs[0].cancel_requested = true;
                            g.legs[0].cancel_pending_observed = false;
                            if g.legs[0].cum_at_cancel_request.is_none() {
                                g.legs[0].cum_at_cancel_request = Some(g.legs[0].cum_executed);
                            }
                        }
                        out.actions.push(ContingentAction::CancelOrder {
                            group_id,
                            role: LegRole::Entry,
                            order_key: entry_key,
                            req_cl_ord_id,
                            ts,
                        });
                    }
                    return Ok(());
                }

                // All three legs (Entry, TakeProfit, StopLoss) are terminal.
                let entry_unprotected = entry.has_fill
                    && ((!la.has_fill && !lb.has_fill)
                        || (trigger_policy == TriggerPolicy::OnFirstFill
                            && (executed_after_cancel(&entry)
                                || bracket_entry_exceeds_exits(&entry, &la, &lb))));
                if entry_unprotected {
                    group.status = GroupStatus::UnprotectedPosition;
                    if let Some(entry_key) = entry.order_key {
                        out.events.push(ContingentEvent::UnprotectedPosition {
                            group_id,
                            entry_key,
                            executed_qty: entry.cum_executed,
                        });
                    }
                } else if la.has_fill || lb.has_fill {
                    group.status = GroupStatus::Completed;
                    out.events
                        .push(ContingentEvent::GroupCompleted { group_id });
                } else {
                    group.status = GroupStatus::Canceled;
                    out.events.push(ContingentEvent::GroupCanceled { group_id });
                }
            } else if la.has_fill || lb.has_fill {
                group.status = GroupStatus::Completed;
                out.events
                    .push(ContingentEvent::GroupCompleted { group_id });
            } else {
                group.status = GroupStatus::Canceled;
                out.events.push(ContingentEvent::GroupCanceled { group_id });
            }
        }

        Ok(())
    }

    fn advance_oto(
        &mut self,
        group_id: GroupId,
        ts: Timestamp,
        out: &mut StepOutput,
    ) -> Result<(), ContingentError> {
        let Some(group) = self.groups.get_mut(&group_id) else {
            return Ok(());
        };

        let entry = group.legs[0];
        let child = group.legs[1];
        let trigger_policy = group.trigger_policy;

        if group.status == GroupStatus::CancelingGroup {
            if group.legs.iter().all(LegState::is_terminal) {
                if entry.has_fill && child.order_key.is_none() {
                    group.status = GroupStatus::UnprotectedPosition;
                    if let Some(entry_key) = entry.order_key {
                        out.events.push(ContingentEvent::UnprotectedPosition {
                            group_id,
                            entry_key,
                            executed_qty: entry.cum_executed,
                        });
                    }
                } else {
                    group.status = GroupStatus::Canceled;
                    out.events.push(ContingentEvent::GroupCanceled { group_id });
                }
                return Ok(());
            }
            self.reemit_group_cancels(group_id, ts, out)?;
            return Ok(());
        }

        if group.status == GroupStatus::Armed {
            let entry_triggers = match trigger_policy {
                TriggerPolicy::OnFullFill => entry.is_filled,
                TriggerPolicy::OnFirstFill => entry.has_fill,
            };

            if entry_triggers {
                if let (Some(entry_key), Some(mut spec)) = (entry.order_key, child.spec) {
                    if trigger_policy == TriggerPolicy::OnFirstFill
                        && entry.cum_executed.mantissa() > 0
                    {
                        size_child_spec(&mut spec, entry.cum_executed);
                    }
                    group.status = GroupStatus::Active;
                    group.legs[1].spec = None;
                    group.legs[1].synced_qty = Some(spec.qty);
                    out.events.push(ContingentEvent::GroupTriggered {
                        group_id,
                        entry_key,
                    });
                    out.actions.push(ContingentAction::SubmitOrder {
                        group_id,
                        role: LegRole::Child,
                        spec: Box::new(spec),
                        ts,
                    });
                }
                return Ok(());
            }

            if entry.is_closed {
                group.legs[1].spec = None;
                group.legs[1].is_closed = true;
                if entry.has_fill {
                    group.status = GroupStatus::UnprotectedPosition;
                    if let Some(entry_key) = entry.order_key {
                        out.events.push(ContingentEvent::UnprotectedPosition {
                            group_id,
                            entry_key,
                            executed_qty: entry.cum_executed,
                        });
                    }
                } else {
                    group.status = GroupStatus::Canceled;
                    out.events.push(ContingentEvent::GroupCanceled { group_id });
                }
                return Ok(());
            }
        }

        if group.status == GroupStatus::Active {
            // Emit ResizeOrder if the entry's executed quantity changes (up on additional fills
            // under OnFirstFill, or down on trade busts under either TriggerPolicy) while the
            // child leg is open. When an entry bust drops executed quantity to zero or at/below
            // what the child already executed, cancel the open child and emit
            // UnprotectedPosition when over-executed (#57, #78, #105).
            if !child.is_terminal()
                && !child.cancel_requested
                && let (Some(child_key), Some(blueprint_qty)) =
                    (child.order_key, child.blueprint_qty)
            {
                let (over_executed, cancel_child, desired_opt) =
                    if entry.cum_executed.mantissa() <= 0 {
                        (child.cum_executed.mantissa() > 0, true, None)
                    } else if trigger_policy == TriggerPolicy::OnFullFill
                        && entry.is_filled
                        && child.synced_qty.is_some_and(|prev| {
                            !qty_ne_raw(
                                prev.mantissa(),
                                prev.scale(),
                                blueprint_qty.mantissa(),
                                blueprint_qty.scale(),
                            )
                        })
                    {
                        (false, false, None)
                    } else {
                        let desired =
                            if trigger_policy == TriggerPolicy::OnFullFill && entry.is_filled {
                                blueprint_qty
                            } else {
                                sized_child_qty(entry.cum_executed, blueprint_qty)
                            };
                        match qty_cmp_raw(
                            child.cum_executed.mantissa(),
                            child.cum_executed.scale(),
                            desired.mantissa(),
                            desired.scale(),
                        ) {
                            std::cmp::Ordering::Greater => (true, true, None),
                            std::cmp::Ordering::Equal => (false, true, None),
                            std::cmp::Ordering::Less => (false, false, Some(desired)),
                        }
                    };
                if cancel_child {
                    let req_cl_ord_id = self.next_cancel_cl_ord_id(group_id)?;
                    if let Some(g) = self.groups.get_mut(&group_id) {
                        g.legs[1].cancel_requested = true;
                        g.legs[1].cancel_pending_observed = false;
                        if g.legs[1].cum_at_cancel_request.is_none() {
                            g.legs[1].cum_at_cancel_request = Some(g.legs[1].cum_executed);
                        }
                    }
                    out.actions.push(ContingentAction::CancelOrder {
                        group_id,
                        role: LegRole::Child,
                        order_key: child_key,
                        req_cl_ord_id,
                        ts,
                    });
                    if over_executed && let Some(entry_key) = entry.order_key {
                        out.events.push(ContingentEvent::UnprotectedPosition {
                            group_id,
                            entry_key,
                            executed_qty: entry.cum_executed,
                        });
                    }
                    return Ok(());
                }
                if let Some(desired) = desired_opt
                    && child.synced_qty.is_none_or(|prev| {
                        qty_ne_raw(
                            desired.mantissa(),
                            desired.scale(),
                            prev.mantissa(),
                            prev.scale(),
                        )
                    })
                {
                    // Build ClOrdId BEFORE mutating leg state.
                    let req_cl_ord_id = self.next_replace_cl_ord_id(group_id)?;
                    if let Some(g) = self.groups.get_mut(&group_id) {
                        g.legs[1].synced_qty = Some(desired);
                    }
                    out.actions.push(ContingentAction::ResizeOrder {
                        group_id,
                        role: LegRole::Child,
                        order_key: child_key,
                        req_cl_ord_id,
                        new_qty: desired,
                        ts,
                    });
                    return Ok(());
                }
            }

            if child.order_key.is_some() && child.is_terminal() {
                if !entry.is_terminal() {
                    // Keep the group alive while the entry is still open and cancel its remainder.
                    if !entry.cancel_requested
                        && let Some(entry_key) = entry.order_key
                    {
                        let req_cl_ord_id = self.next_cancel_cl_ord_id(group_id)?;
                        if let Some(g) = self.groups.get_mut(&group_id) {
                            g.legs[0].cancel_requested = true;
                            g.legs[0].cancel_pending_observed = false;
                            if g.legs[0].cum_at_cancel_request.is_none() {
                                g.legs[0].cum_at_cancel_request = Some(g.legs[0].cum_executed);
                            }
                        }
                        out.actions.push(ContingentAction::CancelOrder {
                            group_id,
                            role: LegRole::Entry,
                            order_key: entry_key,
                            req_cl_ord_id,
                            ts,
                        });
                    }
                    return Ok(());
                }

                let entry_unprotected = entry.has_fill
                    && (!child.has_fill
                        || (trigger_policy == TriggerPolicy::OnFirstFill
                            && (executed_after_cancel(&entry)
                                || leg_entry_exceeds_child(&entry, &child))));
                if entry_unprotected {
                    group.status = GroupStatus::UnprotectedPosition;
                    if let Some(entry_key) = entry.order_key {
                        out.events.push(ContingentEvent::UnprotectedPosition {
                            group_id,
                            entry_key,
                            executed_qty: entry.cum_executed,
                        });
                    }
                } else if child.has_fill {
                    group.status = GroupStatus::Completed;
                    out.events
                        .push(ContingentEvent::GroupCompleted { group_id });
                } else {
                    group.status = GroupStatus::Canceled;
                    out.events.push(ContingentEvent::GroupCanceled { group_id });
                }
            }
        }

        Ok(())
    }

    fn advance_bracket(
        &mut self,
        group_id: GroupId,
        ts: Timestamp,
        out: &mut StepOutput,
    ) -> Result<(), ContingentError> {
        let Some(group) = self.groups.get_mut(&group_id) else {
            return Ok(());
        };

        let entry = group.legs[0];
        let tp = group.legs[1];
        let sl = group.legs[2];
        let trigger_policy = group.trigger_policy;

        if group.status == GroupStatus::CancelingGroup {
            if group.legs.iter().all(LegState::is_terminal) {
                if entry.has_fill
                    && (tp.order_key.is_none() || sl.order_key.is_none())
                    && !tp.has_fill
                    && !sl.has_fill
                {
                    group.status = GroupStatus::UnprotectedPosition;
                    if let Some(entry_key) = entry.order_key {
                        out.events.push(ContingentEvent::UnprotectedPosition {
                            group_id,
                            entry_key,
                            executed_qty: entry.cum_executed,
                        });
                    }
                } else {
                    group.status = GroupStatus::Canceled;
                    out.events.push(ContingentEvent::GroupCanceled { group_id });
                }
                return Ok(());
            }
            self.reemit_group_cancels(group_id, ts, out)?;
            return Ok(());
        }

        if group.status == GroupStatus::Armed {
            let entry_triggers = match trigger_policy {
                TriggerPolicy::OnFullFill => entry.is_filled,
                TriggerPolicy::OnFirstFill => entry.has_fill,
            };

            if entry_triggers {
                if let (Some(entry_key), Some(mut tp_spec), Some(mut sl_spec)) =
                    (entry.order_key, tp.spec, sl.spec)
                {
                    if trigger_policy == TriggerPolicy::OnFirstFill
                        && entry.cum_executed.mantissa() > 0
                    {
                        size_child_spec(&mut tp_spec, entry.cum_executed);
                        size_child_spec(&mut sl_spec, entry.cum_executed);
                    }
                    group.status = GroupStatus::Active;
                    group.legs[1].spec = None;
                    group.legs[1].synced_qty = Some(tp_spec.qty);
                    group.legs[2].spec = None;
                    group.legs[2].synced_qty = Some(sl_spec.qty);
                    out.events.push(ContingentEvent::GroupTriggered {
                        group_id,
                        entry_key,
                    });
                    out.actions.push(ContingentAction::SubmitOrder {
                        group_id,
                        role: LegRole::TakeProfit,
                        spec: Box::new(tp_spec),
                        ts,
                    });
                    out.actions.push(ContingentAction::SubmitOrder {
                        group_id,
                        role: LegRole::StopLoss,
                        spec: Box::new(sl_spec),
                        ts,
                    });
                }
                return Ok(());
            }

            if entry.is_closed {
                group.legs[1].spec = None;
                group.legs[1].is_closed = true;
                group.legs[2].spec = None;
                group.legs[2].is_closed = true;
                if entry.has_fill {
                    group.status = GroupStatus::UnprotectedPosition;
                    if let Some(entry_key) = entry.order_key {
                        out.events.push(ContingentEvent::UnprotectedPosition {
                            group_id,
                            entry_key,
                            executed_qty: entry.cum_executed,
                        });
                    }
                } else {
                    group.status = GroupStatus::Canceled;
                    out.events.push(ContingentEvent::GroupCanceled { group_id });
                }
                return Ok(());
            }
            return Ok(());
        }

        // Emit ResizeOrder for open exit legs when the entry's executed quantity changes
        // (up on additional fills under OnFirstFill, or down on trade busts under either
        // TriggerPolicy) while the bracket is Active or Degraded. When an entry bust drops
        // executed quantity to zero or at/below what an open exit already executed, cancel
        // that exit and emit UnprotectedPosition on over-execution (#57, #78, #105).
        if matches!(group.status, GroupStatus::Active | GroupStatus::Degraded) {
            let mut resizes: Vec<(usize, LegRole, OrderKey, NonZeroQty)> = Vec::new();
            let mut cancels: Vec<(usize, LegRole, OrderKey)> = Vec::new();
            let mut any_over_executed = false;
            for idx in [1usize, 2usize] {
                let leg = group.legs[idx];
                if !leg.is_terminal()
                    && !leg.cancel_requested
                    && let (Some(key), Some(blueprint_qty)) = (leg.order_key, leg.blueprint_qty)
                {
                    if entry.cum_executed.mantissa() <= 0 {
                        cancels.push((idx, leg.role, key));
                        if leg.cum_executed.mantissa() > 0 {
                            any_over_executed = true;
                        }
                        continue;
                    }
                    if trigger_policy == TriggerPolicy::OnFullFill
                        && entry.is_filled
                        && leg.synced_qty.is_some_and(|prev| {
                            !qty_ne_raw(
                                prev.mantissa(),
                                prev.scale(),
                                blueprint_qty.mantissa(),
                                blueprint_qty.scale(),
                            )
                        })
                    {
                        continue;
                    }
                    let desired = if trigger_policy == TriggerPolicy::OnFullFill && entry.is_filled
                    {
                        blueprint_qty
                    } else {
                        sized_child_qty(entry.cum_executed, blueprint_qty)
                    };
                    match qty_cmp_raw(
                        leg.cum_executed.mantissa(),
                        leg.cum_executed.scale(),
                        desired.mantissa(),
                        desired.scale(),
                    ) {
                        std::cmp::Ordering::Greater => {
                            cancels.push((idx, leg.role, key));
                            any_over_executed = true;
                        }
                        std::cmp::Ordering::Equal => {
                            cancels.push((idx, leg.role, key));
                        }
                        std::cmp::Ordering::Less => {
                            let should_resize = leg.synced_qty.is_none_or(|prev| {
                                qty_ne_raw(
                                    desired.mantissa(),
                                    desired.scale(),
                                    prev.mantissa(),
                                    prev.scale(),
                                )
                            });
                            if should_resize {
                                resizes.push((idx, leg.role, key, desired));
                            }
                        }
                    }
                }
            }
            if !cancels.is_empty() {
                let cxl_ids = self.alloc_cancel_cl_ord_ids(group_id, cancels.len())?;
                for ((idx, role, order_key), req_cl_ord_id) in cancels.into_iter().zip(cxl_ids) {
                    if let Some(g) = self.groups.get_mut(&group_id) {
                        g.legs[idx].cancel_requested = true;
                        g.legs[idx].cancel_pending_observed = false;
                        if g.legs[idx].cum_at_cancel_request.is_none() {
                            g.legs[idx].cum_at_cancel_request = Some(g.legs[idx].cum_executed);
                        }
                    }
                    out.actions.push(ContingentAction::CancelOrder {
                        group_id,
                        role,
                        order_key,
                        req_cl_ord_id,
                        ts,
                    });
                }
                if any_over_executed && let Some(entry_key) = entry.order_key {
                    out.events.push(ContingentEvent::UnprotectedPosition {
                        group_id,
                        entry_key,
                        executed_qty: entry.cum_executed,
                    });
                }
            }
            if !resizes.is_empty() {
                // Build all ClOrdIds BEFORE mutating any leg state.
                let req_ids = self.alloc_replace_cl_ord_ids(group_id, resizes.len())?;
                for ((idx, role, order_key, new_qty), req_cl_ord_id) in
                    resizes.into_iter().zip(req_ids)
                {
                    if let Some(g) = self.groups.get_mut(&group_id) {
                        g.legs[idx].synced_qty = Some(new_qty);
                    }
                    out.actions.push(ContingentAction::ResizeOrder {
                        group_id,
                        role,
                        order_key,
                        req_cl_ord_id,
                        new_qty,
                        ts,
                    });
                }
            }
        }

        // Once Active or CancelingSibling, TakeProfit and StopLoss behave as an OCO pair.
        self.advance_oco(group_id, LegRole::TakeProfit, LegRole::StopLoss, ts, out)
    }
}

fn validate_orchestrator_prefix(prefix: &str) -> Result<(), ContingentError> {
    if prefix.is_empty() {
        return Err(ContingentError::Id(IdError::EmptyId { field: "id_prefix" }));
    }
    if prefix.len() > MAX_ORCHESTRATOR_PREFIX_LEN {
        return Err(ContingentError::Id(IdError::IdTooLong {
            len: prefix.len(),
            max: MAX_ORCHESTRATOR_PREFIX_LEN,
        }));
    }
    Ok(())
}

fn executed_after_cancel(leg: &LegState) -> bool {
    leg.cum_at_cancel_request.is_some_and(|at| {
        qty_gt_raw(
            leg.cum_executed.mantissa(),
            leg.cum_executed.scale(),
            at.mantissa(),
            at.scale(),
        )
    })
}

fn qty_cmp_raw(a_m: i64, a_s: u8, b_m: i64, b_s: u8) -> std::cmp::Ordering {
    let a = i128::from(a_m);
    let b = i128::from(b_m);
    match a_s.cmp(&b_s) {
        std::cmp::Ordering::Equal => a.cmp(&b),
        std::cmp::Ordering::Greater => {
            let factor = 10_i128.pow(u32::from(a_s - b_s));
            a.cmp(&b.saturating_mul(factor))
        }
        std::cmp::Ordering::Less => {
            let factor = 10_i128.pow(u32::from(b_s - a_s));
            a.saturating_mul(factor).cmp(&b)
        }
    }
}

fn qty_gt_raw(a_m: i64, a_s: u8, b_m: i64, b_s: u8) -> bool {
    qty_cmp_raw(a_m, a_s, b_m, b_s) == std::cmp::Ordering::Greater
}

fn qty_ne_raw(a_m: i64, a_s: u8, b_m: i64, b_s: u8) -> bool {
    qty_cmp_raw(a_m, a_s, b_m, b_s) != std::cmp::Ordering::Equal
}

fn size_child_spec(spec: &mut ChildOrderSpec, executed: Qty) {
    let new_qty = sized_child_qty(executed, spec.qty);
    spec.qty = new_qty;
    spec.term_qty_scale = new_qty.scale();
    if let Some(disp) = spec.display_qty
        && qty_gt_raw(
            disp.mantissa(),
            disp.scale(),
            new_qty.mantissa(),
            new_qty.scale(),
        )
    {
        spec.display_qty = Some(new_qty);
    }
    if let Some(min) = spec.min_qty
        && qty_gt_raw(
            min.mantissa(),
            min.scale(),
            new_qty.mantissa(),
            new_qty.scale(),
        )
    {
        spec.min_qty = Some(new_qty);
    }
}

fn leg_entry_exceeds_child(entry: &LegState, child: &LegState) -> bool {
    let Some(bp) = child.blueprint_qty else {
        return false;
    };
    let expected = sized_child_qty(entry.cum_executed, bp);
    qty_gt_raw(
        expected.mantissa(),
        expected.scale(),
        child.cum_executed.mantissa(),
        child.cum_executed.scale(),
    )
}

fn bracket_entry_exceeds_exits(entry: &LegState, tp: &LegState, sl: &LegState) -> bool {
    let Some(bp) = tp.blueprint_qty.or(sl.blueprint_qty) else {
        return false;
    };
    let expected = sized_child_qty(entry.cum_executed, bp);
    // Align tp and sl cum_executed to the finest scale to sum total exit execution.
    let s = tp.cum_executed.scale().max(sl.cum_executed.scale());
    let tp_m = i128::from(tp.cum_executed.mantissa())
        .saturating_mul(10_i128.pow(u32::from(s - tp.cum_executed.scale())));
    let sl_m = i128::from(sl.cum_executed.mantissa())
        .saturating_mul(10_i128.pow(u32::from(s - sl.cum_executed.scale())));
    let exit_total = tp_m.saturating_add(sl_m);
    let exp_m = i128::from(expected.mantissa());
    let exp_s = expected.scale();
    match exp_s.cmp(&s) {
        std::cmp::Ordering::Equal => exp_m > exit_total,
        std::cmp::Ordering::Greater => {
            exp_m > exit_total.saturating_mul(10_i128.pow(u32::from(exp_s - s)))
        }
        std::cmp::Ordering::Less => {
            exp_m.saturating_mul(10_i128.pow(u32::from(s - exp_s))) > exit_total
        }
    }
}

fn sized_child_qty(executed: Qty, blueprint: NonZeroQty) -> NonZeroQty {
    let exec_m = executed.mantissa();
    let exec_s = executed.scale();
    let bp_m = blueprint.mantissa();
    let bp_s = blueprint.scale();
    if exec_m <= 0 {
        return blueprint;
    }
    if !qty_gt_raw(bp_m, bp_s, exec_m, exec_s) {
        // executed >= blueprint: cap at blueprint.
        return blueprint;
    }
    // executed < blueprint: express executed at max(exec_s, bp_s) if representable.
    let target_s = exec_s.max(bp_s);
    let scaled_m = if target_s == exec_s {
        Some(exec_m)
    } else {
        10_i64
            .checked_pow(u32::from(target_s - exec_s))
            .and_then(|f| exec_m.checked_mul(f))
    };
    scaled_m
        .and_then(|m| NonZeroQty::try_new(m, target_s).ok())
        .or_else(|| NonZeroQty::try_new(exec_m, exec_s).ok())
        .unwrap_or(blueprint)
}
