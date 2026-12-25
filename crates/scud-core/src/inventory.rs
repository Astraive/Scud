use std::{collections::BTreeMap, fmt};

use serde::{Deserialize, Serialize};

use crate::{Generation, InstalledPackage, Intent, Timestamp};

/// The installed packages of one environment, as `scud list` reports them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Inventory {
    /// False when the backend could not be read just now and this is the last observation.
    pub current: bool,
    #[serde(flatten)]
    pub observation: Observation,
    /// Who asked for packages of this environment through Scud. One whose package is gone says
    /// since when.
    #[serde(default)]
    pub intents: Vec<Intent>,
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
    /// Scud keeps no lasting request for it, so it never removes it on its own. This is so for
    /// packages that Scud installed too.
    Unmanaged,
}

/// One package that is not the same in two inventories.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Difference {
    /// `None` when only the second inventory has it.
    pub before: Option<InstalledPackage>,
    /// `None` when only the first inventory has it.
    pub after: Option<InstalledPackage>,
}

/// Compares two inventories. A package keeps its identity, its name and architecture, when its
/// version or install reason changes. New and changed packages come first, then removed ones.
pub fn differences(before: &[InstalledPackage], after: &[InstalledPackage]) -> Vec<Difference> {
    fn identity(package: &InstalledPackage) -> (&str, &str) {
        (&package.name, &package.arch)
    }
    // An interrupted update can leave two versions of a package.
    let mut gone: BTreeMap<_, Vec<_>> = BTreeMap::new();
    for package in before {
        gone.entry(identity(package)).or_default().push(package);
    }
    let mut sorted: Vec<_> = after.iter().collect();
    sorted.sort();
    let mut found = Vec::new();
    // The same version belongs together, whatever else stands beside it.
    let is_same = |one: &InstalledPackage, other: &InstalledPackage| {
        (identity(one), &one.version_raw) == (identity(other), &other.version_raw)
    };
    let (kept, new): (Vec<_>, Vec<_>) = sorted
        .into_iter()
        .partition(|package| before.iter().any(|known| is_same(known, package)));
    for package in kept.into_iter().chain(new) {
        let known = gone.entry(identity(package)).or_default();
        let place = known.iter().position(|one| is_same(one, package));
        let place = place.or((!known.is_empty()).then_some(0));
        let before = place.map(|place| known.remove(place));
        if before != Some(package) {
            found.push(Difference {
                before: before.cloned(),
                after: Some(package.clone()),
            });
        }
    }
    found.sort_by(|one, other| one.after.cmp(&other.after));
    found.extend(gone.into_values().flatten().map(|package| Difference {
        before: Some(package.clone()),
        after: None,
    }));
    found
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
    /// An operation of Scud made exactly this change.
    Operation,
}
