//! Structured outcomes returned by `VenueRegistry` and `ClientRegistry` apply calls.

use crate::types::ids::OrderKey;

/// Result of a non-error state-machine application.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[must_use]
pub struct ApplyResult {
    /// Internal order key if resolved (`None` only for unknown-order outcomes).
    pub key: Option<OrderKey>,
    /// Semantic outcome classification.
    pub outcome: Outcome,
    /// Number of outputs written to the caller's output buffer (`0` for `Ignored`).
    pub outputs_written: usize,
}

/// Semantic outcome of a non-error input application.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Outcome {
    /// Input was accepted and state/outputs were updated.
    Applied,
    /// Input was side-effect free and ignored (`outputs_written == 0`).
    Ignored(IgnoreReason),
    /// Input could not be proven safe; reconciliation was flagged and/or queried.
    Uncertain(UncertainReason),
}

/// Reason an input was ignored without mutating order state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
#[non_exhaustive]
pub enum IgnoreReason {
    /// Duplicate execution or lifecycle report matching a previously applied fingerprint.
    Duplicate = 0,
    /// Provably older than the stored causal watermark.
    Stale = 1,
    /// Timer event carried a stale `deadline_rev`.
    StaleTimer = 2,
    /// Timer event fired before `expire_at`.
    NotDue = 3,
    /// Order is already in a terminal state.
    AlreadyTerminal = 4,
    /// External identifier did not match any live order in the registry.
    UnknownOrder = 5,
    /// Execution or correction preceded the order's authoritative snapshot cutover.
    PreCutoverBackfill = 6,
}

impl IgnoreReason {
    /// Converts a raw `u8` ABI discriminant into an [`IgnoreReason`].
    #[inline]
    #[must_use]
    pub const fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::Duplicate),
            1 => Some(Self::Stale),
            2 => Some(Self::StaleTimer),
            3 => Some(Self::NotDue),
            4 => Some(Self::AlreadyTerminal),
            5 => Some(Self::UnknownOrder),
            6 => Some(Self::PreCutoverBackfill),
            _ => None,
        }
    }
}

/// Reason an input could not be safely applied and requires reconciliation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
#[non_exhaustive]
pub enum UncertainReason {
    /// Execution or correction arrived after `history_incomplete` without freshness proof.
    EvictedLedgerUnproven = 0,
    /// Trade cancel/correct referenced an `ExecId` not present in the active ledger.
    UnknownExecRef = 1,
    /// Trade cancel/correct targeted a pre-anchor entry without `predecessor_proven`.
    UntrustedCorrectionBase = 2,
    /// Duplicate `ExecId` carried a conflicting payload.
    ConflictingExecId = 3,
    /// Trade cancel/correct was superseded or conflicted with a prior bust/correction.
    ConflictingCorrection = 4,
    /// Authoritative snapshot attempted to regress quantity, lifecycle, or cutover without proof.
    UnorderedSnapshotRollback = 5,
    /// `OrderNotFound` could not safely close the order.
    AmbiguousOrderNotFound = 6,
    /// Non-unsolicited `OnReplaced` referenced an unknown replace request ID.
    UnknownReplaceRequest = 7,
    /// Fact carried an alias already bound to a different live order.
    AliasCollision = 8,
}

impl UncertainReason {
    /// Converts a raw `u8` ABI discriminant into an [`UncertainReason`].
    #[inline]
    #[must_use]
    pub const fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::EvictedLedgerUnproven),
            1 => Some(Self::UnknownExecRef),
            2 => Some(Self::UntrustedCorrectionBase),
            3 => Some(Self::ConflictingExecId),
            4 => Some(Self::ConflictingCorrection),
            5 => Some(Self::UnorderedSnapshotRollback),
            6 => Some(Self::AmbiguousOrderNotFound),
            7 => Some(Self::UnknownReplaceRequest),
            8 => Some(Self::AliasCollision),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ignore_and_uncertain_discriminants_roundtrip() {
        for v in 0u8..=6 {
            let r = IgnoreReason::from_u8(v).expect("valid ignore reason");
            assert_eq!(r as u8, v);
        }
        assert_eq!(IgnoreReason::from_u8(7), None);

        for v in 0u8..=8 {
            let r = UncertainReason::from_u8(v).expect("valid uncertain reason");
            assert_eq!(r as u8, v);
        }
        assert_eq!(UncertainReason::from_u8(9), None);
    }
}
