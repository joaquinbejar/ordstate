//! Deterministic contingent order orchestrator (`ContingentOrchestrator`).

use std::collections::BTreeMap;

use ordstate_core::prelude::{
    ClOrdId, FieldUpdate, IdError, NonZeroQty, OrdStatus, OrderKey, OrderView, Qty, Timestamp,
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
    next_group_id: Option<u64>,
    next_cancel_seq: Option<u64>,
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
            next_group_id: Some(1),
            next_cancel_seq: Some(1),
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
    /// [`MAX_ORCHESTRATOR_PREFIX_LEN`] bytes (leaving room for `-cxl-g{u64}-{u64}` and
    /// `-rpl-g{u64}-{u64}`).
    pub fn with_id_prefix(prefix: impl Into<String>) -> Result<Self, ContingentError> {
        let prefix = prefix.into();
        validate_orchestrator_prefix(&prefix)?;
        Ok(Self {
            id_prefix: Some(prefix),
            next_group_id: Some(1),
            next_cancel_seq: Some(1),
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
    /// [`MAX_ORCHESTRATOR_PREFIX_LEN`] bytes (leaving room for `-cxl-g{u64}-{u64}` and
    /// `-rpl-g{u64}-{u64}`).
    pub fn with_config(config: OrchestratorConfig) -> Result<Self, ContingentError> {
        validate_orchestrator_prefix(&config.id_prefix)?;
        Ok(Self {
            id_prefix: Some(config.id_prefix),
            next_group_id: config.next_group_id.map(|v| v.max(1)),
            next_cancel_seq: config.next_cancel_seq.map(|v| v.max(1)),
            max_cancel_retries: config.max_cancel_retries,
            groups: BTreeMap::new(),
            order_to_group: BTreeMap::new(),
        })
    }

    /// Exports the current prefix and sequence counters for persistence across restarts.
    ///
    /// An exhausted counter is exported as `None`, distinct from an unused `Some(u64::MAX)`.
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
    /// Returns [`ContingentError::DuplicateLegKey`] if `leg_a == leg_b`,
    /// [`ContingentError::OrderAlreadyBound`] if either key is already owned by another group,
    /// or [`ContingentError::CounterExhausted`] if the `group_id` counter is exhausted.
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

        let id = self.alloc_group_id()?;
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
            over_exec_notified_qty: None,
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
    /// Returns [`ContingentError::OrderAlreadyBound`] if `entry_key` is already bound, or
    /// [`ContingentError::CounterExhausted`] if the `group_id` counter is exhausted.
    pub fn register_oto(
        &mut self,
        entry_key: OrderKey,
        child_spec: ChildOrderSpec,
        trigger_policy: TriggerPolicy,
    ) -> Result<GroupId, ContingentError> {
        self.ensure_unbound(entry_key)?;

        let id = self.alloc_group_id()?;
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
            over_exec_notified_qty: None,
        };
        self.groups.insert(id, group);
        self.order_to_group.insert(entry_key, (id, LegRole::Entry));
        Ok(id)
    }

    /// Registers a **Bracket (OTOCO)** group with an already-submitted `entry_key` and two
    /// armed exit blueprints (`take_profit` and `stop_loss`) linked as an OCO pair once triggered.
    ///
    /// # Errors
    /// Returns [`ContingentError::OrderAlreadyBound`] if `entry_key` is already bound, or
    /// [`ContingentError::CounterExhausted`] if the `group_id` counter is exhausted.
    pub fn register_bracket(
        &mut self,
        entry_key: OrderKey,
        take_profit: ChildOrderSpec,
        stop_loss: ChildOrderSpec,
        trigger_policy: TriggerPolicy,
        oco_policy: OcoCancelPolicy,
    ) -> Result<GroupId, ContingentError> {
        self.ensure_unbound(entry_key)?;

        let id = self.alloc_group_id()?;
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
            over_exec_notified_qty: None,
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
        let prev_status = group.status;
        let is_dual_fill_cleanup = prev_status == GroupStatus::DualFillAnomaly;
        let is_other_terminal = prev_status.is_terminal() && !is_dual_fill_cleanup;

        // Update tracked leg state from the authoritative OrderView.
        let mut prev_cum = Qty::ZERO;
        let mut prev_terminal = false;
        let mut new_terminal = false;
        if let Some(leg) = group.legs.iter_mut().find(|l| l.role == role) {
            prev_cum = leg.cum_executed;
            prev_terminal = leg.is_terminal();
            leg.cum_executed = view.cum_executed;
            leg.active_display_qty = view.display_qty;
            leg.active_min_qty = view.min_qty;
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
            new_terminal = leg.is_terminal();
            // Clear the cancel latch only after a pending cancel has actually been observed
            // in flight for this request and has then disappeared (e.g. CancelReject or
            // SendFailed), even if a partial fill coalesced into the same update, and respect
            // the configured retry cap.
            if !is_other_terminal && leg.cancel_requested && !leg.is_terminal() {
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

            // Track in-flight resize requests (#107):
            // - While `view.has_pending_replace` is true, mark it observed and wait without
            //   spamming retries.
            // - When `view.has_pending_replace` is false and `view.order_qty` matches the
            //   requested quantity, confirm the resize (covers both observed and coalesced
            //   PendingReplace -> Replaced transitions).
            // - When `view.has_pending_replace` was observed and later clears while
            //   `view.order_qty` still differs from the requested quantity (CancelReject),
            //   invalidate the optimistic `synced_qty` back to `view.order_qty`, emit
            //   `ResizeRejected` (for bounded retry) or `ResizeFailed` when retries are
            //   exhausted.
            if !prev_status.is_terminal() && !leg.is_terminal() {
                if let Some(req_qty) = leg.resize_requested_qty {
                    if view.has_pending_replace {
                        leg.resize_pending_observed = true;
                    } else if !qty_ne_raw(
                        view.order_qty.mantissa(),
                        view.order_qty.scale(),
                        req_qty.mantissa(),
                        req_qty.scale(),
                    ) {
                        leg.confirmed_qty = Some(req_qty);
                        leg.synced_qty = Some(req_qty);
                        leg.resize_requested_qty = None;
                        leg.resize_pending_observed = false;
                        leg.resize_retry_count = 0;
                        leg.resize_failed = false;
                        leg.last_failed_resize_qty = None;
                    } else if leg.resize_pending_observed {
                        leg.resize_pending_observed = false;
                        leg.resize_requested_qty = None;
                        let confirmed =
                            NonZeroQty::try_new(view.order_qty.mantissa(), view.order_qty.scale())
                                .ok();
                        leg.confirmed_qty = confirmed;
                        leg.synced_qty = confirmed;
                        if leg.resize_retry_count < max_cancel_retries {
                            leg.resize_retry_count = leg.resize_retry_count.saturating_add(1);
                            leg.last_failed_resize_qty = Some(req_qty);
                            out.events.push(ContingentEvent::ResizeRejected {
                                group_id,
                                role,
                                order_key,
                                requested_qty: req_qty,
                                active_qty: view.order_qty,
                            });
                        } else if !leg.resize_failed {
                            leg.resize_failed = true;
                            leg.last_failed_resize_qty = Some(req_qty);
                            out.events.push(ContingentEvent::ResizeFailed {
                                group_id,
                                role,
                                order_key,
                                requested_qty: req_qty,
                                active_qty: view.order_qty,
                                attempts: leg.resize_retry_count.saturating_add(1),
                            });
                        }
                    }
                } else if !view.has_pending_replace
                    && let Ok(nz) =
                        NonZeroQty::try_new(view.order_qty.mantissa(), view.order_qty.scale())
                {
                    leg.confirmed_qty = Some(nz);
                    leg.synced_qty = Some(nz);
                }
            }
        }

        if is_other_terminal {
            // Handle post-terminal trade busts or late fills on `Completed`, `Canceled`, or
            // `UnprotectedPosition` groups while still tracked before purge (#168).
            let cum_changed = qty_ne_raw(
                view.cum_executed.mantissa(),
                view.cum_executed.scale(),
                prev_cum.mantissa(),
                prev_cum.scale(),
            );
            let reopened = prev_terminal && !new_terminal;
            if !cum_changed && !reopened {
                return Ok(out);
            }
            let kind = group.kind;
            // Check if a late fill on an OCO/Bracket sibling turned the group into a dual fill
            // using the policy-aware dual-fill predicate.
            let dual_fill_keys = match kind {
                GroupKind::Oco => {
                    let a = group.legs[0];
                    let b = group.legs[1];
                    if is_oco_dual_fill(group.oco_policy, &a, &b) {
                        a.order_key.zip(b.order_key)
                    } else {
                        None
                    }
                }
                GroupKind::Bracket => {
                    let entry = group.legs[0];
                    let tp = group.legs[1];
                    let sl = group.legs[2];
                    let is_dual = is_oco_dual_fill(group.oco_policy, &tp, &sl)
                        || (tp.has_fill
                            && sl.has_fill
                            && bracket_exits_exceed_entry(&entry, &tp, &sl));
                    if is_dual {
                        tp.order_key.zip(sl.order_key)
                    } else {
                        None
                    }
                }
                GroupKind::Oto => None,
            };
            if let Some((leg_a, leg_b)) = dual_fill_keys {
                self.reemit_group_cancels(group_id, ts, true, &mut out)?;
                if let Some(g) = self.groups.get_mut(&group_id) {
                    g.status = GroupStatus::DualFillAnomaly;
                }
                out.events.push(ContingentEvent::DualFillAnomaly {
                    group_id,
                    leg_a,
                    leg_b,
                });
                return Ok(out);
            }

            // If all legs are terminal and full coverage (or a zero-fill flat state) is
            // restored, transition cleanly back to `Completed` / `Canceled` instead of emitting
            // a spurious `UnprotectedPosition`.
            let all_terminal = group.legs.iter().all(LegState::is_terminal);
            if all_terminal {
                let restored_status = match kind {
                    GroupKind::Oto => {
                        let entry = group.legs[0];
                        let child = group.legs[1];
                        if !entry.has_fill && !child.has_fill {
                            Some(GroupStatus::Canceled)
                        } else if child.has_fill
                            && oto_child_covers_entry(group.trigger_policy, &entry, &child)
                        {
                            Some(GroupStatus::Completed)
                        } else {
                            None
                        }
                    }
                    GroupKind::Bracket => {
                        let entry = group.legs[0];
                        let tp = group.legs[1];
                        let sl = group.legs[2];
                        if !entry.has_fill && !tp.has_fill && !sl.has_fill {
                            Some(GroupStatus::Canceled)
                        } else if (tp.has_fill || sl.has_fill)
                            && bracket_exits_cover_entry(group.trigger_policy, &entry, &tp, &sl)
                        {
                            Some(GroupStatus::Completed)
                        } else {
                            None
                        }
                    }
                    GroupKind::Oco => {
                        let a = group.legs[0];
                        let b = group.legs[1];
                        if prev_status == GroupStatus::UnprotectedPosition {
                            if !a.has_fill && !b.has_fill {
                                Some(GroupStatus::Canceled)
                            } else if a.is_filled || b.is_filled {
                                Some(GroupStatus::Completed)
                            } else {
                                None
                            }
                        } else {
                            None
                        }
                    }
                };
                if let Some(new_status) = restored_status {
                    group.over_exec_notified_qty = None;
                    if prev_status != new_status {
                        group.status = new_status;
                        match new_status {
                            GroupStatus::Completed => {
                                out.events
                                    .push(ContingentEvent::GroupCompleted { group_id });
                            }
                            GroupStatus::Canceled => {
                                out.events.push(ContingentEvent::GroupCanceled { group_id });
                            }
                            _ => {}
                        }
                    }
                    return Ok(out);
                }
            }

            // Exposure is uncovered (or a leg was reopened while `Completed`/`Canceled`).
            if matches!(prev_status, GroupStatus::Completed | GroupStatus::Canceled) || cum_changed
            {
                let (alert_key, alert_qty) = match kind {
                    GroupKind::Oto | GroupKind::Bracket => (
                        group.legs[0].order_key.unwrap_or(order_key),
                        group.legs[0].cum_executed,
                    ),
                    GroupKind::Oco => (order_key, view.cum_executed),
                };
                group.status = GroupStatus::UnprotectedPosition;
                group.over_exec_notified_qty = Some(alert_qty);
                out.events.push(ContingentEvent::UnprotectedPosition {
                    group_id,
                    entry_key: alert_key,
                    executed_qty: alert_qty,
                });
            }
            return Ok(out);
        }

        if is_dual_fill_cleanup {
            // Cancels sent with `DualFillAnomaly` keep the same cancel-reject follow-up as any
            // other cancel, and additional fills arriving on still-working legs after the group
            // entered `DualFillAnomaly` are reported rather than silently dropped (#160).
            if qty_gt_raw(
                view.cum_executed.mantissa(),
                view.cum_executed.scale(),
                prev_cum.mantissa(),
                prev_cum.scale(),
            ) {
                if role == LegRole::Entry {
                    group.over_exec_notified_qty = Some(view.cum_executed);
                    out.events.push(ContingentEvent::UnprotectedPosition {
                        group_id,
                        entry_key: order_key,
                        executed_qty: view.cum_executed,
                    });
                } else {
                    let (role_a, role_b) = match group.kind {
                        GroupKind::Oco => (LegRole::OcoA, LegRole::OcoB),
                        GroupKind::Bracket => (LegRole::TakeProfit, LegRole::StopLoss),
                        GroupKind::Oto => (LegRole::Entry, LegRole::Child),
                    };
                    let ka = group
                        .legs
                        .iter()
                        .find(|l| l.role == role_a)
                        .and_then(|l| l.order_key);
                    let kb = group
                        .legs
                        .iter()
                        .find(|l| l.role == role_b)
                        .and_then(|l| l.order_key);
                    if let (Some(leg_a), Some(leg_b)) = (ka, kb) {
                        out.events.push(ContingentEvent::DualFillAnomaly {
                            group_id,
                            leg_a,
                            leg_b,
                        });
                    }
                }
            }
            // Re-emit cancels for any bound, open leg that has no cancel in flight (covers both
            // cancel-rejection retries and a previously-filled leg reopened by a bust).
            self.reemit_group_cancels(group_id, ts, false, &mut out)?;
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
        let is_dual_fill_cleanup = group.status == GroupStatus::DualFillAnomaly;
        if group.status.is_terminal() && !is_dual_fill_cleanup {
            return Ok(out);
        }

        let mut advance = false;
        if let Some(leg) = group.legs.iter_mut().find(|l| l.role == role)
            && leg.cancel_requested
            && !leg.is_terminal()
        {
            leg.cancel_pending_observed = false;
            if leg.cancel_retry_count < max_cancel_retries {
                leg.cancel_retry_count = leg.cancel_retry_count.saturating_add(1);
                leg.cancel_requested = false;
                advance = true;
                out.events.push(ContingentEvent::CancelRejected {
                    group_id,
                    role,
                    order_key,
                });
            } else if !leg.cancel_failed {
                leg.cancel_failed = true;
                advance = true;
                out.events.push(ContingentEvent::CancelFailed {
                    group_id,
                    role,
                    order_key,
                    attempts: leg.cancel_retry_count.saturating_add(1),
                });
            }
        }
        if !advance {
            return Ok(out);
        }

        if is_dual_fill_cleanup {
            self.reemit_group_cancels(group_id, ts, false, &mut out)?;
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

    /// Explicitly notifies the orchestrator that a previously requested resize for `order_key`
    /// was rejected or failed to send (e.g. coalesced `SendReplace` + `OnCancelReject` without
    /// feeding the intermediate `PendingReplace` view, or a synchronous bridge resize failure).
    ///
    /// Invalidates the optimistic `synced_qty` back to the leg's last confirmed quantity and
    /// either emits [`ContingentEvent::ResizeRejected`] plus a bounded retry
    /// [`ContingentAction::ResizeOrder`], or emits [`ContingentEvent::ResizeFailed`] once the
    /// configured retry limit (`max_cancel_retries`) is exhausted.
    ///
    /// # Errors
    /// Returns [`ContingentError::Id`] if a deterministic replace `ClOrdId` cannot be formatted.
    pub fn on_resize_rejected(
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
            && !leg.is_terminal()
            && let Some(req_qty) = leg.resize_requested_qty
        {
            leg.resize_pending_observed = false;
            leg.resize_requested_qty = None;
            leg.synced_qty = leg.confirmed_qty;
            let active_qty = leg.confirmed_qty.map_or(Qty::ZERO, nz_to_qty);
            if leg.resize_retry_count < max_cancel_retries {
                leg.resize_retry_count = leg.resize_retry_count.saturating_add(1);
                leg.last_failed_resize_qty = Some(req_qty);
                cleared = true;
                out.events.push(ContingentEvent::ResizeRejected {
                    group_id,
                    role,
                    order_key,
                    requested_qty: req_qty,
                    active_qty,
                });
            } else if !leg.resize_failed {
                leg.resize_failed = true;
                leg.last_failed_resize_qty = Some(req_qty);
                // Re-evaluate in case the desired target already moved on while this request
                // was in flight; `should_emit_resize` suppresses retries for `req_qty` itself.
                cleared = true;
                out.events.push(ContingentEvent::ResizeFailed {
                    group_id,
                    role,
                    order_key,
                    requested_qty: req_qty,
                    active_qty,
                    attempts: leg.resize_retry_count.saturating_add(1),
                });
            }
        }
        if !cleared {
            return Ok(out);
        }

        let kind = group.kind;
        match kind {
            GroupKind::Oco => {}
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
            match group.kind {
                GroupKind::Oco => {
                    group.status = GroupStatus::Canceled;
                    out.events.push(ContingentEvent::GroupCanceled { group_id });
                }
                GroupKind::Oto => finalize_oto_terminal(group, group_id, &mut out, true),
                GroupKind::Bracket => finalize_bracket_terminal(group, group_id, &mut out, true),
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
    /// Purge is rejected with [`ContingentError::GroupNotTerminal`] while the group is not in a
    /// terminal status OR while any bound leg is still open (non-terminal) — for example during
    /// [`GroupStatus::DualFillAnomaly`] cleanup (#160) or after a post-terminal trade bust
    /// reopens a leg (#168). If a leg's cancel reaches [`ContingentEvent::CancelFailed`] during
    /// cleanup, the orchestrator will not emit further cancel requests (and
    /// [`Self::cancel_group`] is a no-op on terminal groups), so the host must cancel or close
    /// that leg directly before `purge_terminal_group` will succeed.
    ///
    /// # Errors
    /// Returns [`ContingentError::UnknownGroup`] or [`ContingentError::GroupNotTerminal`].
    pub fn purge_terminal_group(&mut self, group_id: GroupId) -> Result<(), ContingentError> {
        let Some(group) = self.groups.get(&group_id) else {
            return Err(ContingentError::UnknownGroup(group_id));
        };
        if !group.status.is_terminal()
            || group
                .legs
                .iter()
                .any(|leg| leg.order_key.is_some() && !leg.is_terminal())
        {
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

    fn alloc_group_id(&mut self) -> Result<GroupId, ContingentError> {
        let (raw_id, next) =
            reserve_seq_range(self.next_group_id, 1).ok_or(ContingentError::CounterExhausted {
                counter: "group_id",
            })?;
        self.next_group_id = next;
        Ok(GroupId(raw_id))
    }

    fn alloc_cancel_cl_ord_ids(
        &mut self,
        group_id: GroupId,
        count: usize,
    ) -> Result<Vec<ClOrdId>, ContingentError> {
        let (start_seq, next_seq) = reserve_seq_range(self.next_cancel_seq, count).ok_or(
            ContingentError::CounterExhausted {
                counter: "cancel_seq",
            },
        )?;
        let prefix = self.id_prefix.as_deref().unwrap_or("cxl");
        let mut ids = Vec::with_capacity(count);
        for offset in 0..count {
            let seq = start_seq + offset as u64;
            let s = format!("{prefix}-cxl-g{}-{seq}", group_id.0);
            ids.push(ClOrdId::try_new(s.as_bytes())?);
        }
        self.next_cancel_seq = next_seq;
        Ok(ids)
    }

    fn alloc_replace_cl_ord_ids(
        &mut self,
        group_id: GroupId,
        count: usize,
    ) -> Result<Vec<ClOrdId>, ContingentError> {
        let (start_seq, next_seq) = reserve_seq_range(self.next_cancel_seq, count).ok_or(
            ContingentError::CounterExhausted {
                counter: "cancel_seq",
            },
        )?;
        let prefix = self.id_prefix.as_deref().unwrap_or("cxl");
        let mut ids = Vec::with_capacity(count);
        for offset in 0..count {
            let seq = start_seq + offset as u64;
            let s = format!("{prefix}-rpl-g{}-{seq}", group_id.0);
            ids.push(ClOrdId::try_new(s.as_bytes())?);
        }
        self.next_cancel_seq = next_seq;
        Ok(ids)
    }

    fn next_cancel_cl_ord_id(&mut self, group_id: GroupId) -> Result<ClOrdId, ContingentError> {
        let (seq, next_seq) = reserve_seq_range(self.next_cancel_seq, 1).ok_or(
            ContingentError::CounterExhausted {
                counter: "cancel_seq",
            },
        )?;
        let prefix = self.id_prefix.as_deref().unwrap_or("cxl");
        let s = format!("{prefix}-cxl-g{}-{seq}", group_id.0);
        let id = ClOrdId::try_new(s.as_bytes())?;
        self.next_cancel_seq = next_seq;
        Ok(id)
    }

    fn next_replace_cl_ord_id(&mut self, group_id: GroupId) -> Result<ClOrdId, ContingentError> {
        let (seq, next_seq) = reserve_seq_range(self.next_cancel_seq, 1).ok_or(
            ContingentError::CounterExhausted {
                counter: "cancel_seq",
            },
        )?;
        let prefix = self.id_prefix.as_deref().unwrap_or("cxl");
        let s = format!("{prefix}-rpl-g{}-{seq}", group_id.0);
        let id = ClOrdId::try_new(s.as_bytes())?;
        self.next_cancel_seq = next_seq;
        Ok(id)
    }

    fn reemit_group_cancels(
        &mut self,
        group_id: GroupId,
        ts: Timestamp,
        retry_failed: bool,
        out: &mut StepOutput,
    ) -> Result<(), ContingentError> {
        let to_cancel: Vec<(usize, LegRole, OrderKey)> = match self.groups.get(&group_id) {
            Some(group) => group
                .legs
                .iter()
                .enumerate()
                .filter_map(|(idx, leg)| {
                    if !leg.is_terminal()
                        && (!leg.cancel_requested || (retry_failed && leg.cancel_failed))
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
                if retry_failed && leg.cancel_failed {
                    leg.cancel_failed = false;
                    leg.cancel_retry_count = 0;
                }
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
        let is_dual_fill = is_oco_dual_fill(oco_policy, &leg_a, &leg_b);
        if is_dual_fill {
            let order_keys = (leg_a.order_key, leg_b.order_key);
            // Cancel any leg still open/working (including an OnFirstFill entry remainder or a
            // leg whose earlier cancel already reached `CancelFailed`) before transitioning to
            // terminal DualFillAnomaly (#154, #160). Build cancel ClOrdIds via
            // `reemit_group_cancels` before mutating `group.status` so an Id error leaves group
            // state untouched.
            self.reemit_group_cancels(group_id, ts, true, out)?;
            if let Some(group) = self.groups.get_mut(&group_id) {
                for leg in &mut group.legs {
                    if leg.order_key.is_none() {
                        leg.spec = None;
                        leg.is_closed = true;
                    }
                }
                group.status = GroupStatus::DualFillAnomaly;
            }
            if let (Some(ka), Some(kb)) = order_keys {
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
            self.reemit_group_cancels(group_id, ts, false, out)?;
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
        if a_won && !leg_b.is_terminal() {
            if let Some(kb) = leg_b.order_key {
                if !leg_b.cancel_requested {
                    sibling_to_cancel = Some((b_idx, role_b, kb));
                }
            } else {
                // Sibling has not been submitted/bound yet: disarm it immediately so a
                // synchronous bridge does not submit a second exit after the first already
                // satisfied the OCO cancel policy (#114).
                group.legs[b_idx].spec = None;
                group.legs[b_idx].is_closed = true;
            }
        } else if b_won && !leg_a.is_terminal() {
            if let Some(ka) = leg_a.order_key {
                if !leg_a.cancel_requested {
                    sibling_to_cancel = Some((a_idx, role_a, ka));
                }
            } else {
                group.legs[a_idx].spec = None;
                group.legs[a_idx].is_closed = true;
            }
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

                // All three legs (Entry, TakeProfit, StopLoss) are terminal (#108, #117).
                finalize_bracket_terminal(group, group_id, out, false);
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
                finalize_oto_terminal(group, group_id, out, true);
                return Ok(());
            }
            self.reemit_group_cancels(group_id, ts, false, out)?;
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
                    group.legs[1].term_qty_scale = Some(spec.term_qty_scale);
                    group.legs[1].synced_qty = Some(spec.qty);
                    group.legs[1].confirmed_qty = Some(spec.qty);
                    group.legs[1].active_display_qty = spec.display_qty.map(nz_to_qty);
                    group.legs[1].active_min_qty = spec.min_qty.map(nz_to_qty);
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
            // Clear over-execution notification latch only when the entry genuinely recovers
            // above the child's executed quantity (not merely while a cancel is in flight, #116).
            if !child.is_terminal()
                && let Some(blueprint_qty) = child.blueprint_qty
            {
                let child_over_executed = if entry.cum_executed.mantissa() <= 0 {
                    child.cum_executed.mantissa() > 0
                } else {
                    let desired = if trigger_policy == TriggerPolicy::OnFullFill && entry.is_filled
                    {
                        blueprint_qty
                    } else {
                        sized_child_qty(entry.cum_executed, blueprint_qty)
                    };
                    qty_gt_raw(
                        child.cum_executed.mantissa(),
                        child.cum_executed.scale(),
                        desired.mantissa(),
                        desired.scale(),
                    )
                };
                if !child_over_executed && let Some(g) = self.groups.get_mut(&group_id) {
                    g.over_exec_notified_qty = None;
                }
            }
            if !child.is_terminal()
                && !child.cancel_requested
                && let (Some(child_key), Some(blueprint_qty)) =
                    (child.order_key, child.blueprint_qty)
            {
                let child_scale = child
                    .term_qty_scale
                    .unwrap_or_else(|| blueprint_qty.scale());
                let (over_executed, cancel_child, resize_qty_opt) =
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
                            std::cmp::Ordering::Less => {
                                match quantize_resize_qty(desired, child_scale) {
                                    Some(resize_qty)
                                        if qty_gt_raw(
                                            resize_qty.mantissa(),
                                            resize_qty.scale(),
                                            child.cum_executed.mantissa(),
                                            child.cum_executed.scale(),
                                        ) =>
                                    {
                                        (false, false, Some(resize_qty))
                                    }
                                    // Quantized target is 0 (None) or <= child.cum_executed:
                                    // cancel the child and report unprotected residual rather
                                    // than leaving an oversized child working silently.
                                    _ => (true, true, None),
                                }
                            }
                        }
                    };
                if cancel_child {
                    let prev_notified = self
                        .groups
                        .get(&group_id)
                        .and_then(|g| g.over_exec_notified_qty);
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
                        let should_notify = prev_notified.is_none_or(|prev| {
                            qty_ne_raw(
                                prev.mantissa(),
                                prev.scale(),
                                entry.cum_executed.mantissa(),
                                entry.cum_executed.scale(),
                            )
                        });
                        if should_notify {
                            if let Some(g) = self.groups.get_mut(&group_id) {
                                g.over_exec_notified_qty = Some(entry.cum_executed);
                            }
                            out.events.push(ContingentEvent::UnprotectedPosition {
                                group_id,
                                entry_key,
                                executed_qty: entry.cum_executed,
                            });
                        }
                    }
                    return Ok(());
                }
                if let Some(resize_qty) = resize_qty_opt
                    && should_emit_resize(&child, resize_qty)
                {
                    let new_display_qty = resize_field_update(
                        child.active_display_qty,
                        child.blueprint_display_qty,
                        resize_qty,
                    );
                    let new_min_qty = resize_field_update(
                        child.active_min_qty,
                        child.blueprint_min_qty,
                        resize_qty,
                    );
                    // Build ClOrdId BEFORE mutating leg state.
                    let req_cl_ord_id = self.next_replace_cl_ord_id(group_id)?;
                    if let Some(g) = self.groups.get_mut(&group_id) {
                        let leg = &mut g.legs[1];
                        if leg.last_failed_resize_qty.is_some_and(|prev| {
                            qty_ne_raw(
                                resize_qty.mantissa(),
                                resize_qty.scale(),
                                prev.mantissa(),
                                prev.scale(),
                            )
                        }) || (leg.resize_failed && leg.last_failed_resize_qty.is_none())
                        {
                            leg.resize_failed = false;
                            leg.resize_retry_count = 0;
                            leg.last_failed_resize_qty = None;
                        }
                        leg.synced_qty = Some(resize_qty);
                        leg.resize_requested_qty = Some(resize_qty);
                        leg.resize_pending_observed = false;
                    }
                    out.actions.push(ContingentAction::ResizeOrder {
                        group_id,
                        role: LegRole::Child,
                        order_key: child_key,
                        req_cl_ord_id,
                        new_qty: resize_qty,
                        new_display_qty,
                        new_min_qty,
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

                if let Some(g) = self.groups.get_mut(&group_id) {
                    finalize_oto_terminal(g, group_id, out, false);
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
                finalize_bracket_terminal(group, group_id, out, true);
                return Ok(());
            }
            self.reemit_group_cancels(group_id, ts, false, out)?;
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
                    group.legs[1].term_qty_scale = Some(tp_spec.term_qty_scale);
                    group.legs[1].synced_qty = Some(tp_spec.qty);
                    group.legs[1].confirmed_qty = Some(tp_spec.qty);
                    group.legs[1].active_display_qty = tp_spec.display_qty.map(nz_to_qty);
                    group.legs[1].active_min_qty = tp_spec.min_qty.map(nz_to_qty);
                    group.legs[2].spec = None;
                    group.legs[2].term_qty_scale = Some(sl_spec.term_qty_scale);
                    group.legs[2].synced_qty = Some(sl_spec.qty);
                    group.legs[2].confirmed_qty = Some(sl_spec.qty);
                    group.legs[2].active_display_qty = sl_spec.display_qty.map(nz_to_qty);
                    group.legs[2].active_min_qty = sl_spec.min_qty.map(nz_to_qty);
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

        // If a terminal exit leg already executed >= entry.cum_executed while its sibling exit
        // has not been submitted/bound yet, disarm the unbound sibling immediately so
        // `advance_oco` can finalize the group instead of leaving it `Degraded` with an
        // unbound leg (#147).
        if matches!(
            group.status,
            GroupStatus::Active | GroupStatus::Degraded | GroupStatus::CancelingSibling
        ) && entry.cum_executed.mantissa() > 0
        {
            for idx in [1usize, 2usize] {
                let leg = group.legs[idx];
                let sib = group.legs[3 - idx];
                if leg.order_key.is_none()
                    && !leg.is_terminal()
                    && sib.is_terminal()
                    && sib.cum_executed.mantissa() > 0
                    && remaining_qty_after_sibling(entry.cum_executed, sib.cum_executed).is_none()
                {
                    group.legs[idx].spec = None;
                    group.legs[idx].is_closed = true;
                }
            }
        }

        // Snapshot group state, request counter, and output lengths so that if `advance_oco()`
        // succeeds and latches a cancel but the subsequent resize/cancel batch fails with
        // `CounterExhausted`, the entire bracket step rolls back atomically.
        let saved_group = self.groups.get(&group_id).cloned();
        let saved_cancel_seq = self.next_cancel_seq;
        let saved_actions_len = out.actions.len();
        let saved_events_len = out.events.len();

        let step_result = self.advance_bracket_active(group_id, ts, out);
        if step_result.is_err() {
            if let Some(prev_group) = saved_group {
                self.groups.insert(group_id, prev_group);
            }
            self.next_cancel_seq = saved_cancel_seq;
            out.actions.truncate(saved_actions_len);
            out.events.truncate(saved_events_len);
        }
        step_result
    }

    fn advance_bracket_active(
        &mut self,
        group_id: GroupId,
        ts: Timestamp,
        out: &mut StepOutput,
    ) -> Result<(), ContingentError> {
        // Once Active, Degraded, or CancelingSibling, run OCO transitions first so that:
        // - Winning-leg sibling cancels transition `group.status` to `CancelingSibling` (#147).
        // - Cancel retries (`on_cancel_rejected`) re-emit `CancelOrder` before the resize block
        //   can emit a contradictory `ResizeOrder` for the same leg (#147).
        // - Dual-fill anomalies and terminal finalization take precedence over interim
        //   resize/over-execution checks (#147).
        self.advance_oco(group_id, LegRole::TakeProfit, LegRole::StopLoss, ts, out)?;

        // Re-read group state after `advance_oco` and emit ResizeOrder for open exit legs when
        // the entry's executed quantity changes (up on additional fills under OnFirstFill, or
        // down on trade busts under either TriggerPolicy) while the bracket is Active, Degraded,
        // or CancelingSibling. When an entry bust drops executed quantity to zero or at/below
        // what an open exit already executed, cancel that exit and emit UnprotectedPosition on
        // over-execution (#57, #78, #105, #140, #147).
        let Some(group) = self.groups.get(&group_id) else {
            return Ok(());
        };
        if matches!(
            group.status,
            GroupStatus::Active | GroupStatus::Degraded | GroupStatus::CancelingSibling
        ) {
            let entry = group.legs[0];
            let tp = group.legs[1];
            let sl = group.legs[2];
            let trigger_policy = group.trigger_policy;
            let oco_policy = group.oco_policy;
            let will_be_dual_fill = tp.has_fill
                && sl.has_fill
                && (oco_policy == OcoCancelPolicy::OnFirstFill
                    || bracket_exits_exceed_entry(&entry, &tp, &sl));
            // Suppress the interim `UnprotectedPosition` alert while the bracket is in
            // `CancelingSibling` or `Degraded` (including when an `OnFirstFill` entry is still
            // working), as long as the entry has not been busted to zero and no leg cancel has
            // failed, so teardown resolves cleanly into `DualFillAnomaly` or `GroupCompleted`
            // without a premature alert (#147, #154, #160).
            let pending_terminal_dual_fill = will_be_dual_fill
                && entry.cum_executed.mantissa() > 0
                && matches!(
                    group.status,
                    GroupStatus::CancelingSibling | GroupStatus::Degraded
                )
                && !entry.cancel_failed
                && !tp.cancel_failed
                && !sl.cancel_failed;
            let covers_entry = bracket_exits_cover_entry(trigger_policy, &entry, &tp, &sl);
            struct PendingResize {
                idx: usize,
                role: LegRole,
                order_key: OrderKey,
                new_qty: NonZeroQty,
                new_display_qty: FieldUpdate<NonZeroQty>,
                new_min_qty: FieldUpdate<NonZeroQty>,
            }
            let mut resizes: Vec<PendingResize> = Vec::new();
            let mut cancels: Vec<(usize, LegRole, OrderKey)> = Vec::new();
            let mut group_still_over_executed = false;
            for idx in [1usize, 2usize] {
                let leg = group.legs[idx];
                let sib = group.legs[3 - idx];
                if !leg.is_terminal()
                    && let (Some(key), Some(blueprint_qty)) = (leg.order_key, leg.blueprint_qty)
                {
                    if entry.cum_executed.mantissa() <= 0 {
                        let over = !pending_terminal_dual_fill
                            && (leg.cum_executed.mantissa() > 0 || sib.cum_executed.mantissa() > 0);
                        if over {
                            group_still_over_executed = true;
                        }
                        if !leg.cancel_requested {
                            cancels.push((idx, leg.role, key));
                        }
                        continue;
                    }
                    // When the sibling exit is already terminal with a partial fill (e.g. an
                    // IOC exit closed short on the degraded path), size the surviving exit to
                    // the remaining uncovered position (`entry - sibling`) (#140).
                    let sib_closed_fill = sib.is_terminal() && sib.cum_executed.mantissa() > 0;
                    let desired = if sib_closed_fill {
                        match remaining_qty_after_sibling(entry.cum_executed, sib.cum_executed) {
                            Some(rem) => sized_child_qty(rem, blueprint_qty),
                            None => {
                                let over = !pending_terminal_dual_fill
                                    && !covers_entry
                                    && (leg.cum_executed.mantissa() > 0
                                        || qty_gt_raw(
                                            sib.cum_executed.mantissa(),
                                            sib.cum_executed.scale(),
                                            entry.cum_executed.mantissa(),
                                            entry.cum_executed.scale(),
                                        ));
                                if over {
                                    group_still_over_executed = true;
                                }
                                if !leg.cancel_requested {
                                    cancels.push((idx, leg.role, key));
                                }
                                continue;
                            }
                        }
                    } else {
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
                        if trigger_policy == TriggerPolicy::OnFullFill && entry.is_filled {
                            blueprint_qty
                        } else {
                            sized_child_qty(entry.cum_executed, blueprint_qty)
                        }
                    };
                    match qty_cmp_raw(
                        leg.cum_executed.mantissa(),
                        leg.cum_executed.scale(),
                        desired.mantissa(),
                        desired.scale(),
                    ) {
                        std::cmp::Ordering::Greater => {
                            let over = !pending_terminal_dual_fill && !covers_entry;
                            if over {
                                group_still_over_executed = true;
                            }
                            if !leg.cancel_requested {
                                cancels.push((idx, leg.role, key));
                            }
                        }
                        std::cmp::Ordering::Equal => {
                            if !leg.cancel_requested {
                                cancels.push((idx, leg.role, key));
                            }
                        }
                        std::cmp::Ordering::Less => {
                            let child_scale =
                                leg.term_qty_scale.unwrap_or_else(|| blueprint_qty.scale());
                            match quantize_resize_qty(desired, child_scale) {
                                Some(resize_qty)
                                    if qty_gt_raw(
                                        resize_qty.mantissa(),
                                        resize_qty.scale(),
                                        leg.cum_executed.mantissa(),
                                        leg.cum_executed.scale(),
                                    ) =>
                                {
                                    if !leg.cancel_requested && should_emit_resize(&leg, resize_qty)
                                    {
                                        let new_display_qty = resize_field_update(
                                            leg.active_display_qty,
                                            leg.blueprint_display_qty,
                                            resize_qty,
                                        );
                                        let new_min_qty = resize_field_update(
                                            leg.active_min_qty,
                                            leg.blueprint_min_qty,
                                            resize_qty,
                                        );
                                        resizes.push(PendingResize {
                                            idx,
                                            role: leg.role,
                                            order_key: key,
                                            new_qty: resize_qty,
                                            new_display_qty,
                                            new_min_qty,
                                        });
                                    }
                                }
                                // Quantized target is 0 (None) or <= leg.cum_executed:
                                // cancel the child and report unprotected residual rather
                                // than leaving an oversized exit working silently.
                                _ => {
                                    if !pending_terminal_dual_fill && !covers_entry {
                                        group_still_over_executed = true;
                                    }
                                    if !leg.cancel_requested {
                                        cancels.push((idx, leg.role, key));
                                    }
                                }
                            }
                        }
                    }
                }
            }
            // Ensure the combined cancel + resize batch fits in `next_cancel_seq` before
            // mutating any leg state or emitting partial actions (#163).
            let total_reqs = cancels.len() + resizes.len();
            if total_reqs > 0 && reserve_seq_range(self.next_cancel_seq, total_reqs).is_none() {
                return Err(ContingentError::CounterExhausted {
                    counter: "cancel_seq",
                });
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
            }
            // If both exits are already terminal (skipped by the resize loop above) while a
            // working `OnFirstFill` entry's cancel has reached `CancelFailed` and aggregate exits
            // exceed the entry, report over-execution immediately instead of waiting indefinitely
            // for finalization (#160).
            if !group_still_over_executed
                && entry.cancel_failed
                && !entry.is_terminal()
                && tp.is_terminal()
                && sl.is_terminal()
                && bracket_exits_exceed_entry(&entry, &tp, &sl)
            {
                group_still_over_executed = true;
            }
            if group_still_over_executed {
                if let Some(entry_key) = entry.order_key
                    && let Some(g) = self.groups.get_mut(&group_id)
                {
                    emit_unprotected_if_new(g, group_id, entry_key, entry.cum_executed, out);
                }
            } else if !bracket_exits_exceed_entry(&entry, &tp, &sl)
                && let Some(g) = self.groups.get_mut(&group_id)
            {
                g.over_exec_notified_qty = None;
            }
            if !resizes.is_empty() {
                // Build all ClOrdIds BEFORE mutating any leg state.
                let req_ids = self.alloc_replace_cl_ord_ids(group_id, resizes.len())?;
                for (r, req_cl_ord_id) in resizes.into_iter().zip(req_ids) {
                    if let Some(g) = self.groups.get_mut(&group_id) {
                        let leg = &mut g.legs[r.idx];
                        if leg.last_failed_resize_qty.is_some_and(|prev| {
                            qty_ne_raw(
                                r.new_qty.mantissa(),
                                r.new_qty.scale(),
                                prev.mantissa(),
                                prev.scale(),
                            )
                        }) || (leg.resize_failed && leg.last_failed_resize_qty.is_none())
                        {
                            leg.resize_failed = false;
                            leg.resize_retry_count = 0;
                            leg.last_failed_resize_qty = None;
                        }
                        leg.synced_qty = Some(r.new_qty);
                        leg.resize_requested_qty = Some(r.new_qty);
                        leg.resize_pending_observed = false;
                    }
                    out.actions.push(ContingentAction::ResizeOrder {
                        group_id,
                        role: r.role,
                        order_key: r.order_key,
                        req_cl_ord_id,
                        new_qty: r.new_qty,
                        new_display_qty: r.new_display_qty,
                        new_min_qty: r.new_min_qty,
                        ts,
                    });
                }
            }
        }

        Ok(())
    }
}

fn reserve_seq_range(counter: Option<u64>, count: usize) -> Option<(u64, Option<u64>)> {
    if count == 0 {
        return Some((counter.unwrap_or(u64::MAX), counter));
    }
    let start = counter?;
    let count_u64 = u64::try_from(count).ok()?;
    let last = start.checked_add(count_u64 - 1)?;
    Some((start, last.checked_add(1)))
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

fn is_oco_dual_fill(oco_policy: OcoCancelPolicy, leg_a: &LegState, leg_b: &LegState) -> bool {
    match oco_policy {
        OcoCancelPolicy::OnFirstFill => leg_a.has_fill && leg_b.has_fill,
        OcoCancelPolicy::OnFullFill => {
            (leg_a.is_filled && leg_b.is_filled)
                || (leg_b.is_filled && executed_after_cancel(leg_a))
                || (leg_a.is_filled && executed_after_cancel(leg_b))
        }
    }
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
    spec.term_qty_scale = spec.term_qty_scale.max(new_qty.scale());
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

fn bracket_exit_total(tp: &LegState, sl: &LegState) -> (i128, u8) {
    let s = tp.cum_executed.scale().max(sl.cum_executed.scale());
    let tp_m = i128::from(tp.cum_executed.mantissa())
        .saturating_mul(10_i128.pow(u32::from(s - tp.cum_executed.scale())));
    let sl_m = i128::from(sl.cum_executed.mantissa())
        .saturating_mul(10_i128.pow(u32::from(s - sl.cum_executed.scale())));
    (tp_m.saturating_add(sl_m), s)
}

fn qty_cmp_i128(a_m: i128, a_s: u8, b_m: i128, b_s: u8) -> std::cmp::Ordering {
    match a_s.cmp(&b_s) {
        std::cmp::Ordering::Equal => a_m.cmp(&b_m),
        std::cmp::Ordering::Greater => {
            let factor = 10_i128.pow(u32::from(a_s - b_s));
            a_m.cmp(&b_m.saturating_mul(factor))
        }
        std::cmp::Ordering::Less => {
            let factor = 10_i128.pow(u32::from(b_s - a_s));
            a_m.saturating_mul(factor).cmp(&b_m)
        }
    }
}

fn oto_child_covers_entry(
    trigger_policy: TriggerPolicy,
    entry: &LegState,
    child: &LegState,
) -> bool {
    if entry.cum_executed.mantissa() <= 0 {
        return false;
    }
    if !qty_ne_raw(
        child.cum_executed.mantissa(),
        child.cum_executed.scale(),
        entry.cum_executed.mantissa(),
        entry.cum_executed.scale(),
    ) {
        return true;
    }
    // Under OnFullFill when the entry filled completely, the orchestrator submits the child
    // at its full blueprint quantity (which may exceed the entry); filling that submitted
    // blueprint completes the OTO cleanly (#127).
    trigger_policy == TriggerPolicy::OnFullFill
        && entry.is_filled
        && child.blueprint_qty.is_some_and(|bp| {
            !qty_gt_raw(
                entry.cum_executed.mantissa(),
                entry.cum_executed.scale(),
                bp.mantissa(),
                bp.scale(),
            ) && !qty_ne_raw(
                child.cum_executed.mantissa(),
                child.cum_executed.scale(),
                bp.mantissa(),
                bp.scale(),
            )
        })
}

fn nz_to_qty(nz: NonZeroQty) -> Qty {
    Qty::try_new(nz.mantissa(), nz.scale()).unwrap_or(Qty::ZERO)
}

fn should_emit_resize(leg: &LegState, desired: NonZeroQty) -> bool {
    // Serialize resizes: while a replace is already in flight, wait for it to
    // resolve (ack or reject) before emitting a newer target quantity (#125).
    if leg.resize_requested_qty.is_some() {
        return false;
    }
    if leg.resize_failed
        && leg.last_failed_resize_qty.is_some_and(|failed| {
            !qty_ne_raw(
                desired.mantissa(),
                desired.scale(),
                failed.mantissa(),
                failed.scale(),
            )
        })
    {
        return false;
    }
    leg.synced_qty.is_none_or(|prev| {
        qty_ne_raw(
            desired.mantissa(),
            desired.scale(),
            prev.mantissa(),
            prev.scale(),
        )
    })
}

fn resize_field_update(
    active: Option<Qty>,
    blueprint: Option<NonZeroQty>,
    new_qty: NonZeroQty,
) -> FieldUpdate<NonZeroQty> {
    let Some(cur) = active else {
        return FieldUpdate::Keep;
    };
    let target = match blueprint {
        Some(bp) => {
            if qty_gt_raw(
                bp.mantissa(),
                bp.scale(),
                new_qty.mantissa(),
                new_qty.scale(),
            ) {
                new_qty
            } else {
                bp
            }
        }
        None => {
            if qty_gt_raw(
                cur.mantissa(),
                cur.scale(),
                new_qty.mantissa(),
                new_qty.scale(),
            ) {
                return FieldUpdate::Set(new_qty);
            }
            return FieldUpdate::Keep;
        }
    };
    if qty_ne_raw(
        cur.mantissa(),
        cur.scale(),
        target.mantissa(),
        target.scale(),
    ) {
        FieldUpdate::Set(target)
    } else {
        FieldUpdate::Keep
    }
}

fn bracket_exits_exceed_entry(entry: &LegState, tp: &LegState, sl: &LegState) -> bool {
    let (exit_total, exit_s) = bracket_exit_total(tp, sl);
    if entry.cum_executed.mantissa() <= 0 {
        return exit_total > 0;
    }
    qty_cmp_i128(
        exit_total,
        exit_s,
        i128::from(entry.cum_executed.mantissa()),
        entry.cum_executed.scale(),
    ) == std::cmp::Ordering::Greater
}

fn remaining_qty_after_sibling(entry_cum: Qty, sibling_cum: Qty) -> Option<Qty> {
    let s = entry_cum.scale().max(sibling_cum.scale());
    let e_m = i128::from(entry_cum.mantissa())
        .saturating_mul(10_i128.pow(u32::from(s - entry_cum.scale())));
    let sib_m = i128::from(sibling_cum.mantissa())
        .saturating_mul(10_i128.pow(u32::from(s - sibling_cum.scale())));
    let rem = e_m.saturating_sub(sib_m);
    if rem <= 0 {
        return None;
    }
    let rem_i64 = i64::try_from(rem).ok()?;
    Qty::try_new(rem_i64, s).ok()
}

fn bracket_exits_cover_entry(
    trigger_policy: TriggerPolicy,
    entry: &LegState,
    tp: &LegState,
    sl: &LegState,
) -> bool {
    if entry.cum_executed.mantissa() <= 0 {
        return false;
    }
    let (exit_total, exit_s) = bracket_exit_total(tp, sl);
    if qty_cmp_i128(
        exit_total,
        exit_s,
        i128::from(entry.cum_executed.mantissa()),
        entry.cum_executed.scale(),
    ) == std::cmp::Ordering::Equal
    {
        return true;
    }
    // Under OnFullFill when the entry filled completely, the orchestrator submits each exit
    // at its full blueprint quantity (which may exceed the entry); a single exit filling that
    // submitted blueprint while the sibling has zero fills completes the bracket cleanly,
    // matching OTO's `oto_child_covers_entry` rule (#127, #140).
    if trigger_policy == TriggerPolicy::OnFullFill && entry.is_filled {
        let single_matches_bp = |filled_leg: &LegState, other_leg: &LegState| -> bool {
            other_leg.cum_executed.mantissa() == 0
                && filled_leg.blueprint_qty.is_some_and(|bp| {
                    !qty_gt_raw(
                        entry.cum_executed.mantissa(),
                        entry.cum_executed.scale(),
                        bp.mantissa(),
                        bp.scale(),
                    ) && !qty_ne_raw(
                        filled_leg.cum_executed.mantissa(),
                        filled_leg.cum_executed.scale(),
                        bp.mantissa(),
                        bp.scale(),
                    )
                })
        };
        return single_matches_bp(tp, sl) || single_matches_bp(sl, tp);
    }
    false
}

fn emit_unprotected_if_new(
    group: &mut ContingentGroup,
    group_id: GroupId,
    entry_key: OrderKey,
    executed_qty: Qty,
    out: &mut StepOutput,
) {
    let should_notify = group.over_exec_notified_qty.is_none_or(|prev| {
        qty_ne_raw(
            prev.mantissa(),
            prev.scale(),
            executed_qty.mantissa(),
            executed_qty.scale(),
        )
    });
    if should_notify {
        group.over_exec_notified_qty = Some(executed_qty);
        out.events.push(ContingentEvent::UnprotectedPosition {
            group_id,
            entry_key,
            executed_qty,
        });
    }
}

fn finalize_oto_terminal(
    group: &mut ContingentGroup,
    group_id: GroupId,
    out: &mut StepOutput,
    from_cancel_group: bool,
) {
    let entry = group.legs[0];
    let child = group.legs[1];
    if child.has_fill {
        let mismatch = !oto_child_covers_entry(group.trigger_policy, &entry, &child);
        if mismatch {
            group.status = GroupStatus::UnprotectedPosition;
            if let Some(entry_key) = entry.order_key {
                emit_unprotected_if_new(group, group_id, entry_key, entry.cum_executed, out);
            }
        } else {
            group.status = GroupStatus::Completed;
            out.events
                .push(ContingentEvent::GroupCompleted { group_id });
        }
    } else if entry.has_fill && (!from_cancel_group || child.order_key.is_none()) {
        group.status = GroupStatus::UnprotectedPosition;
        if let Some(entry_key) = entry.order_key {
            emit_unprotected_if_new(group, group_id, entry_key, entry.cum_executed, out);
        }
    } else {
        group.status = GroupStatus::Canceled;
        out.events.push(ContingentEvent::GroupCanceled { group_id });
    }
}

fn finalize_bracket_terminal(
    group: &mut ContingentGroup,
    group_id: GroupId,
    out: &mut StepOutput,
    from_cancel_group: bool,
) {
    let entry = group.legs[0];
    let tp = group.legs[1];
    let sl = group.legs[2];

    let dual_fill = (tp.is_filled && sl.is_filled)
        || (tp.has_fill
            && sl.has_fill
            && (group.oco_policy == OcoCancelPolicy::OnFirstFill
                || bracket_exits_exceed_entry(&entry, &tp, &sl)));
    if dual_fill {
        group.status = GroupStatus::DualFillAnomaly;
        if let (Some(ka), Some(kb)) = (tp.order_key, sl.order_key) {
            out.events.push(ContingentEvent::DualFillAnomaly {
                group_id,
                leg_a: ka,
                leg_b: kb,
            });
        }
        return;
    }

    if tp.has_fill || sl.has_fill {
        let mismatch = !bracket_exits_cover_entry(group.trigger_policy, &entry, &tp, &sl);
        if mismatch {
            group.status = GroupStatus::UnprotectedPosition;
            if let Some(entry_key) = entry.order_key {
                emit_unprotected_if_new(group, group_id, entry_key, entry.cum_executed, out);
            }
        } else {
            group.status = GroupStatus::Completed;
            out.events
                .push(ContingentEvent::GroupCompleted { group_id });
        }
    } else if entry.has_fill
        && (!from_cancel_group || tp.order_key.is_none() || sl.order_key.is_none())
    {
        group.status = GroupStatus::UnprotectedPosition;
        if let Some(entry_key) = entry.order_key {
            emit_unprotected_if_new(group, group_id, entry_key, entry.cum_executed, out);
        }
    } else {
        group.status = GroupStatus::Canceled;
        out.events.push(ContingentEvent::GroupCanceled { group_id });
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

/// Expresses `desired` at or coarser than `child_scale` so `SendReplace` never fails with
/// `ScaleMismatch` against the child order's immutable `term_qty_scale` (#168).
///
/// - When `desired.scale() <= child_scale`, returns `Some(desired)` unchanged.
/// - When `desired.scale() > child_scale`, normalizes trailing zeros if exact (e.g. `30@1` ->
///   `3@0`) and otherwise rounds down to `child_scale` (e.g. `25@1` -> `2@0`), returning `None`
///   if rounding down reaches zero.
fn quantize_resize_qty(desired: NonZeroQty, child_scale: u8) -> Option<NonZeroQty> {
    if desired.scale() <= child_scale {
        return Some(desired);
    }
    let diff = desired.scale() - child_scale;
    let factor = 10_i64.checked_pow(u32::from(diff))?;
    let truncated = desired.mantissa() / factor;
    if truncated <= 0 {
        return None;
    }
    NonZeroQty::try_new(truncated, child_scale).ok()
}
