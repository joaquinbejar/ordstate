//! Independent, naive `BTreeMap`-based reference model for `ClientRegistry`.
//!
//! Shares only `ordstate-core` value and input types — zero shared storage,
//! zero shared reducer code.

use std::collections::{BTreeMap, BTreeSet};

use ordstate_core::prelude::*;

#[derive(Debug, Clone)]
pub struct RefClientOrder {
    pub active_cl: ClOrdId,
    pub active_vid: Option<VenueOrderId>,
    pub ack: AckState,
    pub closure: ClosureState,
    pub local_closed: bool,
    pub order_qty: i64,
    pub cum_adjustments: i64,
    pub cum_reported: i64,
    pub reported_leaves: Option<i64>,
    pub pending_cancel: Option<ClOrdId>,
    pub pending_replace: Option<(ClOrdId, i64)>,
    pub history_incomplete: bool,
    pub last_seq: u64,
    /// Active (non-busted) executions: `ExecId -> qty`.
    pub active_execs: BTreeMap<ExecId, i64>,
    /// All seen `ExecId`s (for idempotency).
    pub seen_execs: BTreeSet<ExecId>,
}

impl RefClientOrder {
    pub fn cum_executed(&self) -> i64 {
        self.active_execs.values().sum()
    }

    pub fn cum_accounted(&self) -> i64 {
        self.cum_executed() + self.cum_adjustments
    }

    pub fn effective_cum(&self) -> i64 {
        self.cum_accounted().max(self.cum_reported)
    }

