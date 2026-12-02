//! Authoritative venue perspective (`VenueRegistry`, inputs, and outputs).

pub mod inputs;
pub mod outputs;
pub mod registry;

pub use inputs::{VenueInput, VenueOrderSnapshot};
pub use outputs::{RequestKind, VenueOutput};
pub use registry::VenueRegistry;
