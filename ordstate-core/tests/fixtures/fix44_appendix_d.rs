//! Type-free factual FIX 4.4 Vol. 4 Appendix D scenario table.
//!
//! Each scenario records raw FIX message kinds, tag 150 (`ExecType`) and tag 39
//! (`OrdStatus`) ASCII bytes, and integer quantities without depending on
//! `ordstate-core` domain types. Registry integration tests map these tables
//! to `VenueRegistry` and `ClientRegistry` inputs and assert projected status.

/// Raw FIX message direction/kind for a scenario step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FixMsgKind {
    /// New Order Single (35=D).
    NewOrderSingle,
    /// Order Cancel Request (35=F).
    OrderCancelRequest,
    /// Order Cancel/Replace Request (35=G).
    OrderCancelReplaceRequest,
    /// Execution Report (35=8).
    ExecutionReport,
    /// Order Cancel Reject (35=9).
    OrderCancelReject,
}

/// One factual step in a FIX 4.4 Appendix D lifecycle sequence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FixStep {
    /// Raw FIX message kind.
    pub msg: FixMsgKind,
    /// Tag 150 (`ExecType`) ASCII byte, or `0` when not applicable (requests / 35=9).
    pub exec_type: u8,
    /// Tag 39 (`OrdStatus`) ASCII byte expected after applying this step.
    pub expected_ord_status: u8,
    /// Order quantity in whole units after this step (`0` if unchanged).
    pub order_qty: u64,
    /// Fill quantity delta for execution steps (`0` otherwise).
    pub last_qty: u64,
    /// Expected cumulative executed quantity after this step.
    pub expected_cum_qty: u64,
    /// Expected leaves quantity after this step.
    pub expected_leaves_qty: u64,
}

/// Named FIX 4.4 Appendix D scenario.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FixScenario {
    /// Short domain identifier (e.g., `"fill_then_cancel_reject"`).
    pub name: &'static str,
    /// Ordered sequence of steps.
    pub steps: &'static [FixStep],
}

