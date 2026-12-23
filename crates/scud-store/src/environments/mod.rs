//! The environments that Scud creates: their IDs, names, generations and storage.
//!
//! Everything about the environments of one owner is one JSON file that is only ever replaced as
//! a whole. A new generation, the name that leads to it and what was found inside it therefore
//! appear together or not at all.

mod registry;
mod snapshot;

pub use registry::{Allocation, EnvironmentRegistry, NewRoot, Place, RootLock, Staging};
pub use snapshot::{Snapshot, resolve};
