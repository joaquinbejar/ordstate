//! Shared helpers and deterministic simulated tape engine for `ordstate` examples.
//!
//! Every example records its canonical binary input tape via `ordstate-core`'s
//! replay codec and replays it into a fresh registry to verify bit-for-bit
//! deterministic state reproduction.

#![forbid(unsafe_code)]

pub mod tape;
