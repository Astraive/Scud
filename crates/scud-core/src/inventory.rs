use std::fmt;

use serde::{Deserialize, Serialize};

use crate::{Generation, InstalledPackage, Timestamp};

/// The installed packages of one environment, as `scud list` reports them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Inventory {
    /// False when the backend could not be read just now and this is the last observation.
    pub current: bool,
    #[serde(flatten)]
    pub observation: Observation,
}

/// What a backend reported in one complete read. It describes the environment and grants nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Observation {
    /// Counts the different inventories that Scud has seen in this environment. `None` when this
    /// one could not be recorded.
    pub generation: Option<Generation>,
    /// The first and the last time that the backend reported exactly these packages.
    pub first_observed_at: Timestamp,
    pub observed_at: Timestamp,
    /// Sorted by name and architecture.
    pub packages: Vec<ObservedPackage>,
    /// How this generation differs from the one before it.
    pub changes: Vec<Change>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObservedPackage {
    #[serde(flatten)]
    pub package: InstalledPackage,
    pub ownership: Ownership,
}

/// Whether Scud answers for an installed package. This is Scud's own record and independent of
/// the reason that the native package manager keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Ownership {
    /// No request made through Scud covers it. Scud never removes such a package on its own.
    Unmanaged,
}

/// One package that differs between two generations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub kind: ChangeKind,
    pub cause: ChangeCause,
    /// `None` when the package was not installed before.
    pub before: Option<InstalledPackage>,
    /// `None` when the package is no longer installed.
    pub after: Option<InstalledPackage>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ChangeKind {
    Added,
    /// The version or the install reason differs. Which version is newer is for the backend to say.
    Changed,
    Removed,
}

impl fmt::Display for ChangeKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Added => "added",
            Self::Changed => "changed",
            Self::Removed => "removed",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ChangeCause {
    /// Something other than Scud changed the package. No request is created or dropped for it.
    External,
}
