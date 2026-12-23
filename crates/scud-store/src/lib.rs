//! Scud's own records: what is installed where, one file per environment, and which operations
//! changed the machine, one file each.
//!
//! The native database stays the authority. The first record only remembers the last complete
//! observation, so that Scud can date it, show what changed since the one before, and still
//! answer while the native database cannot be read. The second one exists before an operation
//! starts, so that an interrupted one is never forgotten.
//!
//! The [`EnvironmentRegistry`] is different: for the environments that Scud creates, it is the
//! authority on which exist, who owns them and which generation counts. So are the two
//! [`Ledger`]s: who asked for a package, and which files of the host start a program of a root.

mod drift;
mod environments;
mod format;
mod journal;
mod ledger;
mod store;

pub use drift::reconcile;
pub use environments::{
    Allocation, EnvironmentRegistry, Lease, NewRoot, Place, RootLock, Snapshot, Staging, Unused,
    resolve,
};
pub use journal::{Entry, Journal, JournalWriter};
pub use ledger::{Held, Ledger};
pub use store::{InventoryStore, Recorder, StoreError};
