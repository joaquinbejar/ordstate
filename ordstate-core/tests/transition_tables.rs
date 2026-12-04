//! Exhaustive `(abstract_product_state × input)` transition-table tests for
//! `VenueRegistry` and `ClientRegistry`.
//!
//! Also serves as the single source of truth for `docs/transitions.md`.
//! Run with `ORDSTATE_UPDATE_TRANSITIONS=1` (or `make transitions-gen`) to
//! regenerate `docs/transitions.md`; `make transitions-check` asserts zero diff.

#![cfg(all(feature = "venue", feature = "client"))]

use std::fmt::Write as _;
use std::path::PathBuf;

use ordstate_core::prelude::*;
use ordstate_core::state::order::project_ord_status;
use ordstate_core::types::fixed::{RawNotional, RawQty};

fn cid(s: &str) -> ClOrdId {
    ClOrdId::try_new(s.as_bytes()).expect("valid cl_ord_id")
}
fn vid(s: &str) -> VenueOrderId {
    VenueOrderId::try_new(s.as_bytes()).expect("valid venue_order_id")
}
fn eid(s: &str) -> ExecId {
    ExecId::try_new(s.as_bytes()).expect("valid exec_id")
}
fn inst(s: &str) -> InstrumentId {
    InstrumentId::try_new(s.as_bytes()).expect("valid instrument_id")
}
fn q(n: i64) -> Qty {
    Qty::try_new(n, 0).expect("valid qty")
}
fn nzq(n: i64) -> NonZeroQty {
    NonZeroQty::try_new(n, 0).expect("non-zero qty")
}
fn px(n: i64) -> Price {
    Price::try_new(n, 2).expect("valid price")
}
fn ts(n: u64) -> Timestamp {
    Timestamp(n)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FillBucket {
    Unfilled,
    Partial,
    Filled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PendingSlot {
    None,
    Cancel,
    Replace,
    Both,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExtraFlag {
    None,
    Triggered,
    LocalClosure,
    HistIncomplete,
    NeedsReconcile,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct AbstractState {
    ack: AckState,
    closure: ClosureState,
    fill: FillBucket,
    pending: PendingSlot,
    extra: ExtraFlag,
}

impl AbstractState {
    const fn new(
        ack: AckState,
        closure: ClosureState,
        fill: FillBucket,
        pending: PendingSlot,
    ) -> Self {
        Self {
            ack,
            closure,
            fill,
            pending,
            extra: ExtraFlag::None,
        }
    }

    const fn with_extra(mut self, extra: ExtraFlag) -> Self {
        self.extra = extra;
        self
    }

    fn label(self) -> String {
        let ack = match self.ack {
            AckState::Unacknowledged => "Unack",
            AckState::Acknowledged => "Ack",
        };
        let closure = match self.closure {
            ClosureState::Open => "Open",
            ClosureState::Canceled => "Canceled",
            ClosureState::Rejected => "Rejected",
            ClosureState::Expired => "Expired",
        };
        let fill = match self.fill {
            FillBucket::Unfilled => "Unfilled",
            FillBucket::Partial => "Partial",
            FillBucket::Filled => "Filled",
        };
        let pending = match self.pending {
            PendingSlot::None => "NoPend",
            PendingSlot::Cancel => "PendCxl",
            PendingSlot::Replace => "PendRpl",
            PendingSlot::Both => "PendBoth",
        };
        match self.extra {
            ExtraFlag::None => format!("{ack}/{closure}/{fill}/{pending}"),
            ExtraFlag::Triggered => format!("{ack}/{closure}/{fill}/{pending}/Triggered"),
            ExtraFlag::LocalClosure => format!("{ack}/{closure}(Local)/{fill}/{pending}"),
            ExtraFlag::HistIncomplete => format!("{ack}/{closure}/{fill}/{pending}/HistIncomp"),
            ExtraFlag::NeedsReconcile => format!("{ack}/{closure}/{fill}/{pending}/NeedsRec"),
        }
    }
}

fn fill_bucket(cum: Qty, order_qty: Qty) -> FillBucket {
    if cum.mantissa() == 0 {
        FillBucket::Unfilled
    } else if cum.mantissa() < order_qty.mantissa() {
        FillBucket::Partial
    } else {
        FillBucket::Filled
    }
}

fn pending_slot(has_cxl: bool, has_rpl: bool) -> PendingSlot {
    match (has_cxl, has_rpl) {
        (false, false) => PendingSlot::None,
        (true, false) => PendingSlot::Cancel,
        (false, true) => PendingSlot::Replace,
        (true, true) => PendingSlot::Both,
    }
}

fn ord_status_code(s: OrdStatus) -> &'static str {
    match s {
        OrdStatus::PendingNew => "PendingNew",
        OrdStatus::New => "New",
        OrdStatus::PartiallyFilled => "PartFilled",
        OrdStatus::Filled => "Filled",
        OrdStatus::PendingCancel => "PendCxl",
        OrdStatus::PendingReplace => "PendRpl",
        OrdStatus::Canceled => "Canceled",
        OrdStatus::Rejected => "Rejected",
        OrdStatus::Expired => "Expired",
    }
}

fn venue_output_name(o: &VenueOutput) -> &'static str {
    match o {
        VenueOutput::EmitExecReport { .. } => "EmitExecReport",
        VenueOutput::EmitCancelReject { .. } => "EmitCancelReject",
        VenueOutput::ScheduleTimer { .. } => "ScheduleTimer",
        VenueOutput::CancelTimer { .. } => "CancelTimer",
        VenueOutput::OrderStaged { .. } => "OrderStaged",
        VenueOutput::RequestStaged { .. } => "RequestStaged",
        VenueOutput::StopTriggered { .. } => "StopTriggered",
        VenueOutput::ExpiryDue { .. } => "ExpiryDue",
        VenueOutput::OrderImported { .. } => "OrderImported",
        VenueOutput::OrderPurged { .. } => "OrderPurged",
        _ => "UnknownVenueOutput",
    }
}

fn client_output_name(o: &ClientOutput) -> &'static str {
    match o {
        ClientOutput::SendNewOrder { .. } => "SendNewOrder",
        ClientOutput::SendCancelRequest { .. } => "SendCancelRequest",
        ClientOutput::SendReplaceRequest { .. } => "SendReplaceRequest",
        ClientOutput::ScheduleTimer { .. } => "ScheduleTimer",
        ClientOutput::CancelTimer { .. } => "CancelTimer",
        ClientOutput::QueryOrder { .. } => "QueryOrder",
        ClientOutput::OrderAcked { .. } => "OrderAcked",
        ClientOutput::ExecutionApplied { .. } => "ExecutionApplied",
        ClientOutput::ExecutionBusted { .. } => "ExecutionBusted",
        ClientOutput::ExecutionCorrected { .. } => "ExecutionCorrected",
        ClientOutput::LevelAdjusted { .. } => "LevelAdjusted",
        ClientOutput::TermsConverged { .. } => "TermsConverged",
        ClientOutput::LocalClosureReversed { .. } => "LocalClosureReversed",
        ClientOutput::OrderClosed { .. } => "OrderClosed",
        ClientOutput::OrderAdopted { .. } => "OrderAdopted",
        ClientOutput::OrderPurged { .. } => "OrderPurged",
        ClientOutput::Overfill { .. } => "Overfill",
        ClientOutput::Gap { .. } => "Gap",
        ClientOutput::UnsupportedStatus { .. } => "UnsupportedStatus",
        ClientOutput::NumericOverflow { .. } => "NumericOverflow",
        ClientOutput::ReconciliationRequired { .. } => "ReconciliationRequired",
        ClientOutput::LateFillAfterClose { .. } => "LateFillAfterClose",
        ClientOutput::AliasCapacityExceeded { .. } => "AliasCapacityExceeded",
        ClientOutput::AliasCollision { .. } => "AliasCollision",
        ClientOutput::UnknownExecInst { .. } => "UnknownExecInst",
        ClientOutput::AllOrNonePartialClosure { .. } => "AllOrNonePartialClosure",
        ClientOutput::InvalidTermsForOrdType { .. } => "InvalidTermsForOrdType",
        _ => "UnknownClientOutput",
    }
}

fn outcome_label(o: Outcome) -> String {
    match o {
        Outcome::Applied => "Applied".to_string(),
        Outcome::Ignored(r) => format!("Ignored({r:?})"),
        Outcome::Uncertain(r) => format!("Uncertain({r:?})"),
        other => format!("{other:?}"),
    }
}

fn err_variant_name(e: &OrdstateError) -> String {
    let dbg = format!("{e:?}");
    // Extract `Outer(Inner)` or `Outer(Inner { ... })` cleanly as `Outer::Inner`.
    if let Some((outer, rest)) = dbg.split_once('(') {
        let inner = rest.split(['(', '{', ' ', ')']).next().unwrap_or("").trim();
        if !inner.is_empty() {
            return format!("{outer}::{inner}");
        }
        return outer.to_string();
    }
    dbg
}

// ============================================================================
// Reachable abstract states (16 canonical product states across all 4 closures)
// ============================================================================

const BASE_STATES: &[AbstractState] = &[
    AbstractState::new(
        AckState::Unacknowledged,
        ClosureState::Open,
        FillBucket::Unfilled,
        PendingSlot::None,
    ),
    AbstractState::new(
        AckState::Unacknowledged,
        ClosureState::Open,
        FillBucket::Unfilled,
        PendingSlot::Cancel,
    ),
    AbstractState::new(
        AckState::Unacknowledged,
        ClosureState::Rejected,
        FillBucket::Unfilled,
        PendingSlot::None,
    ),
    AbstractState::new(
        AckState::Acknowledged,
        ClosureState::Open,
        FillBucket::Unfilled,
        PendingSlot::None,
    ),
    AbstractState::new(
        AckState::Acknowledged,
        ClosureState::Open,
        FillBucket::Unfilled,
        PendingSlot::Cancel,
    ),
    AbstractState::new(
        AckState::Acknowledged,
        ClosureState::Open,
        FillBucket::Unfilled,
        PendingSlot::Replace,
    ),
    AbstractState::new(
        AckState::Acknowledged,
        ClosureState::Open,
        FillBucket::Unfilled,
        PendingSlot::Both,
    ),
    AbstractState::new(
        AckState::Acknowledged,
        ClosureState::Open,
        FillBucket::Partial,
        PendingSlot::None,
    ),
    AbstractState::new(
        AckState::Acknowledged,
        ClosureState::Open,
        FillBucket::Partial,
        PendingSlot::Cancel,
    ),
    AbstractState::new(
        AckState::Acknowledged,
        ClosureState::Open,
        FillBucket::Partial,
        PendingSlot::Replace,
    ),
    AbstractState::new(
        AckState::Acknowledged,
        ClosureState::Open,
        FillBucket::Partial,
        PendingSlot::Both,
    ),
    AbstractState::new(
        AckState::Acknowledged,
        ClosureState::Open,
        FillBucket::Filled,
        PendingSlot::None,
    ),
    AbstractState::new(
        AckState::Acknowledged,
        ClosureState::Canceled,
        FillBucket::Unfilled,
        PendingSlot::None,
    ),
    AbstractState::new(
        AckState::Acknowledged,
        ClosureState::Canceled,
        FillBucket::Partial,
        PendingSlot::None,
    ),
    AbstractState::new(
        AckState::Acknowledged,
        ClosureState::Expired,
        FillBucket::Unfilled,
        PendingSlot::None,
    ),
    AbstractState::new(
        AckState::Acknowledged,
        ClosureState::Expired,
        FillBucket::Partial,
        PendingSlot::None,
    ),
];

fn venue_states() -> Vec<AbstractState> {
    let mut s = BASE_STATES.to_vec();
    s.push(
        AbstractState::new(
            AckState::Acknowledged,
            ClosureState::Open,
            FillBucket::Unfilled,
            PendingSlot::None,
        )
        .with_extra(ExtraFlag::Triggered),
    );
    s
}

fn client_states() -> Vec<AbstractState> {
    let mut s = BASE_STATES.to_vec();
    s.push(
        AbstractState::new(
            AckState::Unacknowledged,
            ClosureState::Rejected,
            FillBucket::Unfilled,
            PendingSlot::None,
        )
        .with_extra(ExtraFlag::LocalClosure),
    );
    s.push(
        AbstractState::new(
            AckState::Acknowledged,
            ClosureState::Open,
            FillBucket::Partial,
            PendingSlot::None,
        )
        .with_extra(ExtraFlag::HistIncomplete),
    );
    s.push(
        AbstractState::new(
            AckState::Acknowledged,
            ClosureState::Open,
            FillBucket::Unfilled,
            PendingSlot::None,
        )
        .with_extra(ExtraFlag::NeedsReconcile),
    );
    s
}

// ============================================================================
// Venue builder & 17 input variants
// ============================================================================

fn build_venue_in_state(target: AbstractState) -> (VenueRegistry, OrderKey) {
    let cfg = RegistryConfig::for_orders(16, [0x42; 16]);
    let mut reg = VenueRegistry::try_new(cfg).expect("venue registry");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];

    // Use StopLimit + Day so EngineTriggerStop and VenueTimer/EngineExpire are exercisable too.
    let res = reg
        .apply(
            VenueInput::ClientNewOrder {
                cl_ord_id: cid("C1"),
                report_exec_id: eid("E_NEW_REJ"),
                instrument_id: inst("AAPL"),
                side: Side::Buy,
                ord_type: OrdType::StopLimit,
                tif: TimeInForce::Day,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: q(10),
                limit_px: Some(px(10000)),
                stop_px: Some(px(9900)),
                expire_at: Some(ts(1000)),
                exec_inst: ExecInstFlags::NONE,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                user_data: UserData(0),
                ts: ts(10),
            },
            &mut buf,
        )
        .expect("stage new");
    let key = res.key.expect("key");

    if target.ack == AckState::Unacknowledged {
        if target.closure == ClosureState::Rejected {
            let _ = reg
                .apply(
                    VenueInput::EngineRejectNew {
                        key,
                        exec_id: eid("E_REJ"),
                        reason: OrdRejReason::Other,
                        venue_code: 1,
                        ts: ts(20),
                    },
                    &mut buf,
                )
                .expect("reject new");
        } else if target.pending == PendingSlot::Cancel {
            let _ = reg
                .apply(
                    VenueInput::ClientCancelRequest {
                        cl_ord_id: cid("C_CXL"),
                        orig_cl_ord_id: cid("C1"),
                        report_exec_id: eid("E_PCXL"),
                        ts: ts(20),
                    },
                    &mut buf,
                )
                .expect("pend cancel");
        }
        let view = reg.get_order(key).expect("view exists");
        let got = AbstractState::new(
            view.ack,
            view.closure,
            fill_bucket(view.cum_executed, view.order_qty),
            pending_slot(view.has_pending_cancel, view.has_pending_replace),
        );
        assert_eq!(got, target, "venue builder state mismatch");
        reg.check_invariants().expect("venue pre-invariants");
        return (reg, key);
    }

    // Acknowledge
    let _ = reg
        .apply(
            VenueInput::EngineAcceptNew {
                key,
                exec_id: eid("E_ACK"),
                venue_order_id: vid("V1"),
                ts: ts(20),
            },
            &mut buf,
        )
        .expect("accept new");

    if target.extra == ExtraFlag::Triggered {
        let _ = reg
            .apply(
                VenueInput::EngineTriggerStop {
                    key,
                    exec_id: None,
                    triggered_stop_px: None,
                    activated_limit_px: None,
                    ts: ts(25),
                },
                &mut buf,
            )
            .expect("trigger stop");
    }

    // Fill bucket
    match target.fill {
        FillBucket::Unfilled => {}
        FillBucket::Partial => {
            let _ = reg
                .apply(
                    VenueInput::EngineTriggerStop {
                        key,
                        exec_id: None,
                        triggered_stop_px: None,
                        activated_limit_px: None,
                        ts: ts(25),
                    },
                    &mut buf,
                )
                .expect("trigger stop");
            let _ = reg
                .apply(
                    VenueInput::EngineFill {
                        key,
                        exec_id: eid("E_FILL1"),
                        last_qty: nzq(4),
                        last_px: px(10000),
                        ts: ts(30),
                    },
                    &mut buf,
                )
                .expect("partial fill");
        }
        FillBucket::Filled => {
            let _ = reg
                .apply(
                    VenueInput::EngineTriggerStop {
                        key,
                        exec_id: None,
                        triggered_stop_px: None,
                        activated_limit_px: None,
                        ts: ts(25),
                    },
                    &mut buf,
                )
                .expect("trigger stop");
            let _ = reg
                .apply(
                    VenueInput::EngineFill {
                        key,
                        exec_id: eid("E_FILL1"),
                        last_qty: nzq(10),
                        last_px: px(10000),
                        ts: ts(30),
                    },
                    &mut buf,
                )
                .expect("full fill");
        }
    }

    // Closure
    match target.closure {
        ClosureState::Open => {}
        ClosureState::Canceled => {
            let _ = reg
                .apply(
                    VenueInput::EngineAcceptCancel {
                        key,
                        exec_id: eid("E_CXL"),
                        req_cl_ord_id: None,
                        ts: ts(40),
                    },
                    &mut buf,
                )
                .expect("cancel");
        }
        ClosureState::Expired => {
            let _ = reg
                .apply(
                    VenueInput::EngineExpire {
                        key,
                        exec_id: eid("E_EXP"),
                        expected_deadline_rev: None,
                        ts: ts(40),
                    },
                    &mut buf,
                )
                .expect("expire");
        }
        ClosureState::Rejected => unreachable!(),
    }

    // Pending slots (only on Open + non-Filled)
    match target.pending {
        PendingSlot::None => {}
        PendingSlot::Cancel => {
            let _ = reg
                .apply(
                    VenueInput::ClientCancelRequest {
                        cl_ord_id: cid("C_CXL"),
                        orig_cl_ord_id: cid("C1"),
                        report_exec_id: eid("E_PCXL"),
                        ts: ts(50),
                    },
                    &mut buf,
                )
                .expect("pend cancel");
        }
        PendingSlot::Replace => {
            let _ = reg
                .apply(
                    VenueInput::ClientReplaceRequest {
                        cl_ord_id: cid("C_RPL"),
                        orig_cl_ord_id: cid("C1"),
                        report_exec_id: eid("E_PRPL"),
                        new_qty: q(12),
                        new_limit_px: FieldUpdate::Set(px(10100)),
                        new_stop_px: FieldUpdate::Set(px(9900)),
                        new_expire_at: FieldUpdate::Set(ts(2000)),
                        new_display_qty: FieldUpdate::Keep,
                        new_min_qty: FieldUpdate::Keep,
                        new_price_spec: FieldUpdate::Keep,
                        ts: ts(50),
                    },
                    &mut buf,
                )
                .expect("pend replace");
        }
        PendingSlot::Both => {
            let _ = reg
                .apply(
                    VenueInput::ClientReplaceRequest {
                        cl_ord_id: cid("C_RPL"),
                        orig_cl_ord_id: cid("C1"),
                        report_exec_id: eid("E_PRPL"),
                        new_qty: q(12),
                        new_limit_px: FieldUpdate::Set(px(10100)),
                        new_stop_px: FieldUpdate::Set(px(9900)),
                        new_expire_at: FieldUpdate::Set(ts(2000)),
                        new_display_qty: FieldUpdate::Keep,
                        new_min_qty: FieldUpdate::Keep,
                        new_price_spec: FieldUpdate::Keep,
                        ts: ts(50),
                    },
                    &mut buf,
                )
                .expect("pend replace");
            let _ = reg
                .apply(
                    VenueInput::ClientCancelRequest {
                        cl_ord_id: cid("C_CXL"),
                        orig_cl_ord_id: cid("C1"),
                        report_exec_id: eid("E_PCXL"),
                        ts: ts(55),
                    },
                    &mut buf,
                )
                .expect("pend cancel alongside replace");
        }
    }

    let view = reg.get_order(key).expect("view exists");
    let got = AbstractState::new(
        view.ack,
        view.closure,
        fill_bucket(view.cum_executed, view.order_qty),
        pending_slot(view.has_pending_cancel, view.has_pending_replace),
    )
    .with_extra(
        if target.extra == ExtraFlag::Triggered && view.is_triggered {
            ExtraFlag::Triggered
        } else {
            ExtraFlag::None
        },
    );
    assert_eq!(got, target, "venue builder state mismatch");
    reg.check_invariants().expect("venue pre-invariants");
    (reg, key)
}

