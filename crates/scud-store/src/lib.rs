//! Scud's own records: what is installed where, one file per environment, and which operations
//! changed the machine, one file each.
//!
//! The native database stays the authority. The first record only remembers the last complete
//! observation, so that Scud can date it, show what changed since the one before, and still
//! answer while the native database cannot be read. The second one exists before an operation
//! starts, so that an interrupted one is never forgotten.

mod drift;
mod format;
mod journal;
mod store;

pub use drift::reconcile;
pub use journal::{Entry, Journal, JournalWriter};
pub use store::{InventoryStore, Recorder, StoreError};
