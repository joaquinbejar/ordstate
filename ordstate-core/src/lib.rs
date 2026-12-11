//! Deterministic, embeddable order state machine core.
//!
//! `ordstate-core` provides fixed-point, zero-allocation order lifecycle tracking
//! for both authoritative venues and non-authoritative clients with FIX 4.4 semantics.
//!
//! This crate performs no I/O, installs no global state, reads no wall clocks,
//! and forbids all `unsafe` code.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

/// Convergent client perspective.
#[cfg(feature = "client")]
pub mod client;
/// Domain error types.
pub mod error;
/// Minimal, stable prelude re-exporting core types.
pub mod prelude;
/// Canonical input-log replay codec and `config_digest`.
pub mod replay;
/// Orthogonal product state, invariants, and execution ledger.
pub mod state;
/// Bounded, zero-allocation storage primitives.
pub mod storage;
/// Core value types: identifiers, fixed-point numbers, enums, timestamps, and outcomes.
pub mod types;
/// Authoritative venue perspective.
#[cfg(feature = "venue")]
pub mod venue;

#[cfg(feature = "client")]
pub use client::ClientRegistry;
pub use state::order::{OrderState, OrderView};
#[cfg(feature = "venue")]
pub use venue::VenueRegistry;

#[cfg(all(doctest, feature = "venue"))]
#[doc = include_str!("../../README.md")]
mod _readme_doctests {}
