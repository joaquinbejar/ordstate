//! Bounded, zero-allocation storage primitives: generational slab, generic
//! safe open-addressing table, and dual-namespace pinned alias index.

pub mod alias_index;
pub mod slab;
pub mod table;