/// Verified FIX 4.4 Appendix D lifecycle scenarios encoded as factual tables.
pub const FIX44_APPENDIX_D_SCENARIOS: &[FixScenario] = &[
    // Standard full fill in two partial prints.
    FixScenario {
        name: "new_ack_partial_fill_full_fill",
        steps: &[
            FixStep {
                msg: FixMsgKind::NewOrderSingle,
                exec_type: 0,
                expected_ord_status: b'A', // PendingNew
                order_qty: 100,
                last_qty: 0,
                expected_cum_qty: 0,
                expected_leaves_qty: 100,
            },
            FixStep {
                msg: FixMsgKind::ExecutionReport,
                exec_type: b'0',           // New
                expected_ord_status: b'0', // New
                order_qty: 100,
                last_qty: 0,
                expected_cum_qty: 0,
                expected_leaves_qty: 100,
            },
            FixStep {
                msg: FixMsgKind::ExecutionReport,
                exec_type: b'F',           // Trade
                expected_ord_status: b'1', // PartiallyFilled
                order_qty: 100,
                last_qty: 40,
                expected_cum_qty: 40,
                expected_leaves_qty: 60,
            },
            FixStep {
                msg: FixMsgKind::ExecutionReport,
                exec_type: b'F',           // Trade
                expected_ord_status: b'2', // Filled
                order_qty: 100,
                last_qty: 60,
                expected_cum_qty: 100,
                expected_leaves_qty: 0,
            },
        ],
    },
    // Fill arrives while cancel request is pending; cancel is then accepted for remainder.
    FixScenario {
        name: "partial_fill_during_pending_cancel_then_canceled",
        steps: &[
            FixStep {
                msg: FixMsgKind::NewOrderSingle,
                exec_type: 0,
                expected_ord_status: b'A',
                order_qty: 100,
                last_qty: 0,
                expected_cum_qty: 0,
                expected_leaves_qty: 100,
            },
            FixStep {
                msg: FixMsgKind::ExecutionReport,
                exec_type: b'0',
                expected_ord_status: b'0',
                order_qty: 100,
                last_qty: 0,
                expected_cum_qty: 0,
                expected_leaves_qty: 100,
            },
            FixStep {
                msg: FixMsgKind::OrderCancelRequest,
                exec_type: 0,
                expected_ord_status: b'6', // PendingCancel
                order_qty: 100,
                last_qty: 0,
                expected_cum_qty: 0,
                expected_leaves_qty: 100,
            },
            FixStep {
                msg: FixMsgKind::ExecutionReport,
                exec_type: b'F',           // Trade while PendingCancel
                expected_ord_status: b'6', // PendingCancel takes precedence
                order_qty: 100,
                last_qty: 30,
                expected_cum_qty: 30,
                expected_leaves_qty: 70,
            },
            FixStep {
                msg: FixMsgKind::ExecutionReport,
                exec_type: b'4',           // Canceled
                expected_ord_status: b'4', // Canceled
                order_qty: 100,
                last_qty: 0,
                expected_cum_qty: 30,
                expected_leaves_qty: 0,
            },
        ],
    },
    // Full fill arrives while cancel is pending; cancel is rejected as TooLateToCancel -> Filled.
    FixScenario {
        name: "full_fill_during_pending_cancel_then_cancel_reject",
        steps: &[
            FixStep {
                msg: FixMsgKind::NewOrderSingle,
                exec_type: 0,
                expected_ord_status: b'A',
                order_qty: 100,
                last_qty: 0,
                expected_cum_qty: 0,
                expected_leaves_qty: 100,
            },
            FixStep {
                msg: FixMsgKind::ExecutionReport,
                exec_type: b'0',
                expected_ord_status: b'0',
                order_qty: 100,
                last_qty: 0,
                expected_cum_qty: 0,
                expected_leaves_qty: 100,
            },
            FixStep {
                msg: FixMsgKind::OrderCancelRequest,
                exec_type: 0,
                expected_ord_status: b'6',
                order_qty: 100,
                last_qty: 0,
                expected_cum_qty: 0,
                expected_leaves_qty: 100,
            },
            FixStep {
                msg: FixMsgKind::ExecutionReport,
                exec_type: b'F',
                expected_ord_status: b'6', // PendingCancel until cancel reject resolves slot
                order_qty: 100,
                last_qty: 100,
                expected_cum_qty: 100,
                expected_leaves_qty: 0,
            },
            FixStep {
                msg: FixMsgKind::OrderCancelReject,
                exec_type: 0,
                expected_ord_status: b'2', // Filled once pending cancel clears
                order_qty: 100,
                last_qty: 0,
                expected_cum_qty: 100,
                expected_leaves_qty: 0,
            },
        ],
    },
    // Pending replace followed by overlapping pending cancel -> PendingCancel wins.
    FixScenario {
        name: "pending_cancel_overrides_pending_replace",
        steps: &[
            FixStep {
                msg: FixMsgKind::NewOrderSingle,
                exec_type: 0,
                expected_ord_status: b'A',
                order_qty: 100,
                last_qty: 0,
                expected_cum_qty: 0,
                expected_leaves_qty: 100,
            },
            FixStep {
                msg: FixMsgKind::ExecutionReport,
                exec_type: b'0',
                expected_ord_status: b'0',
                order_qty: 100,
                last_qty: 0,
                expected_cum_qty: 0,
                expected_leaves_qty: 100,
            },
            FixStep {
                msg: FixMsgKind::OrderCancelReplaceRequest,
                exec_type: 0,
                expected_ord_status: b'E', // PendingReplace
                order_qty: 100,
                last_qty: 0,
                expected_cum_qty: 0,
                expected_leaves_qty: 100,
            },
            FixStep {
                msg: FixMsgKind::OrderCancelRequest,
                exec_type: 0,
                expected_ord_status: b'6', // PendingCancel > PendingReplace
                order_qty: 100,
                last_qty: 0,
                expected_cum_qty: 0,
                expected_leaves_qty: 100,
            },
            FixStep {
                msg: FixMsgKind::ExecutionReport,
                exec_type: b'4',
                expected_ord_status: b'4',
                order_qty: 100,
                last_qty: 0,
                expected_cum_qty: 0,
                expected_leaves_qty: 0,
            },
        ],
    },
    // Replace accepted after partial fill updates order_qty and leaves_qty.
    FixScenario {
        name: "partial_fill_then_replace_accepted",
        steps: &[
            FixStep {
                msg: FixMsgKind::NewOrderSingle,
                exec_type: 0,
                expected_ord_status: b'A',
                order_qty: 100,
                last_qty: 0,
                expected_cum_qty: 0,
                expected_leaves_qty: 100,
            },
            FixStep {
                msg: FixMsgKind::ExecutionReport,
                exec_type: b'0',
                expected_ord_status: b'0',
                order_qty: 100,
                last_qty: 0,
                expected_cum_qty: 0,
                expected_leaves_qty: 100,
            },
            FixStep {
                msg: FixMsgKind::ExecutionReport,
                exec_type: b'F',
                expected_ord_status: b'1',
                order_qty: 100,
                last_qty: 40,
                expected_cum_qty: 40,
                expected_leaves_qty: 60,
            },
            FixStep {
                msg: FixMsgKind::OrderCancelReplaceRequest,
                exec_type: 0,
                expected_ord_status: b'E',
                order_qty: 100,
                last_qty: 0,
                expected_cum_qty: 40,
                expected_leaves_qty: 60,
            },
            FixStep {
                msg: FixMsgKind::ExecutionReport,
                exec_type: b'5',           // Replaced
                expected_ord_status: b'1', // PartiallyFilled with new order_qty
                order_qty: 120,
                last_qty: 0,
                expected_cum_qty: 40,
                expected_leaves_qty: 80,
            },
        ],
    },
    // New order rejected by venue.
    FixScenario {
        name: "new_order_rejected",
        steps: &[
            FixStep {
                msg: FixMsgKind::NewOrderSingle,
                exec_type: 0,
                expected_ord_status: b'A',
                order_qty: 50,
                last_qty: 0,
                expected_cum_qty: 0,
                expected_leaves_qty: 50,
            },
            FixStep {
                msg: FixMsgKind::ExecutionReport,
                exec_type: b'8',           // Rejected
                expected_ord_status: b'8', // Rejected
                order_qty: 50,
                last_qty: 0,
                expected_cum_qty: 0,
                expected_leaves_qty: 0,
            },
        ],
    },
    // Restated stop trigger (tag 150 = 'D') keeps order open as New.
    FixScenario {
        name: "stop_trigger_restated",
        steps: &[
            FixStep {
                msg: FixMsgKind::NewOrderSingle,
                exec_type: 0,
                expected_ord_status: b'A',
                order_qty: 50,
                last_qty: 0,
                expected_cum_qty: 0,
                expected_leaves_qty: 50,
            },
            FixStep {
                msg: FixMsgKind::ExecutionReport,
                exec_type: b'0',
                expected_ord_status: b'0',
                order_qty: 50,
                last_qty: 0,
                expected_cum_qty: 0,
                expected_leaves_qty: 50,
            },
            FixStep {
                msg: FixMsgKind::ExecutionReport,
                exec_type: b'D',           // Restated
                expected_ord_status: b'0', // New (triggered)
                order_qty: 50,
                last_qty: 0,
                expected_cum_qty: 0,
                expected_leaves_qty: 50,
            },
        ],
    },
    // Unsolicited expiry after partial fill.
    FixScenario {
        name: "partial_fill_then_expired",
        steps: &[
            FixStep {
                msg: FixMsgKind::NewOrderSingle,
                exec_type: 0,
                expected_ord_status: b'A',
                order_qty: 100,
                last_qty: 0,
                expected_cum_qty: 0,
                expected_leaves_qty: 100,
            },
            FixStep {
                msg: FixMsgKind::ExecutionReport,
                exec_type: b'0',
                expected_ord_status: b'0',
                order_qty: 100,
                last_qty: 0,
                expected_cum_qty: 0,
                expected_leaves_qty: 100,
            },
            FixStep {
                msg: FixMsgKind::ExecutionReport,
                exec_type: b'F',
                expected_ord_status: b'1',
                order_qty: 100,
                last_qty: 25,
                expected_cum_qty: 25,
                expected_leaves_qty: 75,
            },
            FixStep {
                msg: FixMsgKind::ExecutionReport,
                exec_type: b'C',           // Expired
                expected_ord_status: b'C', // Expired
                order_qty: 100,
                last_qty: 0,
                expected_cum_qty: 25,
                expected_leaves_qty: 0,
            },
        ],
    },
];
