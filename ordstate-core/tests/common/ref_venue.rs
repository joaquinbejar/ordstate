//! Independent, naive `BTreeMap`-based reference model for `VenueRegistry`.
//!
//! Shares only `ordstate-core` value and input types — zero shared storage,
//! zero shared reducer code.

use std::collections::{BTreeMap, BTreeSet};

use ordstate_core::prelude::*;

type RefPendingReplace = (ClOrdId, i64, Option<i64>, Option<i64>, Option<Timestamp>);

#[derive(Debug, Clone)]
pub struct RefVenueOrder {
    pub active_cl: ClOrdId,
    pub active_vid: Option<VenueOrderId>,
    pub ack: AckState,
    pub closure: ClosureState,
    pub is_triggered: bool,
    pub order_qty: i64,
    pub limit_px: Option<i64>,
    pub stop_px: Option<i64>,
    pub expire_at: Option<Timestamp>,
    pub deadline_rev: u64,
    pub pending_cancel: Option<ClOrdId>,
    pub pending_replace: Option<RefPendingReplace>,
    /// Active (non-busted) executions: `ExecId -> (qty, px)`.
    pub active_execs: BTreeMap<ExecId, (i64, i64)>,
}

impl RefVenueOrder {
    pub fn cum_executed(&self) -> i64 {
        self.active_execs.values().map(|(q, _)| *q).sum()
    }

    pub fn leaves_qty(&self) -> i64 {
        if self.closure != ClosureState::Open {
            0
        } else {
            (self.order_qty - self.cum_executed()).max(0)
        }
    }

