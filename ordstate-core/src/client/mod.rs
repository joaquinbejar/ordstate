//! Convergent client perspective (`ClientRegistry`, inputs, outputs, and watermark engine).

pub mod inputs;
pub mod outputs;
pub mod reconcile;
pub mod registry;

pub use inputs::{ClientInput, OrderSnapshot};
pub use outputs::ClientOutput;
pub use registry::ClientRegistry;
