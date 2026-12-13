//! Error types for [`crate::ContingentOrchestrator`].

use ordstate_core::prelude::{IdError, OrderKey, OrdstateError};
use thiserror::Error;

use crate::types::{GroupId, LegRole};

/// Errors returned by [`crate::ContingentOrchestrator`].
#[derive(Debug, Error, PartialEq, Eq)]
#[non_exhaustive]
pub enum ContingentError {
    /// Attempted to register an `OrderKey` that is already bound to another contingent group.
    #[error("order key {key:?} is already bound to group {existing_group:?}")]
    OrderAlreadyBound {
        /// Conflicting order key.
        key: OrderKey,
        /// Group already owning `key`.
        existing_group: GroupId,
    },

    /// Attempted to create an OCO group where both legs share the same `OrderKey`.
    #[error("OCO legs must have distinct order keys (got {0:?})")]
    DuplicateLegKey(OrderKey),

    /// Referenced contingent group does not exist.
    #[error("unknown contingent group {0:?}")]
    UnknownGroup(GroupId),

    /// Attempted to bind a child order key to a role that is not awaiting binding.
    #[error("group {group_id:?} role {role:?} is not awaiting order binding")]
    InvalidLegBinding {
        /// Target group.
        group_id: GroupId,
        /// Target leg role.
        role: LegRole,
    },

    /// Attempted to purge a contingent group that is not yet in a terminal state.
    #[error("group {0:?} is not terminal and cannot be purged")]
    GroupNotTerminal(GroupId),

    /// Identifier construction failed (e.g., generated `ClOrdId` exceeded 64 bytes).
    #[error("invalid identifier: {0}")]
    Id(#[from] IdError),

    /// A monotonic identifier or request sequence counter (`u64`) has been exhausted.
    #[error("{counter} sequence counter exhausted")]
    CounterExhausted {
        /// Name of the exhausted counter (`"group_id"` or `"cancel_seq"`).
        counter: &'static str,
    },

    /// Underlying `ordstate-core` error.
    #[error("ordstate-core error: {0}")]
    Core(#[from] OrdstateError),
}