    pub fn ord_status(&self) -> OrdStatus {
        match self.closure {
            ClosureState::Rejected => OrdStatus::Rejected,
            ClosureState::Canceled => OrdStatus::Canceled,
            ClosureState::Expired => OrdStatus::Expired,
            ClosureState::Open => {
                if self.pending_cancel.is_some() {
                    OrdStatus::PendingCancel
                } else if self.pending_replace.is_some() {
                    OrdStatus::PendingReplace
                } else if self.leaves_qty() == 0 && self.cum_executed() > 0 {
                    OrdStatus::Filled
                } else if self.cum_executed() > 0 {
                    OrdStatus::PartiallyFilled
                } else if self.ack == AckState::Acknowledged {
                    OrdStatus::New
                } else {
                    OrdStatus::PendingNew
                }
            }
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct RefVenueModel {
    pub orders: BTreeMap<OrderKey, RefVenueOrder>,
    pub cl_index: BTreeMap<ClOrdId, OrderKey>,
    pub vid_index: BTreeMap<VenueOrderId, OrderKey>,
    pub seen_exec_ids: BTreeSet<ExecId>,
}

impl RefVenueModel {
    pub fn assert_matches(&self, reg: &VenueRegistry) {
        assert_eq!(
            self.orders.len(),
            reg.len(),
            "venue live order count mismatch"
        );
        for (&key, expected) in &self.orders {
            let view = reg.get_order(key).expect("venue order must exist");
            assert_eq!(view.ack, expected.ack, "ack mismatch for {key:?}");
            assert_eq!(
                view.closure, expected.closure,
                "closure mismatch for {key:?}"
            );
            assert_eq!(
                view.ord_status,
                expected.ord_status(),
                "ord_status mismatch for {key:?}"
            );
            assert_eq!(
                view.order_qty.mantissa(),
                expected.order_qty,
                "order_qty mismatch for {key:?}"
            );
            assert_eq!(
                view.cum_executed.mantissa(),
                expected.cum_executed(),
                "cum_executed mismatch for {key:?}"
            );
            assert_eq!(
                view.leaves_qty.mantissa(),
                expected.leaves_qty(),
                "leaves_qty mismatch for {key:?}"
            );
            assert_eq!(
                view.has_pending_cancel,
                expected.pending_cancel.is_some(),
                "pending_cancel mismatch for {key:?}"
            );
            assert_eq!(
                view.has_pending_replace,
                expected.pending_replace.is_some(),
                "pending_replace mismatch for {key:?}"
            );
            assert_eq!(
                reg.get_cl_ord_id(key).expect("cl"),
                expected.active_cl,
                "active_cl mismatch for {key:?}"
            );
            assert_eq!(
                reg.get_venue_order_id(key).expect("vid"),
                expected.active_vid,
                "active_vid mismatch for {key:?}"
            );
        }
    }

    pub fn apply_step(&mut self, input: &VenueInput, reg: &mut VenueRegistry) {
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let res = reg.apply(*input, &mut buf);

        match input {
            VenueInput::ClientNewOrder {
                cl_ord_id,
                ord_type,
                qty,
                limit_px,
                stop_px,
                expire_at,
                ..
            } => {
                if let Ok(r) = res
                    && let Some(key) = r.key
                    && reg.get_order(key).is_ok()
                {
                    self.orders.insert(
                        key,
                        RefVenueOrder {
                            active_cl: *cl_ord_id,
                            active_vid: None,
                            ack: AckState::Unacknowledged,
                            closure: ClosureState::Open,
                            is_triggered: !matches!(ord_type, OrdType::Stop | OrdType::StopLimit),
                            order_qty: qty.mantissa(),
                            limit_px: limit_px.map(Price::mantissa),
                            stop_px: stop_px.map(Price::mantissa),
                            expire_at: *expire_at,
                            deadline_rev: if expire_at.is_some() { 1 } else { 0 },
                            pending_cancel: None,
                            pending_replace: None,
                            active_execs: BTreeMap::new(),
                        },
                    );
                    self.cl_index.insert(*cl_ord_id, key);
                }
            }
            VenueInput::EngineAcceptNew {
                key,
                exec_id,
                venue_order_id,
                ..
            } => {
                if res.is_ok()
                    && let Some(o) = self.orders.get_mut(key)
                {
                    o.ack = AckState::Acknowledged;
                    o.active_vid = Some(*venue_order_id);
                    self.vid_index.insert(*venue_order_id, *key);
                    self.seen_exec_ids.insert(*exec_id);
                }
            }
            VenueInput::EngineRejectNew { key, exec_id, .. } => {
                if res.is_ok()
                    && let Some(o) = self.orders.get_mut(key)
                {
                    o.closure = ClosureState::Rejected;
                    o.pending_cancel = None;
                    o.pending_replace = None;
                    self.seen_exec_ids.insert(*exec_id);
                }
            }
            VenueInput::ClientCancelRequest {
                cl_ord_id,
                orig_cl_ord_id,
                ..
            } => {
                if let Ok(r) = res
                    && matches!(r.outcome, Outcome::Applied)
                    && let Some(&key) = self.cl_index.get(orig_cl_ord_id)
                    && let Some(o) = self.orders.get_mut(&key)
                {
                    let can_stage = o.closure == ClosureState::Open
                        && o.cum_executed() < o.order_qty
                        && o.pending_cancel.is_none();
                    if can_stage {
                        o.pending_cancel = Some(*cl_ord_id);
                        self.cl_index.insert(*cl_ord_id, key);
                    }
                }
            }
            VenueInput::EngineAcceptCancel { key, exec_id, .. } => {
                if res.is_ok()
                    && let Some(o) = self.orders.get_mut(key)
                {
                    o.closure = ClosureState::Canceled;
                    o.pending_cancel = None;
                    o.pending_replace = None;
                    self.seen_exec_ids.insert(*exec_id);
                }
            }
            VenueInput::EngineRejectCancel { key, .. } => {
                if res.is_ok()
                    && let Some(o) = self.orders.get_mut(key)
                {
                    o.pending_cancel = None;
                }
            }
            VenueInput::ClientReplaceRequest {
                cl_ord_id,
                orig_cl_ord_id,
                new_qty,
                new_limit_px,
                new_stop_px,
                new_expire_at,
                ..
            } => {
                if let Ok(r) = res
                    && matches!(r.outcome, Outcome::Applied)
                    && let Some(&key) = self.cl_index.get(orig_cl_ord_id)
                    && let Some(o) = self.orders.get_mut(&key)
                {
                    let can_stage = !self.cl_index.contains_key(cl_ord_id)
                        && o.ack == AckState::Acknowledged
                        && o.closure == ClosureState::Open
                        && o.cum_executed() < o.order_qty
                        && o.pending_replace.is_none()
                        && o.pending_cancel.is_none()
                        && new_qty.mantissa() > 0;
                    if can_stage {
                        o.pending_replace = Some((
                            *cl_ord_id,
                            new_qty.mantissa(),
                            new_limit_px.map(Price::mantissa).apply_to(o.limit_px),
                            new_stop_px.map(Price::mantissa).apply_to(o.stop_px),
                            new_expire_at.apply_to(o.expire_at),
                        ));
                        self.cl_index.insert(*cl_ord_id, key);
                    }
                }
            }
            VenueInput::EngineAcceptReplace {
                key,
                exec_id,
                new_venue_order_id,
                ..
            } => {
                if res.is_ok()
                    && let Some(o) = self.orders.get_mut(key)
                    && let Some((req_cl, nq, nlp, nsp, nexp)) = o.pending_replace.take()
                {
                    o.active_cl = req_cl;
                    o.order_qty = nq.max(o.cum_executed());
                    o.limit_px = nlp;
                    o.stop_px = nsp;
                    if o.expire_at != nexp {
                        o.expire_at = nexp;
                        o.deadline_rev = o.deadline_rev.saturating_add(1);
                    }
                    if let Some(v) = new_venue_order_id {
                        o.active_vid = Some(*v);
                        self.vid_index.insert(*v, *key);
                    }
                    if o.cum_executed() >= o.order_qty {
                        o.pending_cancel = None;
                    }
                    self.seen_exec_ids.insert(*exec_id);
                }
            }
            VenueInput::EngineRejectReplace { key, .. } => {
                if res.is_ok()
                    && let Some(o) = self.orders.get_mut(key)
                {
                    o.pending_replace = None;
                }
            }
            VenueInput::EngineFill {
                key,
                exec_id,
                last_qty,
                last_px,
                ..
            } => {
                if res.is_ok()
                    && let Some(o) = self.orders.get_mut(key)
                {
                    o.active_execs
                        .insert(*exec_id, (last_qty.mantissa(), last_px.mantissa()));
                    self.seen_exec_ids.insert(*exec_id);
                    if o.cum_executed() >= o.order_qty {
                        o.pending_cancel = None;
                        o.pending_replace = None;
                    }
                }
            }
            VenueInput::EngineBust {
                key,
                exec_id,
                exec_ref_id,
                reopen,
                ..
            } => {
                if res.is_ok()
                    && let Some(o) = self.orders.get_mut(key)
                {
                    let was_filled =
                        o.closure == ClosureState::Open && o.cum_executed() >= o.order_qty;
                    o.active_execs.remove(exec_ref_id);
                    self.seen_exec_ids.insert(*exec_id);
                    if was_filled && o.cum_executed() < o.order_qty && !reopen {
                        o.closure = ClosureState::Canceled;
                    }
                }
            }
            VenueInput::EngineCorrect {
                key,
                exec_id,
                exec_ref_id,
                new_qty,
                new_px,
                reopen,
                ..
            } => {
                if res.is_ok()
                    && let Some(o) = self.orders.get_mut(key)
                {
                    let was_filled =
                        o.closure == ClosureState::Open && o.cum_executed() >= o.order_qty;
                    o.active_execs
                        .insert(*exec_ref_id, (new_qty.mantissa(), new_px.mantissa()));
                    self.seen_exec_ids.insert(*exec_id);
                    if was_filled && o.cum_executed() < o.order_qty && !reopen {
                        o.closure = ClosureState::Canceled;
                    } else if o.closure == ClosureState::Open && o.cum_executed() >= o.order_qty {
                        o.pending_cancel = None;
                        o.pending_replace = None;
                    }
                }
            }
            VenueInput::EngineTriggerStop { key, .. } => {
                if res.is_ok()
                    && let Some(o) = self.orders.get_mut(key)
                {
                    o.is_triggered = true;
                }
            }
            VenueInput::EngineExpire { key, exec_id, .. } => {
                if res.is_ok()
                    && let Some(o) = self.orders.get_mut(key)
                {
                    o.closure = ClosureState::Expired;
                    o.pending_cancel = None;
                    o.pending_replace = None;
                    self.seen_exec_ids.insert(*exec_id);
                }
            }
            VenueInput::VenueTimer { .. }
            | VenueInput::VenueImportOrder { .. }
            | VenueInput::EngineRestate { .. } => {}
            VenueInput::VenuePurge { key, .. } => {
                if res.is_ok()
                    && let Some(o) = self.orders.remove(key)
                {
                    self.cl_index.retain(|_, v| *v != *key);
                    self.vid_index.retain(|_, v| *v != *key);
                    for eid in o.active_execs.keys() {
                        self.seen_exec_ids.remove(eid);
                    }
                }
            }
            _ => {}
        }

        reg.check_invariants()
            .expect("venue invariants after reference-model step");
        self.assert_matches(reg);
    }
}
