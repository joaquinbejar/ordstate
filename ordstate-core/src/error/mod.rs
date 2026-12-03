//! Domain error types for `ordstate-core`.
//!
//! Every error variant is concrete and typed; no `anyhow` or stringly-typed
//! errors are used. FFI-specific errors (such as null pointers, invalid struct
//! sizes, or handle poisoning) live exclusively in `ordstate-ffi`.

use thiserror::Error;

/// Arithmetic and fixed-point scaling errors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Error)]
#[non_exhaustive]
pub enum MathError {
    /// Fixed-point scale exceeds the maximum supported value (`12`).
    #[error("fixed-point scale {scale} exceeds maximum {max}")]
    ScaleOutOfRange {
        /// Offending scale value.
        scale: u8,
        /// Maximum permitted scale (`12`).
        max: u8,
    },
    /// Command value has a finer scale than the order's immutable term scale.
    #[error("command scale {got} is finer than immutable order term scale {expected}")]
    ScaleMismatch {
        /// Scale supplied by the command.
        got: u8,
        /// Immutable term scale established at order admission.
        expected: u8,
    },
    /// Checked integer arithmetic overflowed `i64`, `u64`, or `i128`.
    #[error("checked arithmetic overflow in {op}")]
    ArithmeticOverflow {
        /// Operation that overflowed.
        op: &'static str,
    },
}

/// External identifier validation errors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Error)]
#[non_exhaustive]
pub enum IdError {
    /// Identifier byte slice exceeds the fixed 64-byte inline limit.
    #[error("identifier length {len} exceeds maximum {max} bytes")]
    IdTooLong {
        /// Supplied byte length.
        len: usize,
        /// Maximum permitted byte length (`64`).
        max: usize,
    },
    /// Command identifier is empty (`len == 0`).
    #[error("identifier {field} must not be empty")]
    EmptyId {
        /// Field name that was empty.
        field: &'static str,
    },
}

/// Structural and domain validation errors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Error)]
#[non_exhaustive]
pub enum ValidationError {
    /// Input or configuration violates a structural invariant.
    #[error("validation failed: {reason}")]
    ValidationFailed {
        /// Short lowercase explanation of the failed invariant.
        reason: &'static str,
    },
}

/// Capacity, buffer, and pool storage errors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Error)]
#[non_exhaustive]
pub enum StorageError {
    /// Caller-provided output buffer or byte arena is too small.
    #[error(
        "output buffer too small: need {outputs_required} outputs and {arena_required} arena bytes"
    )]
    BufferTooSmall {
        /// Minimum output slots required for this call.
        outputs_required: usize,
        /// Minimum arena bytes required for this call.
        arena_required: usize,
    },
    /// Slab or alias table capacity is exhausted.
    #[error("registry capacity exceeded: {resource}")]
    CapacityExceeded {
        /// Resource whose capacity was exhausted.
        resource: &'static str,
    },
    /// Venue execution ledger or seen-report pool capacity is exhausted.
    #[error("ledger capacity exceeded: {resource}")]
    LedgerCapacityExceeded {
        /// Pool whose capacity was exhausted.
        resource: &'static str,
    },
    /// Client order ID is already bound in this registry.
    #[error("duplicate client order id")]
    DuplicateClOrdId,
    /// Venue order ID is already bound in this registry.
    #[error("duplicate venue order id")]
    DuplicateVenueOrderId,
    /// Execution ID was already recorded in the seen-report table.
    #[error("duplicate execution id")]
    DuplicateExecId,
    /// Order key refers to an empty, purged, or generation-mismatched slot.
    #[error("stale or unknown order key")]
    StaleOrderKey,
}

/// Order state-machine transition errors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Error)]
#[non_exhaustive]
pub enum TransitionError {
    /// Engine decision references a pending request ID that does not match.
    #[error("stale or unmatched pending request id")]
    StaleRequestId,
    /// Input is not valid in the order's current product state.
    #[error("invalid transition: {reason}")]
    InvalidTransition {
        /// Short lowercase explanation of the rejected transition.
        reason: &'static str,
    },
    /// A pending cancel or replace request is already in flight.
    #[error("pending request already in flight")]
    AlreadyPending,
    /// Order is already fully filled.
    #[error("order is already filled")]
    AlreadyFilled,
    /// Order is already closed (`Rejected`, `Canceled`, or `Expired`).
    #[error("order is already closed")]
    OrderClosed,
    /// Local replace is blocked while reconciliation is pending.
    #[error("order requires reconciliation before replace")]
    ReconciliationPending,
    /// Venue fill or correction would cause `cum_executed > order_qty`.
    #[error("execution would exceed order quantity (overfill)")]
    Overfill,
    /// Venue fill arrived before a stop order was triggered.
    #[error("stop order has not been triggered")]
    StopNotTriggered,
    /// Fill-or-Kill order attempted to close with a partial fill.
    #[error("fill-or-kill order cannot close partially filled")]
    FokPartialClosure,
    /// All-or-None order attempted to close with a partial fill.
    #[error("all-or-none order cannot close partially filled")]
    AllOrNonePartialClosure,
    /// Execution reference ID was not found in the active ledger.
    #[error("unknown execution reference id")]
    UnknownExecRef,
    /// Purge was requested on a non-terminal order.
    #[error("order is not in a terminal state for purge")]
    OrderNotTerminal,
    /// Purge was requested without `confirm_discard_history == true`.
    #[error("purge requires confirm_discard_history to be true")]
    PurgeUnconfirmed,
}