fn venue_inputs_for(key: OrderKey, target: AbstractState) -> Vec<(&'static str, VenueInput)> {
    let cancel_req = if matches!(target.pending, PendingSlot::Cancel | PendingSlot::Both) {
        Some(cid("C_CXL"))
    } else {
        None
    };
    let cxl_rej_id = if matches!(target.pending, PendingSlot::Cancel | PendingSlot::Both) {
        cid("C_CXL")
    } else {
        cid("C_NOPE")
    };
    let rpl_req_id = if matches!(target.pending, PendingSlot::Replace | PendingSlot::Both) {
        cid("C_RPL")
    } else {
        cid("C_NOPE")
    };

    vec![
        (
            "ClientNewOrder",
            VenueInput::ClientNewOrder {
                cl_ord_id: cid("C_NEW2"),
                report_exec_id: eid("E_NEW2_REJ"),
                instrument_id: inst("AAPL"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: q(5),
                limit_px: Some(px(10000)),
                stop_px: None,
                expire_at: None,
                exec_inst: ExecInstFlags::NONE,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                user_data: UserData(0),
                ts: ts(100),
            },
        ),
        (
            "ClientCancelRequest",
            VenueInput::ClientCancelRequest {
                cl_ord_id: cid("C_CXL2"),
                orig_cl_ord_id: cid("C1"),
                report_exec_id: eid("E_CXL2"),
                ts: ts(100),
            },
        ),
        (
            "ClientReplaceRequest",
            VenueInput::ClientReplaceRequest {
                cl_ord_id: cid("C_RPL2"),
                orig_cl_ord_id: cid("C1"),
                report_exec_id: eid("E_RPL2"),
                new_qty: q(15),
                new_limit_px: FieldUpdate::Set(px(10200)),
                new_stop_px: FieldUpdate::Set(px(9950)),
                new_expire_at: FieldUpdate::Set(ts(2000)),
                new_display_qty: FieldUpdate::Keep,
                new_min_qty: FieldUpdate::Keep,
                new_price_spec: FieldUpdate::Keep,
                ts: ts(100),
            },
        ),
        (
            "EngineAcceptNew",
            VenueInput::EngineAcceptNew {
                key,
                exec_id: eid("E_T_ACK"),
                venue_order_id: vid("V_NEW"),
                ts: ts(100),
            },
        ),
        (
            "EngineRejectNew",
            VenueInput::EngineRejectNew {
                key,
                exec_id: eid("E_T_REJ"),
                reason: OrdRejReason::Other,
                venue_code: 9,
                ts: ts(100),
            },
        ),
        (
            "EngineAcceptCancel",
            VenueInput::EngineAcceptCancel {
                key,
                exec_id: eid("E_T_CXL"),
                req_cl_ord_id: cancel_req,
                ts: ts(100),
            },
        ),
        (
            "EngineRejectCancel",
            VenueInput::EngineRejectCancel {
                key,
                req_cl_ord_id: cxl_rej_id,
                reason: CxlRejReason::TooLateToCancel,
                venue_code: 1,
                ts: ts(100),
            },
        ),
        (
            "EngineAcceptReplace",
            VenueInput::EngineAcceptReplace {
                key,
                exec_id: eid("E_T_RPL"),
                req_cl_ord_id: rpl_req_id,
                new_venue_order_id: Some(vid("V2")),
                ts: ts(100),
            },
        ),
        (
            "EngineRejectReplace",
            VenueInput::EngineRejectReplace {
                key,
                req_cl_ord_id: rpl_req_id,
                reason: CxlRejReason::TooLateToCancel,
                venue_code: 2,
                ts: ts(100),
            },
        ),
        (
            "EngineFill",
            VenueInput::EngineFill {
                key,
                exec_id: eid("E_T_FILL"),
                last_qty: nzq(2),
                last_px: px(10000),
                ts: ts(100),
            },
        ),
        (
            "EngineBust",
            VenueInput::EngineBust {
                key,
                exec_id: eid("E_T_BUST"),
                exec_ref_id: eid("E_FILL1"),
                reopen: true,
                ts: ts(100),
            },
        ),
        (
            "EngineCorrect",
            VenueInput::EngineCorrect {
                key,
                exec_id: eid("E_T_CORR"),
                exec_ref_id: eid("E_FILL1"),
                new_qty: nzq(3),
                new_px: px(10050),
                reopen: true,
                ts: ts(100),
            },
        ),
        (
            "EngineTriggerStop",
            VenueInput::EngineTriggerStop {
                key,
                exec_id: None,
                triggered_stop_px: None,
                activated_limit_px: None,
                ts: ts(100),
            },
        ),
        (
            "EngineRestate",
            VenueInput::EngineRestate {
                key,
                exec_id: eid("E_T_RST"),
                reason: ExecRestatementReason::BrokerOption,
                restate_rev: 1,
                new_stop_px: px(10100),
                ts: ts(100),
            },
        ),
        (
            "EngineExpire",
            VenueInput::EngineExpire {
                key,
                exec_id: eid("E_T_EXP"),
                expected_deadline_rev: None,
                ts: ts(100),
            },
        ),
        (
            "VenueTimer",
            VenueInput::VenueTimer {
                key,
                deadline_rev: DeadlineRev::new(1),
                now: ts(1500),
            },
        ),
        (
            "VenueImportOrder",
            VenueInput::VenueImportOrder {
                snapshot: VenueOrderSnapshot {
                    instrument_id: inst("MSFT"),
                    active_cl_ord_id: cid("C_IMP"),
                    active_venue_order_id: Some(vid("V_IMP")),
                    ack: AckState::Acknowledged,
                    closure: ClosureState::Open,
                    side: Side::Sell,
                    ord_type: OrdType::Limit,
                    tif: TimeInForce::Gtc,
                    is_triggered: false,
                    term_price_scale: 2,
                    term_qty_scale: 0,
                    order_qty: nzq(5),
                    limit_px: Some(px(20000)),
                    stop_px: None,
                    cum_executed: q(0),
                    notional: RawNotional::ZERO,
                    expire_at: None,
                    deadline_rev: DeadlineRev::new(1),
                    exec_inst: ExecInstFlags::NONE,
                    display_qty: None,
                    min_qty: None,
                    price_spec: PriceSpec::None,
                    last_restate_rev: 0,
                    user_data: UserData(0),
                    pending_cancel: None,
                    pending_replace: None,
                },
                ts: ts(100),
            },
        ),
        (
            "VenuePurge",
            VenueInput::VenuePurge {
                key,
                confirm_discard_history: true,
                ts: ts(100),
            },
        ),
    ]
}

// ============================================================================
// Client builder & 20 input variants
// ============================================================================

fn build_client_in_state(target: AbstractState) -> (ClientRegistry, OrderKey) {
    let cfg = RegistryConfig::for_orders(16, [0x42; 16]);
    let mut reg = ClientRegistry::try_new(cfg).expect("client registry");
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];

    let res = reg
        .apply(
            ClientInput::SendNew {
                cl_ord_id: cid("C1"),
                instrument_id: inst("AAPL"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Day,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: nzq(10),
                limit_px: Some(px(10000)),
                stop_px: None,
                expire_at: Some(ts(1000)),
                exec_inst: ExecInstFlags::NONE,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                user_data: UserData(0),
                ts: ts(10),
            },
            &mut buf,
        )
        .expect("send new");
    let key = res.key.expect("key");

    if target.ack == AckState::Unacknowledged {
        if target.extra == ExtraFlag::LocalClosure {
            let _ = reg
                .apply(
                    ClientInput::SendFailed {
                        req_cl_ord_id: cid("C1"),
                        reason: LocalRejectReason::TransportDisconnected,
                        ts: ts(20),
                    },
                    &mut buf,
                )
                .expect("send failed local closure");
        } else if target.closure == ClosureState::Rejected {
            let _ = reg
                .apply(
                    ClientInput::OnRejectNew {
                        target: OrderRef::Key(key),
                        cl_ord_id: Some(cid("C1")),
                        venue_order_id: None,
                        obs_boundary: Some(ObsBoundary::try_new(1, 1).expect("ob")),
                        reason: OrdRejReason::Other,
                        venue_code: 1,
                        ts: ts(20),
                    },
                    &mut buf,
                )
                .expect("reject new");
        } else if target.pending == PendingSlot::Cancel {
            let _ = reg
                .apply(
                    ClientInput::SendCancel {
                        req_cl_ord_id: cid("C_CXL"),
                        target: OrderRef::Key(key),
                        ts: ts(20),
                    },
                    &mut buf,
                )
                .expect("send cancel");
        }
        let view = reg.get_order(key).expect("view exists");
        let got = AbstractState::new(
            view.ack,
            view.closure,
            fill_bucket(view.cum_executed, view.order_qty),
            pending_slot(view.has_pending_cancel, view.has_pending_replace),
        )
        .with_extra(
            if view.closure_source == Some(ClosureSource::LocalInference) {
                ExtraFlag::LocalClosure
            } else {
                ExtraFlag::None
            },
        );
        assert_eq!(got, target, "client builder state mismatch");
        reg.check_invariants().expect("client pre-invariants");
        return (reg, key);
    }

    let _ = reg
        .apply(
            ClientInput::OnAckNew {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C1")),
                venue_order_id: Some(vid("V1")),
                obs_boundary: Some(ObsBoundary::try_new(1, 1).expect("ob")),
                ts: ts(20),
            },
            &mut buf,
        )
        .expect("ack new");

    match target.fill {
        FillBucket::Unfilled => {}
        FillBucket::Partial => {
            let _ = reg
                .apply(
                    ClientInput::OnExecution {
                        target: OrderRef::Key(key),
                        cl_ord_id: Some(cid("C1")),
                        venue_order_id: Some(vid("V1")),
                        obs_boundary: Some(ObsBoundary::try_new(1, 2).expect("ob")),
                        exec_id: eid("E_FILL1"),
                        last_qty: nzq(4),
                        last_px: px(10000),
                        reported_cum: Some(q(4)),
                        reported_leaves: Some(q(6)),
                        reported_avg_px: Some(px(10000)),
                        reported_status: Some(ReportedStatus::new(b'1')),
                        alias_segment: None,
                        freshness_proven: false,
                        ts: ts(30),
                    },
                    &mut buf,
                )
                .expect("partial fill");
        }
        FillBucket::Filled => {
            let _ = reg
                .apply(
                    ClientInput::OnExecution {
                        target: OrderRef::Key(key),
                        cl_ord_id: Some(cid("C1")),
                        venue_order_id: Some(vid("V1")),
                        obs_boundary: Some(ObsBoundary::try_new(1, 2).expect("ob")),
                        exec_id: eid("E_FILL1"),
                        last_qty: nzq(10),
                        last_px: px(10000),
                        reported_cum: Some(q(10)),
                        reported_leaves: Some(q(0)),
                        reported_avg_px: Some(px(10000)),
                        reported_status: Some(ReportedStatus::new(b'2')),
                        alias_segment: None,
                        freshness_proven: false,
                        ts: ts(30),
                    },
                    &mut buf,
                )
                .expect("full fill");
        }
    }

    match target.closure {
        ClosureState::Open => {}
        ClosureState::Canceled => {
            let _ = reg
                .apply(
                    ClientInput::OnCanceled {
                        target: OrderRef::Key(key),
                        cl_ord_id: Some(cid("C1")),
                        venue_order_id: Some(vid("V1")),
                        obs_boundary: Some(ObsBoundary::try_new(1, 3).expect("ob")),
                        reported_cum: None,
                        reported_leaves: Some(q(0)),
                        reported_avg_px: None,
                        ts: ts(40),
                    },
                    &mut buf,
                )
                .expect("canceled");
        }
        ClosureState::Expired => {
            let _ = reg
                .apply(
                    ClientInput::OnExpired {
                        target: OrderRef::Key(key),
                        cl_ord_id: Some(cid("C1")),
                        venue_order_id: Some(vid("V1")),
                        obs_boundary: Some(ObsBoundary::try_new(1, 3).expect("ob")),
                        reported_cum: None,
                        ts: ts(40),
                    },
                    &mut buf,
                )
                .expect("expired");
        }
        ClosureState::Rejected => unreachable!(),
    }

    match target.pending {
        PendingSlot::None => {}
        PendingSlot::Cancel => {
            let _ = reg
                .apply(
                    ClientInput::SendCancel {
                        req_cl_ord_id: cid("C_CXL"),
                        target: OrderRef::Key(key),
                        ts: ts(50),
                    },
                    &mut buf,
                )
                .expect("send cancel");
        }
        PendingSlot::Replace => {
            let _ = reg
                .apply(
                    ClientInput::SendReplace {
                        req_cl_ord_id: cid("C_RPL"),
                        target: OrderRef::Key(key),
                        new_qty: nzq(12),
                        new_limit_px: FieldUpdate::Set(px(10100)),
                        new_stop_px: FieldUpdate::Keep,
                        new_expire_at: FieldUpdate::Set(ts(2000)),
                        new_display_qty: FieldUpdate::Keep,
                        new_min_qty: FieldUpdate::Keep,
                        new_price_spec: FieldUpdate::Keep,
                        ts: ts(50),
                    },
                    &mut buf,
                )
                .expect("send replace");
        }
        PendingSlot::Both => {
            let _ = reg
                .apply(
                    ClientInput::SendReplace {
                        req_cl_ord_id: cid("C_RPL"),
                        target: OrderRef::Key(key),
                        new_qty: nzq(12),
                        new_limit_px: FieldUpdate::Set(px(10100)),
                        new_stop_px: FieldUpdate::Keep,
                        new_expire_at: FieldUpdate::Set(ts(2000)),
                        new_display_qty: FieldUpdate::Keep,
                        new_min_qty: FieldUpdate::Keep,
                        new_price_spec: FieldUpdate::Keep,
                        ts: ts(50),
                    },
                    &mut buf,
                )
                .expect("send replace");
            let _ = reg
                .apply(
                    ClientInput::SendCancel {
                        req_cl_ord_id: cid("C_CXL"),
                        target: OrderRef::Key(key),
                        ts: ts(55),
                    },
                    &mut buf,
                )
                .expect("send cancel alongside replace");
        }
    }

    if target.extra == ExtraFlag::HistIncomplete {
        let _ = reg
            .apply(
                ClientInput::OnOrderSnapshot {
                    target: OrderRef::Key(key),
                    cl_ord_id: Some(cid("C1")),
                    venue_order_id: Some(vid("V1")),
                    snapshot: OrderSnapshot {
                        side: Side::Buy,
                        ord_type: OrdType::Limit,
                        tif: TimeInForce::Day,
                        ack: AckState::Acknowledged,
                        closure: ClosureState::Open,
                        reported_status: Some(ReportedStatus::new(b'1')),
                        order_qty: nzq(10),
                        limit_px: Some(px(10000)),
                        stop_px: None,
                        expire_at: Some(ts(1000)),
                        is_triggered: false,
                        exec_inst: ExecInstFlags::NONE,
                        display_qty: None,
                        min_qty: None,
                        price_spec: PriceSpec::None,
                        cum_qty: q(4),
                        leaves_qty: Some(q(6)),
                        avg_px: Some(px(10000)),
                        obs_boundary: Some(ObsBoundary::try_new(1, 3).expect("ob")),
                    },
                    authoritative: true,
                    cutover_proven: true,
                    resolved_cancel_req_id: None,
                    resolved_replace_req_id: None,
                    ts: ts(60),
                },
                &mut buf,
            )
            .expect("snapshot for history_incomplete");
    } else if target.extra == ExtraFlag::NeedsReconcile {
        let _ = reg
            .apply(
                ClientInput::OnTradeCancel {
                    target: OrderRef::Key(key),
                    cl_ord_id: Some(cid("C1")),
                    venue_order_id: Some(vid("V1")),
                    obs_boundary: Some(ObsBoundary::try_new(1, 3).expect("ob")),
                    exec_id: eid("E_UNK_BUST"),
                    exec_ref_id: eid("E_MISSING"),
                    rev_num: None,
                    reported_cum: None,
                    reported_leaves: None,
                    reported_status: None,
                    freshness_proven: false,
                    predecessor_proven: false,
                    ts: ts(60),
                },
                &mut buf,
            )
            .expect("unknown bust sets needs_reconciliation");
    }

    let view = reg.get_order(key).expect("view exists");
    let got_extra = if target.extra == ExtraFlag::HistIncomplete && view.history_incomplete {
        ExtraFlag::HistIncomplete
    } else if target.extra == ExtraFlag::NeedsReconcile && view.needs_reconciliation {
        ExtraFlag::NeedsReconcile
    } else {
        ExtraFlag::None
    };
    let got = AbstractState::new(
        view.ack,
        view.closure,
        fill_bucket(view.cum_accounted, view.order_qty),
        pending_slot(view.has_pending_cancel, view.has_pending_replace),
    )
    .with_extra(got_extra);
    assert_eq!(got, target, "client builder state mismatch");
    reg.check_invariants().expect("client pre-invariants");
    (reg, key)
}

fn client_inputs_for(key: OrderKey, target: AbstractState) -> Vec<(&'static str, ClientInput)> {
    let req_id_for_transport = match target.pending {
        PendingSlot::Cancel | PendingSlot::Both => cid("C_CXL"),
        PendingSlot::Replace => cid("C_RPL"),
        PendingSlot::None => cid("C1"),
    };
    let rpl_req = if matches!(target.pending, PendingSlot::Replace | PendingSlot::Both) {
        Some(cid("C_RPL"))
    } else {
        None
    };
    let cxl_rej_req = match target.pending {
        PendingSlot::Cancel | PendingSlot::Both => (cid("C_CXL"), CxlRejResponseTo::Cancel),
        PendingSlot::Replace => (cid("C_RPL"), CxlRejResponseTo::CancelReplace),
        PendingSlot::None => (cid("C_NOPE"), CxlRejResponseTo::Cancel),
    };
    let seq10 = Some(ObsBoundary::try_new(1, 10).expect("ob"));

    vec![
        (
            "SendNew",
            ClientInput::SendNew {
                cl_ord_id: cid("C_NEW2"),
                instrument_id: inst("AAPL"),
                side: Side::Buy,
                ord_type: OrdType::Limit,
                tif: TimeInForce::Gtc,
                term_price_scale: 2,
                term_qty_scale: 0,
                qty: nzq(5),
                limit_px: Some(px(10000)),
                stop_px: None,
                expire_at: None,
                exec_inst: ExecInstFlags::NONE,
                display_qty: None,
                min_qty: None,
                price_spec: PriceSpec::None,
                user_data: UserData(0),
                ts: ts(100),
            },
        ),
        (
            "SendCancel",
            ClientInput::SendCancel {
                req_cl_ord_id: cid("C_CXL2"),
                target: OrderRef::Key(key),
                ts: ts(100),
            },
        ),
        (
            "SendReplace",
            ClientInput::SendReplace {
                req_cl_ord_id: cid("C_RPL2"),
                target: OrderRef::Key(key),
                new_qty: nzq(15),
                new_limit_px: FieldUpdate::Set(px(10200)),
                new_stop_px: FieldUpdate::Keep,
                new_expire_at: FieldUpdate::Set(ts(2000)),
                new_display_qty: FieldUpdate::Keep,
                new_min_qty: FieldUpdate::Keep,
                new_price_spec: FieldUpdate::Keep,
                ts: ts(100),
            },
        ),
        (
            "SendFailed",
            ClientInput::SendFailed {
                req_cl_ord_id: req_id_for_transport,
                reason: LocalRejectReason::TransportDisconnected,
                ts: ts(100),
            },
        ),
        (
            "SendAmbiguous",
            ClientInput::SendAmbiguous {
                req_cl_ord_id: req_id_for_transport,
                ts: ts(100),
            },
        ),
        (
            "OrderNotFound",
            ClientInput::OrderNotFound {
                target: OrderRef::Key(key),
                req_cl_ord_id: cid("C1"),
                after_completed_send: true,
                obs_boundary: seq10,
                ts: ts(100),
            },
        ),
        (
            "OnAckNew",
            ClientInput::OnAckNew {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C1")),
                venue_order_id: Some(vid("V1")),
                obs_boundary: seq10,
                ts: ts(100),
            },
        ),
        (
            "OnRejectNew",
            ClientInput::OnRejectNew {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C1")),
                venue_order_id: None,
                obs_boundary: seq10,
                reason: OrdRejReason::Other,
                venue_code: 5,
                ts: ts(100),
            },
        ),
        (
            "OnExecution",
            ClientInput::OnExecution {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C1")),
                venue_order_id: Some(vid("V1")),
                obs_boundary: seq10,
                exec_id: eid("E_T_FILL"),
                last_qty: nzq(2),
                last_px: px(10000),
                reported_cum: None,
                reported_leaves: None,
                reported_avg_px: None,
                reported_status: None,
                alias_segment: None,
                freshness_proven: false,
                ts: ts(100),
            },
        ),
        (
            "OnCanceled",
            ClientInput::OnCanceled {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C1")),
                venue_order_id: Some(vid("V1")),
                obs_boundary: seq10,
                reported_cum: None,
                reported_leaves: Some(q(0)),
                reported_avg_px: None,
                ts: ts(100),
            },
        ),
        (
            "OnReplaced",
            ClientInput::OnReplaced {
                target: OrderRef::Key(key),
                cl_ord_id: rpl_req.or(Some(cid("C1"))),
                venue_order_id: Some(vid("V1")),
                obs_boundary: seq10,
                req_cl_ord_id: rpl_req,
                unsolicited: rpl_req.is_none(),
                new_venue_order_id: Some(vid("V2")),
                new_qty: nzq(12),
                new_limit_px: FieldUpdate::Set(px(10100)),
                new_stop_px: FieldUpdate::Keep,
                new_expire_at: FieldUpdate::Set(ts(2000)),
                new_display_qty: FieldUpdate::Keep,
                new_min_qty: FieldUpdate::Keep,
                new_price_spec: FieldUpdate::Keep,
                resets_cum_baseline: false,
                ts: ts(100),
            },
        ),
        (
            "OnExpired",
            ClientInput::OnExpired {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C1")),
                venue_order_id: Some(vid("V1")),
                obs_boundary: seq10,
                reported_cum: None,
                ts: ts(100),
            },
        ),
        (
            "OnCancelReject",
            ClientInput::OnCancelReject {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C1")),
                venue_order_id: Some(vid("V1")),
                obs_boundary: seq10,
                req_cl_ord_id: cxl_rej_req.0,
                response_to: cxl_rej_req.1,
                reason: CxlRejReason::TooLateToCancel,
                reported_status: None,
                venue_code: 1,
                ts: ts(100),
            },
        ),
        (
            "OnRestated",
            ClientInput::OnRestated {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C1")),
                venue_order_id: Some(vid("V1")),
                obs_boundary: seq10,
                restatement_reason: ExecRestatementReason::BrokerOption,
                triggered: false,
                new_qty: Some(nzq(8)),
                new_limit_px: Some(px(9950)),
                new_stop_px: None,
                new_display_qty: FieldUpdate::Keep,
                new_min_qty: FieldUpdate::Keep,
                new_price_spec: FieldUpdate::Keep,
                reported_status: None,
                ts: ts(100),
            },
        ),
        (
            "OnTradeCancel",
            ClientInput::OnTradeCancel {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C1")),
                venue_order_id: Some(vid("V1")),
                obs_boundary: seq10,
                exec_id: eid("E_T_BUST"),
                exec_ref_id: eid("E_FILL1"),
                rev_num: None,
                reported_cum: None,
                reported_leaves: None,
                reported_status: None,
                freshness_proven: false,
                predecessor_proven: false,
                ts: ts(100),
            },
        ),
        (
            "OnTradeCorrect",
            ClientInput::OnTradeCorrect {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C1")),
                venue_order_id: Some(vid("V1")),
                obs_boundary: seq10,
                exec_id: eid("E_T_CORR"),
                exec_ref_id: eid("E_FILL1"),
                rev_num: None,
                new_qty: nzq(3),
                new_px: px(10050),
                reported_cum: None,
                reported_leaves: None,
                reported_status: None,
                freshness_proven: false,
                predecessor_proven: false,
                ts: ts(100),
            },
        ),
        (
            "OnOrderSnapshot",
            ClientInput::OnOrderSnapshot {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C1")),
                venue_order_id: Some(vid("V1")),
                snapshot: OrderSnapshot {
                    side: Side::Buy,
                    ord_type: OrdType::Limit,
                    tif: TimeInForce::Day,
                    ack: AckState::Acknowledged,
                    closure: ClosureState::Open,
                    reported_status: Some(ReportedStatus::new(b'0')),
                    order_qty: nzq(10),
                    limit_px: Some(px(10000)),
                    stop_px: None,
                    expire_at: Some(ts(1000)),
                    is_triggered: false,
                    exec_inst: ExecInstFlags::NONE,
                    display_qty: None,
                    min_qty: None,
                    price_spec: PriceSpec::None,
                    cum_qty: match target.fill {
                        FillBucket::Unfilled => q(0),
                        FillBucket::Partial => q(4),
                        FillBucket::Filled => q(10),
                    },
                    leaves_qty: None,
                    avg_px: None,
                    obs_boundary: seq10,
                },
                authoritative: true,
                cutover_proven: true,
                resolved_cancel_req_id: None,
                resolved_replace_req_id: None,
                ts: ts(100),
            },
        ),
        (
            "AdoptOrder",
            ClientInput::AdoptOrder {
                cl_ord_id: Some(cid("C_ADOPT")),
                venue_order_id: Some(vid("V_ADOPT")),
                instrument_id: inst("MSFT"),
                snapshot: OrderSnapshot {
                    side: Side::Sell,
                    ord_type: OrdType::Limit,
                    tif: TimeInForce::Gtc,
                    ack: AckState::Acknowledged,
                    closure: ClosureState::Open,
                    reported_status: Some(ReportedStatus::new(b'0')),
                    order_qty: nzq(5),
                    limit_px: Some(px(20000)),
                    stop_px: None,
                    expire_at: None,
                    is_triggered: false,
                    exec_inst: ExecInstFlags::NONE,
                    display_qty: None,
                    min_qty: None,
                    price_spec: PriceSpec::None,
                    cum_qty: q(0),
                    leaves_qty: Some(q(5)),
                    avg_px: None,
                    obs_boundary: seq10,
                },
                user_data: UserData(0),
                ts: ts(100),
            },
        ),
        (
            "ClientTimer",
            ClientInput::ClientTimer {
                key,
                deadline_rev: DeadlineRev::new(1),
                now: ts(1500),
            },
        ),
        (
            "ClientPurge",
            ClientInput::ClientPurge {
                key,
                confirm_discard_history: true,
                ts: ts(100),
            },
        ),
    ]
}

fn generate_markdown() -> String {
    let mut out = String::new();
    writeln!(out, "# `ordstate` State Transition Tables").unwrap();
    writeln!(out).unwrap();
    writeln!(
        out,
        "This file is generated directly by `ordstate-core/tests/transition_tables.rs` and checked for zero diff in CI (`make transitions-check`)."
    )
    .unwrap();
    writeln!(
        out,
        "Every cell executes the real `VenueRegistry::apply` or `ClientRegistry::apply`, verifies `check_invariants()`, verifies `OrdStatus` projection totality, and verifies the bounded output budget (`<= {MAX_OUTPUTS_PER_CALL}` outputs, `<= {MAX_ARENA_BYTES_PER_CALL}` arena bytes)."
    )
    .unwrap();
    writeln!(out).unwrap();

    // Venue table
    let v_states = venue_states();
    writeln!(
        out,
        "## Venue Transitions ({} states x 18 inputs = {} transitions)",
        v_states.len(),
        v_states.len() * 18
    )
    .unwrap();
    writeln!(out).unwrap();
    writeln!(out, "| Pre-State | Input | Result | Post-State | Outputs |").unwrap();
    writeln!(out, "|---|---|---|---|---|").unwrap();

    for &state in &v_states {
        let (_, probe_key) = build_venue_in_state(state);
        let inputs = venue_inputs_for(probe_key, state);
        assert_eq!(inputs.len(), 18, "must cover all 18 VenueInput variants");

        for (input_name, input) in inputs {
            let (mut reg, key) = build_venue_in_state(state);
            let mut buf = [None; MAX_OUTPUTS_PER_CALL];
            let res = reg.apply(input, &mut buf);
            reg.check_invariants()
                .expect("venue post-transition invariants");

            let (result_str, post_str, outputs_str) = match res {
                Ok(apply_res) => {
                    assert!(
                        apply_res.outputs_written <= MAX_OUTPUTS_PER_CALL,
                        "venue output count exceeded"
                    );
                    let arena_total: usize = buf[..apply_res.outputs_written]
                        .iter()
                        .flatten()
                        .map(VenueOutput::arena_bytes)
                        .sum();
                    assert!(
                        arena_total <= MAX_ARENA_BYTES_PER_CALL,
                        "venue arena budget exceeded"
                    );
                    let names: Vec<&'static str> = buf[..apply_res.outputs_written]
                        .iter()
                        .flatten()
                        .map(venue_output_name)
                        .collect();
                    let outs = if names.is_empty() {
                        "-".to_string()
                    } else {
                        names.join(", ")
                    };
                    let post = match reg.get_order(key) {
                        Ok(v) => {
                            let projected = project_ord_status(
                                v.ack,
                                v.closure,
                                v.has_pending_cancel,
                                v.has_pending_replace,
                                RawQty(v.cum_executed.mantissa()),
                                RawQty(v.leaves_qty.mantissa()),
                            );
                            assert_eq!(projected, v.ord_status, "venue projection mismatch");
                            let post_abs = AbstractState::new(
                                v.ack,
                                v.closure,
                                fill_bucket(v.cum_executed, v.order_qty),
                                pending_slot(v.has_pending_cancel, v.has_pending_replace),
                            );
                            format!("`{}` (`{}`)", post_abs.label(), ord_status_code(projected))
                        }
                        Err(_) => "`Purged`".to_string(),
                    };
                    (
                        format!("`{}`", outcome_label(apply_res.outcome)),
                        post,
                        outs,
                    )
                }
                Err(err) => (
                    format!("`Err({})`", err_variant_name(&err)),
                    "-".to_string(),
                    "-".to_string(),
                ),
            };

            writeln!(
                out,
                "| `{}` | `{}` | {} | {} | {} |",
                state.label(),
                input_name,
                result_str,
                post_str,
                outputs_str
            )
            .unwrap();
        }
    }

    writeln!(out).unwrap();

    // TrailingStopLimit order-class table (Untriggered vs Triggered)
    writeln!(
        out,
        "## Venue TrailingStopLimit Transitions (3 states x 5 inputs = 15 transitions)"
    )
    .unwrap();
    writeln!(out).unwrap();
    writeln!(out, "| Pre-State | Input | Result | Post-State | Outputs |").unwrap();
    writeln!(out, "|---|---|---|---|---|").unwrap();

    let build_tsl = |phase: u8| -> (VenueRegistry, OrderKey) {
        let mut reg =
            VenueRegistry::try_new(RegistryConfig::for_orders(8, [0x77; 16])).expect("reg");
        let mut buf = [None; MAX_OUTPUTS_PER_CALL];
        let k = reg
            .apply(
                VenueInput::ClientNewOrder {
                    cl_ord_id: cid("TSL0"),
                    report_exec_id: eid("R_TSL0"),
                    instrument_id: inst("NVDA"),
                    side: Side::Sell,
                    ord_type: OrdType::TrailingStopLimit,
                    tif: TimeInForce::Gtc,
                    term_price_scale: 2,
                    term_qty_scale: 0,
                    qty: q(10),
                    limit_px: None,
                    stop_px: None,
                    expire_at: None,
                    exec_inst: ExecInstFlags::NONE,
                    display_qty: None,
                    min_qty: None,
                    price_spec: PriceSpec::Trail(TrailSpec {
                        offset: TrailOffset::Bps(100),
                        limit_offset: Some(px(-50)),
                    }),
                    user_data: UserData(0),
                    ts: ts(1),
                },
                &mut buf,
            )
            .expect("new tsl")
            .key
            .expect("k");
        if phase >= 1 {
            let _ = reg
                .apply(
                    VenueInput::EngineAcceptNew {
                        key: k,
                        exec_id: eid("A_TSL0"),
                        venue_order_id: vid("V_TSL0"),
                        ts: ts(2),
                    },
                    &mut buf,
                )
                .expect("ack tsl");
            let _ = reg
                .apply(
                    VenueInput::EngineRestate {
                        key: k,
                        exec_id: eid("RS_TSL1"),
                        reason: ExecRestatementReason::BrokerOption,
                        restate_rev: 1,
                        new_stop_px: px(10000),
                        ts: ts(3),
                    },
                    &mut buf,
                )
                .expect("restate 1");
        }
        if phase >= 2 {
            let _ = reg
                .apply(
                    VenueInput::EngineTriggerStop {
                        key: k,
                        exec_id: Some(eid("TR_TSL0")),
                        triggered_stop_px: Some(px(10000)),
                        activated_limit_px: Some(px(9950)),
                        ts: ts(4),
                    },
                    &mut buf,
                )
                .expect("trigger tsl");
        }
        (reg, k)
    };

    for (phase, label) in [
        (0u8, "TSL/Unack/Open/Untriggered"),
        (1u8, "TSL/Ack/Open/Untriggered(rev=1)"),
        (2u8, "TSL/Ack/Open/Triggered(rev=1)"),
    ] {
        let (_, k_probe) = build_tsl(phase);
        let tsl_inputs = vec![
            (
                "EngineRestate(rev=1,stale)",
                VenueInput::EngineRestate {
                    key: k_probe,
                    exec_id: eid("RS_STALE"),
                    reason: ExecRestatementReason::BrokerOption,
                    restate_rev: 1,
                    new_stop_px: px(9900),
                    ts: ts(10),
                },
            ),
            (
                "EngineRestate(rev=2,fresh)",
                VenueInput::EngineRestate {
                    key: k_probe,
                    exec_id: eid("RS_FRESH"),
                    reason: ExecRestatementReason::BrokerOption,
                    restate_rev: 2,
                    new_stop_px: px(10200),
                    ts: ts(10),
                },
            ),
            (
                "EngineTriggerStop",
                VenueInput::EngineTriggerStop {
                    key: k_probe,
                    exec_id: Some(eid("TR_NOW")),
                    triggered_stop_px: Some(px(10000)),
                    activated_limit_px: Some(px(9950)),
                    ts: ts(10),
                },
            ),
            (
                "EngineFill",
                VenueInput::EngineFill {
                    key: k_probe,
                    exec_id: eid("F_TSL"),
                    last_qty: nzq(5),
                    last_px: px(9950),
                    ts: ts(10),
                },
            ),
            (
                "EngineAcceptCancel",
                VenueInput::EngineAcceptCancel {
                    key: k_probe,
                    exec_id: eid("C_TSL"),
                    req_cl_ord_id: None,
                    ts: ts(10),
                },
            ),
        ];
        for (in_name, inp) in tsl_inputs {
            let (mut reg, k) = build_tsl(phase);
            let mut buf = [None; MAX_OUTPUTS_PER_CALL];
            let res = reg.apply(inp, &mut buf);
            reg.check_invariants().expect("tsl invariants");
            let (result_str, post_str, outputs_str) = match res {
                Ok(ar) => {
                    let names: Vec<&'static str> = buf[..ar.outputs_written]
                        .iter()
                        .flatten()
                        .map(venue_output_name)
                        .collect();
                    let outs = if names.is_empty() {
                        "-".to_string()
                    } else {
                        names.join(", ")
                    };
                    let v = reg.get_order(k).expect("tsl view");
                    let post = format!(
                        "`trig={},rev={}` (`{}`)",
                        u8::from(v.is_triggered),
                        v.last_restate_rev,
                        ord_status_code(v.ord_status)
                    );
                    (format!("`{}`", outcome_label(ar.outcome)), post, outs)
                }
                Err(err) => (
                    format!("`Err({})`", err_variant_name(&err)),
                    "-".to_string(),
                    "-".to_string(),
                ),
            };
            writeln!(
                out,
                "| `{label}` | `{in_name}` | {result_str} | {post_str} | {outputs_str} |"
            )
            .unwrap();
        }
    }

    writeln!(out).unwrap();

    // Client table
    let c_states = client_states();
    writeln!(
        out,
        "## Client Transitions ({} states x 20 inputs = {} transitions)",
        c_states.len(),
        c_states.len() * 20
    )
    .unwrap();
    writeln!(out).unwrap();
    writeln!(out, "| Pre-State | Input | Result | Post-State | Outputs |").unwrap();
    writeln!(out, "|---|---|---|---|---|").unwrap();

    for &state in &c_states {
        let (_, probe_key) = build_client_in_state(state);
        let inputs = client_inputs_for(probe_key, state);
        assert_eq!(inputs.len(), 20, "must cover all 20 ClientInput variants");

        for (input_name, input) in inputs {
            let (mut reg, key) = build_client_in_state(state);
            let mut buf = [None; MAX_OUTPUTS_PER_CALL];
            let res = reg.apply(input, &mut buf);
            reg.check_invariants()
                .expect("client post-transition invariants");

            let (result_str, post_str, outputs_str) = match res {
                Ok(apply_res) => {
                    assert!(
                        apply_res.outputs_written <= MAX_OUTPUTS_PER_CALL,
                        "client output count exceeded"
                    );
                    let arena_total: usize = buf[..apply_res.outputs_written]
                        .iter()
                        .flatten()
                        .map(ClientOutput::arena_bytes)
                        .sum();
                    assert!(
                        arena_total <= MAX_ARENA_BYTES_PER_CALL,
                        "client arena budget exceeded"
                    );
                    let names: Vec<&'static str> = buf[..apply_res.outputs_written]
                        .iter()
                        .flatten()
                        .map(client_output_name)
                        .collect();
                    let outs = if names.is_empty() {
                        "-".to_string()
                    } else {
                        names.join(", ")
                    };
                    let post = match reg.get_order(key) {
                        Ok(v) => {
                            let projected = project_ord_status(
                                v.ack,
                                v.closure,
                                v.has_pending_cancel,
                                v.has_pending_replace,
                                RawQty(v.cum_accounted.mantissa().max(v.cum_reported.mantissa())),
                                RawQty(v.leaves_qty.mantissa()),
                            );
                            assert_eq!(projected, v.ord_status, "client projection mismatch");
                            let post_abs = AbstractState::new(
                                v.ack,
                                v.closure,
                                fill_bucket(v.cum_accounted, v.order_qty),
                                pending_slot(v.has_pending_cancel, v.has_pending_replace),
                            );
                            format!("`{}` (`{}`)", post_abs.label(), ord_status_code(projected))
                        }
                        Err(_) => "`Purged`".to_string(),
                    };
                    (
                        format!("`{}`", outcome_label(apply_res.outcome)),
                        post,
                        outs,
                    )
                }
                Err(err) => (
                    format!("`Err({})`", err_variant_name(&err)),
                    "-".to_string(),
                    "-".to_string(),
                ),
            };

            writeln!(
                out,
                "| `{}` | `{}` | {} | {} | {} |",
                state.label(),
                input_name,
                result_str,
                post_str,
                outputs_str
            )
            .unwrap();
        }
    }

    out
}

/// Independent hand-written expectations for critical transitions so regenerating
/// `docs/transitions.md` can never silently bless a behavioral regression.
#[test]
fn test_critical_transition_expectations() {
    let mut buf = [None; MAX_OUTPUTS_PER_CALL];

    // 1. Client bust without reported_cum must adjust cum_reported by delta -> New, leaves=10.
    let (mut reg, key) = build_client_in_state(AbstractState::new(
        AckState::Acknowledged,
        ClosureState::Open,
        FillBucket::Partial,
        PendingSlot::None,
    ));
    let r = reg
        .apply(
            ClientInput::OnTradeCancel {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C1")),
                venue_order_id: Some(vid("V1")),
                obs_boundary: Some(ObsBoundary::try_new(1, 10).expect("ob")),
                exec_id: eid("E_BUST_SPEC"),
                exec_ref_id: eid("E_FILL1"),
                rev_num: None,
                reported_cum: None,
                reported_leaves: None,
                reported_status: None,
                freshness_proven: false,
                predecessor_proven: false,
                ts: ts(100),
            },
            &mut buf,
        )
        .expect("bust");
    assert_eq!(r.outcome, Outcome::Applied);
    let v = reg.get_order(key).expect("v");
    assert_eq!(v.ord_status, OrdStatus::New);
    assert_eq!(v.cum_accounted.mantissa(), 0);
    assert_eq!(v.cum_reported.mantissa(), 0);
    assert_eq!(v.leaves_qty.mantissa(), 10);

    // 2. LocalInference closure is reversed by OnAckNew -> Open / New + LocalClosureReversed.
    let (mut reg, key) = build_client_in_state(
        AbstractState::new(
            AckState::Unacknowledged,
            ClosureState::Rejected,
            FillBucket::Unfilled,
            PendingSlot::None,
        )
        .with_extra(ExtraFlag::LocalClosure),
    );
    let r = reg
        .apply(
            ClientInput::OnAckNew {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C1")),
                venue_order_id: Some(vid("V1")),
                obs_boundary: Some(ObsBoundary::try_new(1, 10).expect("ob")),
                ts: ts(100),
            },
            &mut buf,
        )
        .expect("ack reverses local closure");
    assert_eq!(r.outcome, Outcome::Applied);
    assert_eq!(reg.get_order(key).expect("v").ord_status, OrdStatus::New);
    assert!(
        buf[..r.outputs_written]
            .iter()
            .flatten()
            .any(|o| matches!(o, ClientOutput::LocalClosureReversed { .. }))
    );

    // 3. Post-snapshot history_incomplete order rejects untrusted bust with UntrustedCorrectionBase.
    let (mut reg, key) = build_client_in_state(
        AbstractState::new(
            AckState::Acknowledged,
            ClosureState::Open,
            FillBucket::Partial,
            PendingSlot::None,
        )
        .with_extra(ExtraFlag::HistIncomplete),
    );
    let r = reg
        .apply(
            ClientInput::OnTradeCancel {
                target: OrderRef::Key(key),
                cl_ord_id: Some(cid("C1")),
                venue_order_id: Some(vid("V1")),
                obs_boundary: Some(ObsBoundary::try_new(1, 10).expect("ob")),
                exec_id: eid("E_BUST_POST_SNAP"),
                exec_ref_id: eid("E_FILL1"),
                rev_num: None,
                reported_cum: None,
                reported_leaves: None,
                reported_status: None,
                freshness_proven: false,
                predecessor_proven: false,
                ts: ts(100),
            },
            &mut buf,
        )
        .expect("untrusted bust");
    assert_eq!(
        r.outcome,
        Outcome::Uncertain(UncertainReason::UntrustedCorrectionBase)
    );
    assert_eq!(reg.get_order(key).expect("v").cum_accounted.mantissa(), 4);

    // 4. Venue untriggered StopLimit rejects EngineFill with StopNotTriggered; triggered accepts it.
    let (mut v_untrig, vk1) = build_venue_in_state(AbstractState::new(
        AckState::Acknowledged,
        ClosureState::Open,
        FillBucket::Unfilled,
        PendingSlot::None,
    ));
    let mut vbuf = [None; MAX_OUTPUTS_PER_CALL];
    let err = v_untrig
        .apply(
            VenueInput::EngineFill {
                key: vk1,
                exec_id: eid("EF_U"),
                last_qty: nzq(2),
                last_px: px(10000),
                ts: ts(100),
            },
            &mut vbuf,
        )
        .expect_err("untriggered stop must reject fill");
    assert_eq!(err_variant_name(&err), "Transition::StopNotTriggered");

    let (mut v_trig, vk2) = build_venue_in_state(
        AbstractState::new(
            AckState::Acknowledged,
            ClosureState::Open,
            FillBucket::Unfilled,
            PendingSlot::None,
        )
        .with_extra(ExtraFlag::Triggered),
    );
    let ok = v_trig
        .apply(
            VenueInput::EngineFill {
                key: vk2,
                exec_id: eid("EF_T"),
                last_qty: nzq(2),
                last_px: px(10000),
                ts: ts(100),
            },
            &mut vbuf,
        )
        .expect("triggered stop must accept fill");
    assert_eq!(ok.outcome, Outcome::Applied);
    assert_eq!(
        v_trig.get_order(vk2).expect("v").ord_status,
        OrdStatus::PartiallyFilled
    );
}

#[test]
fn transition_tables_match_docs() {
    let generated = generate_markdown();
    let docs_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("docs")
        .join("transitions.md");

    if std::env::var("ORDSTATE_UPDATE_TRANSITIONS").as_deref() == Ok("1") {
        std::fs::write(&docs_path, &generated).expect("write docs/transitions.md");
        return;
    }

    let existing = std::fs::read_to_string(&docs_path)
        .expect("docs/transitions.md must exist; run `make transitions-gen`");
    assert_eq!(
        existing, generated,
        "docs/transitions.md is out of date; run `make transitions-gen` to regenerate it"
    );
}
