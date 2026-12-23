//! Scud's own record of what is installed where, one file per environment.
//!
//! The native database stays the authority. This record only remembers the last complete
//! observation, so that Scud can date it, show what changed since the one before, and still
//! answer while the native database cannot be read.
//!
//! The [`EnvironmentRegistry`] is different: for the environments that Scud creates, it is the
//! authority on which exist, who owns them and which generation counts.

mod drift;
mod environments;
mod format;
mod store;

pub use drift::reconcile;
pub use environments::{
    Allocation, EnvironmentRegistry, NewRoot, Place, RootLock, Snapshot, Staging, resolve,
};
pub use store::{InventoryStore, Recorder, StoreError};
