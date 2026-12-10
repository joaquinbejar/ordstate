//! Deterministic contingent order orchestrator (`ContingentOrchestrator`).

use std::collections::BTreeMap;

use ordstate_core::prelude::{ClOrdId, OrdStatus, OrderKey, OrderView, Timestamp};

use crate::error::ContingentError;
use crate::types::{
    ChildOrderSpec, ContingentAction, ContingentEvent, ContingentGroup, GroupId, GroupKind,
    GroupStatus, LegRole, LegState, OcoCancelPolicy, StepOutput, TriggerPolicy,
};

/// Pure, deterministic orchestrator for **OCO**, **OTO**, and **Bracket (OTOCO)** groups.
///
/// Uses `BTreeMap` internally so iteration and action ordering are 100% deterministic.
/// Performs no I/O, reads no wall clocks, and works identically with both
/// [`ordstate_core::ClientRegistry`] and [`ordstate_core::VenueRegistry`].
#[derive(Debug, Clone, Default)]
pub struct ContingentOrchestrator {
    next_group_id: u64,
    next_cancel_seq: u64,
    groups: BTreeMap<GroupId, ContingentGroup>,
    order_to_group: BTreeMap<OrderKey, (GroupId, LegRole)>,
}

impl ContingentOrchestrator {
    /// Creates an empty [`ContingentOrchestrator`].
    #[must_use]
    pub const fn new() -> Self {
        Self {
            next_group_id: 1,
            next_cancel_seq: 1,
            groups: BTreeMap::new(),
            order_to_group: BTreeMap::new(),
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
        let leg = group
            .legs
            .iter_mut()
            .find(|l| l.role == role)
            .ok_or(ContingentError::InvalidLegBinding { group_id, role })?;
        if leg.order_key.is_some() {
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

        let Some(group) = self.groups.get_mut(&group_id) else {
            return Ok(out);
        };
        if group.status.is_terminal() {
            return Ok(out);
        }

        // Update tracked leg state from the authoritative OrderView.
        if let Some(leg) = group.legs.iter_mut().find(|l| l.role == role) {
            if view.cum_executed.mantissa() > 0 || view.cum_accounted.mantissa() > 0 {
                leg.has_fill = true;
            }
            match view.ord_status {
                OrdStatus::Filled => {
                    leg.has_fill = true;
                    leg.is_filled = true;
                }
                OrdStatus::Canceled | OrdStatus::Rejected | OrdStatus::Expired => {
                    leg.is_closed = true;
                }
                OrdStatus::PendingNew
                | OrdStatus::New
                | OrdStatus::PartiallyFilled
                | OrdStatus::PendingCancel
                | OrdStatus::PendingReplace => {}
            }
        }

        let kind = group.kind;
        match kind {
            GroupKind::Oco => {
                self.advance_oco(group_id, LegRole::OcoA, LegRole::OcoB, ts, &mut out)?;
            }
            GroupKind::Oto => {
                self.advance_oto(group_id, ts, &mut out);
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
        let group = self
            .groups
            .get_mut(&group_id)
            .ok_or(ContingentError::UnknownGroup(group_id))?;
        if group.status.is_terminal() {
            return Ok(out);
        }

        // Collect active legs that need cancellation and disarm unsubmitted specs.
        let mut to_cancel: Vec<(LegRole, OrderKey)> = Vec::new();
        for leg in &mut group.legs {
            if leg.order_key.is_none() {
                leg.spec = None;
                leg.is_closed = true;
            } else if !leg.is_terminal()
                && !leg.cancel_requested
                && let Some(key) = leg.order_key
            {
                leg.cancel_requested = true;
                to_cancel.push((leg.role, key));
            }
        }

        if to_cancel.is_empty() && group.legs.iter().all(LegState::is_terminal) {
            group.status = GroupStatus::Canceled;
            out.events.push(ContingentEvent::GroupCanceled { group_id });
            return Ok(out);
        }

        group.status = GroupStatus::CancelingGroup;
        for (role, order_key) in to_cancel {
            let req_cl_ord_id = self.next_cancel_cl_ord_id(group_id)?;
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

    fn next_cancel_cl_ord_id(&mut self, group_id: GroupId) -> Result<ClOrdId, ContingentError> {
        let seq = self.next_cancel_seq;
        self.next_cancel_seq = self.next_cancel_seq.saturating_add(1);
        let s = format!("cxl-g{}-{}", group_id.0, seq);
        Ok(ClOrdId::try_new(s.as_bytes())?)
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

        // Dual-fill race check: both OCO legs observed fills!
        if leg_a.has_fill && leg_b.has_fill {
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

        // If group cancellation is in flight and all legs are terminal, finish as Canceled.
        if group.status == GroupStatus::CancelingGroup {
            if group.legs.iter().all(LegState::is_terminal) {
                group.status = GroupStatus::Canceled;
                out.events.push(ContingentEvent::GroupCanceled { group_id });
            }
            return Ok(());
        }

        let oco_policy = group.oco_policy;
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
            group.legs[idx].cancel_requested = true;
            group.status = GroupStatus::CancelingSibling;
            let req_cl_ord_id = self.next_cancel_cl_ord_id(group_id)?;
            out.actions.push(ContingentAction::CancelOrder {
                group_id,
                role,
                order_key,
                req_cl_ord_id,
                ts,
            });
            return Ok(());
        }

        // Re-check terminal completion.
        let group = match self.groups.get_mut(&group_id) {
            Some(g) => g,
            None => return Ok(()),
        };
        let la = group.legs[a_idx];
        let lb = group.legs[b_idx];
        if la.is_terminal() && lb.is_terminal() {
            if la.has_fill || lb.has_fill {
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

    fn advance_oto(&mut self, group_id: GroupId, ts: Timestamp, out: &mut StepOutput) {
        let Some(group) = self.groups.get_mut(&group_id) else {
            return;
        };

        let entry = group.legs[0];
        let child = group.legs[1];

        if group.status == GroupStatus::CancelingGroup {
            if group.legs.iter().all(LegState::is_terminal) {
                group.status = GroupStatus::Canceled;
                out.events.push(ContingentEvent::GroupCanceled { group_id });
            }
            return;
        }

        if group.status == GroupStatus::Armed {
            let entry_triggers = match group.trigger_policy {
                TriggerPolicy::OnFullFill => entry.is_filled,
                TriggerPolicy::OnFirstFill => entry.has_fill,
            };

            if entry_triggers {
                if let (Some(entry_key), Some(spec)) = (entry.order_key, child.spec) {
                    group.status = GroupStatus::Active;
                    group.legs[1].spec = None;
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
                return;
            }

            if entry.is_closed {
                group.legs[1].spec = None;
                group.legs[1].is_closed = true;
                group.status = GroupStatus::Canceled;
                out.events.push(ContingentEvent::GroupCanceled { group_id });
                return;
            }
        }

        if group.status == GroupStatus::Active && child.order_key.is_some() && child.is_terminal() {
            if child.has_fill {
                group.status = GroupStatus::Completed;
                out.events
                    .push(ContingentEvent::GroupCompleted { group_id });
            } else {
                group.status = GroupStatus::Canceled;
                out.events.push(ContingentEvent::GroupCanceled { group_id });
            }
        }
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

        if group.status == GroupStatus::CancelingGroup {
            if group.legs.iter().all(LegState::is_terminal) {
                group.status = GroupStatus::Canceled;
                out.events.push(ContingentEvent::GroupCanceled { group_id });
            }
            return Ok(());
        }

        if group.status == GroupStatus::Armed {
            let entry_triggers = match group.trigger_policy {
                TriggerPolicy::OnFullFill => entry.is_filled,
                TriggerPolicy::OnFirstFill => entry.has_fill,
            };

            if entry_triggers {
                if let (Some(entry_key), Some(tp_spec), Some(sl_spec)) =
                    (entry.order_key, tp.spec, sl.spec)
                {
                    group.status = GroupStatus::Active;
                    group.legs[1].spec = None;
                    group.legs[2].spec = None;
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
                group.status = GroupStatus::Canceled;
                out.events.push(ContingentEvent::GroupCanceled { group_id });
                return Ok(());
            }
            return Ok(());
        }

        // Once Active or CancelingSibling, TakeProfit and StopLoss behave as an OCO pair.
        self.advance_oco(group_id, LegRole::TakeProfit, LegRole::StopLoss, ts, out)
    }
}