    pub fn leaves_qty(&self) -> i64 {
        if self.closure != ClosureState::Open {
            0
        } else if let Some(rl) = self.reported_leaves {
            rl
        } else {
            (self.order_qty - self.effective_cum()).max(0)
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
                } else if self.leaves_qty() == 0 && self.effective_cum() > 0 {
                    OrdStatus::Filled
                } else if self.effective_cum() > 0 {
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
pub struct RefClientModel {
    pub orders: BTreeMap<OrderKey, RefClientOrder>,
}

impl RefClientModel {
    pub fn assert_matches(&self, reg: &ClientRegistry) {
        assert_eq!(
            self.orders.len(),
            reg.len(),
            "client live order count mismatch"
        );
        for (&key, expected) in &self.orders {
            let view = reg.get_order(key).expect("client order must exist");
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
                view.cum_accounted.mantissa(),
                expected.cum_accounted(),
                "cum_accounted mismatch for {key:?}"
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

    /// Applies an input to both `ClientRegistry` and this independent reference model,
    /// verifying all invariants and state projections match.
    pub fn apply_step(&mut self, input: &ClientInput, reg: &mut ClientRegistry) {
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let res = reg.apply(*input, &mut buf);

        match input {
            ClientInput::SendNew { cl_ord_id, qty, .. } => {
                if let Ok(r) = res
                    && let Some(key) = r.key
                {
                    self.orders.insert(
                        key,
                        RefClientOrder {
                            active_cl: *cl_ord_id,
                            active_vid: None,
                            ack: AckState::Unacknowledged,
                            closure: ClosureState::Open,
                            local_closed: false,
                            order_qty: qty.mantissa(),
                            cum_adjustments: 0,
                            cum_reported: 0,
                            reported_leaves: None,
                            pending_cancel: None,
                            pending_replace: None,
                            history_incomplete: false,
                            last_seq: 0,
                            active_execs: BTreeMap::new(),
                            seen_execs: BTreeSet::new(),
                        },
                    );
                }
            }
            ClientInput::SendCancel {
                req_cl_ord_id,
                target: OrderRef::Key(key),
                ..
            } => {
                if let Ok(r) = res
                    && matches!(r.outcome, Outcome::Applied)
                    && let Some(o) = self.orders.get_mut(key)
                {
                    o.pending_cancel = Some(*req_cl_ord_id);
                }
            }
            ClientInput::SendReplace {
                req_cl_ord_id,
                target: OrderRef::Key(key),
                new_qty,
                ..
            } => {
                if let Ok(r) = res
                    && matches!(r.outcome, Outcome::Applied)
                    && let Some(o) = self.orders.get_mut(key)
                {
                    o.pending_replace = Some((*req_cl_ord_id, new_qty.mantissa()));
                }
            }
            ClientInput::SendFailed { req_cl_ord_id, .. } => {
                if let Ok(r) = res
                    && matches!(r.outcome, Outcome::Applied)
                    && let Some(key) = r.key
                    && let Some(o) = self.orders.get_mut(&key)
                {
                    if o.pending_cancel == Some(*req_cl_ord_id) {
                        o.pending_cancel = None;
                    } else if o.pending_replace.map(|(c, _)| c) == Some(*req_cl_ord_id) {
                        o.pending_replace = None;
                    } else if o.active_cl == *req_cl_ord_id && o.ack == AckState::Unacknowledged {
                        o.closure = ClosureState::Rejected;
                        o.local_closed = true;
                        o.pending_cancel = None;
                        o.pending_replace = None;
                    }
                }
            }
            ClientInput::OnAckNew {
                target: OrderRef::Key(key),
                venue_order_id,
                obs_boundary,
                ..
            } => {
                if let Ok(r) = res
                    && matches!(r.outcome, Outcome::Applied)
                    && let Some(o) = self.orders.get_mut(key)
                {
                    if o.closure == ClosureState::Open || o.local_closed {
                        o.ack = AckState::Acknowledged;
                        if o.local_closed {
                            o.closure = ClosureState::Open;
                            o.local_closed = false;
                        }
                    }
                    if let Some(v) = venue_order_id {
                        o.active_vid = Some(*v);
                    }
                    if let Some(b) = obs_boundary {
                        o.last_seq = o.last_seq.max(b.seq().get());
                    }
                }
            }
            ClientInput::OnRejectNew {
                target: OrderRef::Key(key),
                venue_order_id,
                obs_boundary,
                ..
            } => {
                if let Ok(r) = res
                    && matches!(r.outcome, Outcome::Applied)
                    && let Some(o) = self.orders.get_mut(key)
                {
                    if let Some(v) = venue_order_id {
                        o.active_vid = Some(*v);
                    }
                    o.closure = ClosureState::Rejected;
                    o.local_closed = false;
                    o.pending_cancel = None;
                    o.pending_replace = None;
                    if let Some(b) = obs_boundary {
                        o.last_seq = o.last_seq.max(b.seq().get());
                    }
                }
            }
            ClientInput::OnExecution {
                target: OrderRef::Key(key),
                venue_order_id,
                obs_boundary,
                exec_id,
                last_qty,
                reported_cum,
                reported_leaves,
                ..
            } => {
                if let Ok(r) = res
                    && matches!(r.outcome, Outcome::Applied)
                    && let Some(o) = self.orders.get_mut(key)
                {
                    o.ack = AckState::Acknowledged;
                    if o.local_closed {
                        o.closure = ClosureState::Open;
                        o.local_closed = false;
                    }
                    if let Some(v) = venue_order_id {
                        o.active_vid = Some(*v);
                    }
                    let seq_ok = obs_boundary.is_none_or(|b| b.seq().get() >= o.last_seq);
                    if !o.seen_execs.contains(exec_id) {
                        o.seen_execs.insert(*exec_id);
                        o.active_execs.insert(*exec_id, last_qty.mantissa());
                    }
                    if seq_ok {
                        if let Some(rc) = reported_cum {
                            o.cum_reported = rc.mantissa();
                        }
                        o.reported_leaves = reported_leaves.map(Qty::mantissa);
                        if let Some(b) = obs_boundary {
                            o.last_seq = o.last_seq.max(b.seq().get());
                        }
                    }
                }
            }
            ClientInput::OnCanceled {
                target: OrderRef::Key(key),
                venue_order_id,
                obs_boundary,
                reported_cum,
                ..
            } => {
                if let Ok(r) = res
                    && matches!(r.outcome, Outcome::Applied)
                    && let Some(o) = self.orders.get_mut(key)
                {
                    if let Some(v) = venue_order_id {
                        o.active_vid = Some(*v);
                    }
                    if let Some(rc) = reported_cum {
                        o.cum_reported = o.cum_reported.max(rc.mantissa());
                    }
                    if o.closure == ClosureState::Open || o.local_closed {
                        o.closure = ClosureState::Canceled;
                        o.local_closed = false;
                        o.pending_cancel = None;
                        o.pending_replace = None;
                        o.reported_leaves = Some(0);
                    }
                    if let Some(b) = obs_boundary {
                        o.last_seq = o.last_seq.max(b.seq().get());
                    }
                }
            }
            ClientInput::OnExpired {
                target: OrderRef::Key(key),
                venue_order_id,
                obs_boundary,
                reported_cum,
                ..
            } => {
                if let Ok(r) = res
                    && matches!(r.outcome, Outcome::Applied)
                    && let Some(o) = self.orders.get_mut(key)
                {
                    if let Some(v) = venue_order_id {
                        o.active_vid = Some(*v);
                    }
                    if let Some(rc) = reported_cum {
                        o.cum_reported = o.cum_reported.max(rc.mantissa());
                    }
                    if o.closure == ClosureState::Open || o.local_closed {
                        o.closure = ClosureState::Expired;
                        o.local_closed = false;
                        o.pending_cancel = None;
                        o.pending_replace = None;
                        o.reported_leaves = Some(0);
                    }
                    if let Some(b) = obs_boundary {
                        o.last_seq = o.last_seq.max(b.seq().get());
                    }
                }
            }
            ClientInput::OnReplaced {
                target: OrderRef::Key(key),
                req_cl_ord_id,
                new_venue_order_id,
                new_qty,
                obs_boundary,
                ..
            } => {
                if let Ok(r) = res
                    && matches!(r.outcome, Outcome::Applied)
                    && let Some(o) = self.orders.get_mut(key)
                    && (o.closure == ClosureState::Open || o.local_closed)
                {
                    o.ack = AckState::Acknowledged;
                    if o.local_closed {
                        o.closure = ClosureState::Open;
                        o.local_closed = false;
                    }
                    if let Some(req) = req_cl_ord_id {
                        o.active_cl = *req;
                        if o.pending_replace.map(|(c, _)| c) == Some(*req) {
                            o.pending_replace = None;
                        }
                    }
                    if let Some(v) = new_venue_order_id {
                        o.active_vid = Some(*v);
                    }
                    o.order_qty = new_qty.mantissa();
                    o.reported_leaves = None;
                    if let Some(b) = obs_boundary {
                        o.last_seq = o.last_seq.max(b.seq().get());
                    }
                    if o.closure == ClosureState::Open
                        && o.leaves_qty() == 0
                        && o.effective_cum() > 0
                    {
                        o.pending_cancel = None;
                        o.pending_replace = None;
                    }
                }
            }
            ClientInput::OnCancelReject {
                target: OrderRef::Key(key),
                req_cl_ord_id,
                response_to,
                ..
            } => {
                if let Ok(r) = res
                    && matches!(r.outcome, Outcome::Applied)
                    && let Some(o) = self.orders.get_mut(key)
                {
                    match response_to {
                        CxlRejResponseTo::Cancel => {
                            if o.pending_cancel == Some(*req_cl_ord_id) {
                                o.pending_cancel = None;
                            }
                        }
                        CxlRejResponseTo::CancelReplace => {
                            if o.pending_replace.map(|(c, _)| c) == Some(*req_cl_ord_id) {
                                o.pending_replace = None;
                            }
                        }
                    }
                }
            }
            ClientInput::OnTradeCancel {
                target: OrderRef::Key(key),
                exec_id,
                exec_ref_id,
                reported_cum,
                ..
            } => {
                if let Ok(r) = res
                    && matches!(r.outcome, Outcome::Applied)
                    && let Some(o) = self.orders.get_mut(key)
                    && !o.seen_execs.contains(exec_id)
                    && let Some(old_q) = o.active_execs.remove(exec_ref_id)
                {
                    o.seen_execs.insert(*exec_id);
                    o.reported_leaves = None;
                    if let Some(rc) = reported_cum {
                        o.cum_reported = rc.mantissa();
                    } else {
                        o.cum_reported = (o.cum_reported - old_q).max(0);
                    }
                }
            }
            ClientInput::OnTradeCorrect {
                target: OrderRef::Key(key),
                exec_id,
                exec_ref_id,
                new_qty,
                reported_cum,
                ..
            } => {
                if let Ok(r) = res
                    && matches!(r.outcome, Outcome::Applied)
                    && let Some(o) = self.orders.get_mut(key)
                    && !o.seen_execs.contains(exec_id)
                    && let Some(&old_q) = o.active_execs.get(exec_ref_id)
                {
                    o.seen_execs.insert(*exec_id);
                    o.active_execs.insert(*exec_ref_id, new_qty.mantissa());
                    o.reported_leaves = None;
                    if let Some(rc) = reported_cum {
                        o.cum_reported = rc.mantissa();
                    } else {
                        o.cum_reported = (o.cum_reported + (new_qty.mantissa() - old_q)).max(0);
                    }
                }
            }
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(key),
                cl_ord_id,
                venue_order_id,
                snapshot,
                authoritative,
                ..
            } => {
                if let Ok(r) = res
                    && matches!(r.outcome, Outcome::Applied)
                    && *authoritative
                    && let Some(o) = self.orders.get_mut(key)
                {
                    if let Some(c) = cl_ord_id
                        && o.pending_replace.map(|(p, _)| p) == Some(*c)
                    {
                        o.active_cl = *c;
                        o.pending_replace = None;
                    }
                    if let Some(v) = venue_order_id {
                        o.active_vid = Some(*v);
                    }
                    o.ack = snapshot.ack;
                    o.closure = snapshot.closure;
                    o.order_qty = snapshot.order_qty.mantissa();
                    o.cum_adjustments = snapshot.cum_qty.mantissa() - o.cum_executed();
                    o.cum_reported = snapshot.cum_qty.mantissa();
                    o.reported_leaves = snapshot.leaves_qty.map(Qty::mantissa);
                    o.history_incomplete = true;
                    if let Some(b) = snapshot.obs_boundary {
                        o.last_seq = o.last_seq.max(b.seq().get());
                    }
                    if o.closure != ClosureState::Open {
                        o.pending_cancel = None;
                        o.pending_replace = None;
                    }
                }
            }
            ClientInput::ClientPurge { key, .. } if res.is_ok() => {
                self.orders.remove(key);
            }
            _ => {}
        }

        reg.check_invariants()
            .expect("client invariants after reference-model step");
        self.assert_matches(reg);
    }
}
