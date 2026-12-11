//! Deterministic contingent order orchestration (**OCO**, **OTO**, and **Bracket / OTOCO**)
//! layered cleanly above [`ordstate_core`].
//!
//! `ordstate-contingent` performs no I/O, reads no wall clocks, installs no global state,
//! and enforces `#![forbid(unsafe_code)]`. It observes [`ordstate_core::OrderView`] updates
//! emitted by either [`ordstate_core::ClientRegistry`] or [`ordstate_core::VenueRegistry`]
//! and returns deterministic [`ContingentAction`]s (child order submissions, sibling
//! cancellations) and [`ContingentEvent`]s (triggers, completions, dual-fill anomalies).

#![forbid(unsafe_code)]
#![deny(missing_docs)]

/// Error types for contingent order orchestration.
pub mod error;
/// Native multi-leg strategy tracking with per-leg fills, ratio checks, and legged-out detection.
pub mod multileg;
/// Deterministic contingent order orchestrator (`ContingentOrchestrator`).
pub mod orchestrator;
/// Group types, policies, blueprints, actions, and events.
pub mod types;

pub use error::ContingentError;
pub use multileg::{
    LegId, MAX_MULTILEG_LEGS, MAX_MULTILEG_PREFIX_LEN, MultiLegAction, MultiLegConfig,
    MultiLegError, MultiLegEvent, MultiLegId, MultiLegLegSpec, MultiLegLegState, MultiLegOrder,
    MultiLegStatus, MultiLegTracker,
};
pub use orchestrator::ContingentOrchestrator;
pub use types::{
    ChildOrderSpec, ContingentAction, ContingentEvent, ContingentGroup, DEFAULT_MAX_CANCEL_RETRIES,
    GroupId, GroupKind, GroupStatus, LegRole, LegState, MAX_ORCHESTRATOR_PREFIX_LEN,
    OcoCancelPolicy, OrchestratorConfig, StepOutput, TriggerPolicy,
};
