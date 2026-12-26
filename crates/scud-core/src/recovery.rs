//! Ways back to what an environment was before a change.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::{CheckpointId, Generation, ImageDigest, InstalledPackage, Timestamp};

/// The root of one generation as it was at one moment, without `/home` and the directories that
/// it shares.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Checkpoint {
    pub id: CheckpointId,
    /// The root that it was taken of.
    pub generation: Generation,
    pub taken_at: Timestamp,
    pub requested_by: CheckpointRequester,
    /// The runtime's name for what it stores.
    pub image: String,
    /// The packages of the root at that moment, as its own package manager listed them.
    pub inventory: Vec<InstalledPackage>,
    /// `None` while it is being made. Nobody can go back to it then.
    pub stored: Option<StoredCheckpoint>,
}

/// What the runtime stored, once all of it was on the disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StoredCheckpoint {
    pub digest: ImageDigest,
    /// What it takes beside the image that the root was made from.
    pub bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CheckpointRequester {
    /// Taken by itself before an update. Only the newest one is kept.
    Update,
    /// Stays until somebody removes it or the environment.
    User,
}

/// Whether there is a way back from a change of packages.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum Recovery {
    Checkpoint {
        /// `None` in a preview, because nothing is stored yet.
        id: Option<CheckpointId>,
        /// The directories of the root that are not in it.
        excluded: Vec<String>,
        /// What it takes on the disk.
        bytes: u64,
        /// Why it could not be taken right now. The change does not start then.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        problems: Vec<String>,
    },
    None {
        reason: NoRecovery,
    },
}

/// Why there is no checkpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NoRecovery {
    /// Whoever looks after the machine answers for its recovery.
    NativeHost,
    /// The command said that it goes on without one.
    Declined,
    /// By itself Scud takes one only before an update.
    OnlyBeforeUpdates,
    /// Nothing had to change.
    NothingToDo,
    /// The package manager was stopped before it changed anything, so the checkpoint was removed
    /// again.
    NothingChanged,
    /// The backend cannot take one.
    Unsupported,
}

impl fmt::Display for NoRecovery {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NativeHost => {
                "Scud takes no checkpoint of the host; its recovery belongs to the system itself \
                 or to its administrator"
            }
            Self::Declined => "no checkpoint was taken, as `--no-checkpoint` asked",
            Self::OnlyBeforeUpdates => {
                "a checkpoint is taken by itself only before an update; `scud env checkpoint` \
                 takes one at any time"
            }
            Self::NothingToDo => "nothing had to change, so no checkpoint was taken",
            Self::NothingChanged => "nothing was changed, so its checkpoint was removed again",
            Self::Unsupported => "its backend takes no checkpoints",
        })
    }
}