/// Input-log replay codec and verification errors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Error)]
#[non_exhaustive]
pub enum ReplayError {
    /// Replay record is truncated or malformed.
    #[error("invalid replay record: {reason}")]
    InvalidReplayRecord {
        /// Short lowercase explanation of the decode failure.
        reason: &'static str,
    },
    /// Replay record uses an unsupported wire schema version.
    #[error("unsupported replay schema version: found {found}, expected {expected}")]
    UnsupportedSchemaVersion {
        /// Schema version found in the record header.
        found: u32,
        /// Schema version expected by this build.
        expected: u32,
    },
}

/// Top-level domain error returned by `ordstate-core` operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Error)]
#[non_exhaustive]
pub enum OrdstateError {
    /// Fixed-point or checked-integer arithmetic error.
    #[error(transparent)]
    Math(#[from] MathError),
    /// External identifier validation error.
    #[error(transparent)]
    Id(#[from] IdError),
    /// Structural validation error.
    #[error(transparent)]
    Validation(#[from] ValidationError),
    /// Capacity, buffer, or storage error.
    #[error(transparent)]
    Storage(#[from] StorageError),
    /// State-machine transition error.
    #[error(transparent)]
    Transition(#[from] TransitionError),
    /// Replay codec error.
    #[error(transparent)]
    Replay(#[from] ReplayError),
}

impl OrdstateError {
    /// Constructs a [`ValidationError::ValidationFailed`] wrapped in [`OrdstateError`].
    #[cold]
    #[inline(never)]
    #[must_use]
    pub const fn validation(reason: &'static str) -> Self {
        Self::Validation(ValidationError::ValidationFailed { reason })
    }

    /// Constructs a [`TransitionError::InvalidTransition`] wrapped in [`OrdstateError`].
    #[cold]
    #[inline(never)]
    #[must_use]
    pub const fn invalid_transition(reason: &'static str) -> Self {
        Self::Transition(TransitionError::InvalidTransition { reason })
    }

    /// Constructs a [`MathError::ArithmeticOverflow`] wrapped in [`OrdstateError`].
    #[cold]
    #[inline(never)]
    #[must_use]
    pub const fn overflow(op: &'static str) -> Self {
        Self::Math(MathError::ArithmeticOverflow { op })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_error_from_conversions_and_display() {
        let e1: OrdstateError = MathError::ScaleOutOfRange { scale: 13, max: 12 }.into();
        assert_eq!(e1.to_string(), "fixed-point scale 13 exceeds maximum 12");

        let e2: OrdstateError = MathError::ScaleMismatch {
            got: 4,
            expected: 2,
        }
        .into();
        assert_eq!(
            e2.to_string(),
            "command scale 4 is finer than immutable order term scale 2"
        );

        let e3: OrdstateError = IdError::IdTooLong { len: 65, max: 64 }.into();
        assert_eq!(
            e3.to_string(),
            "identifier length 65 exceeds maximum 64 bytes"
        );

        let e4: OrdstateError = IdError::EmptyId { field: "cl_ord_id" }.into();
        assert_eq!(e4.to_string(), "identifier cl_ord_id must not be empty");

        let e5: OrdstateError = StorageError::BufferTooSmall {
            outputs_required: 3,
            arena_required: 128,
        }
        .into();
        assert!(e5.to_string().contains("3 outputs"));
        assert!(e5.to_string().contains("128 arena bytes"));

        let e6: OrdstateError = TransitionError::FokPartialClosure.into();
        assert_eq!(
            e6.to_string(),
            "fill-or-kill order cannot close partially filled"
        );

        let e7: OrdstateError = ReplayError::InvalidReplayRecord {
            reason: "truncated header",
        }
        .into();
        assert_eq!(e7.to_string(), "invalid replay record: truncated header");

        let e8 = OrdstateError::validation("qty must be positive");
        assert_eq!(e8.to_string(), "validation failed: qty must be positive");

        let e9 = OrdstateError::invalid_transition("already closed");
        assert_eq!(e9.to_string(), "invalid transition: already closed");

        let e10 = OrdstateError::overflow("cum_executed + last_qty");
        assert_eq!(
            e10.to_string(),
            "checked arithmetic overflow in cum_executed + last_qty"
        );
    }
}
