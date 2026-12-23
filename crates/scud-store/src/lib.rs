//! Scud's own record of what is installed where, one file per environment.
//!
//! The native database stays the authority. This record only remembers the last complete
//! observation, so that Scud can date it, show what changed since the one before, and still
//! answer while the native database cannot be read.

mod drift;
mod format;
mod store;

pub use drift::reconcile;
pub use store::{InventoryStore, Recorder, StoreError};
