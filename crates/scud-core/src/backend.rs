use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
};

use serde::{Deserialize, Serialize};

use crate::{
    AuthorizedPlan, BackendId, CheckpointId, Completion, Component, Ending, EntryPoints,
    EnvironmentRecord, Evidence, Examination, PackageChange, PackageName, Plan, Proposal,
    RawRecord, Recovery, RepositoryName, SourceId, Target, Timestamp, VersionConstraint,
};

/// What Scud was asked to do, as it appears in results.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Operation {
    Settings,
    Inventory,
    Search,
    Info,
    Install,
    Remove,
    Update,
    /// Finishes operations that did not end as planned.
    Repair,
    Refresh,
    Sources,
    SourceApprove,
    SourceEnable,
    SourceDisable,
    History,
    /// Shows one recorded operation without what is about a person.
    Inspect,
    /// Says what needs attention.
    Doctor,
    Reconcile,
    /// Goes back to a checkpoint.
    Rollback,
    EnvironmentDoctor,
    EnvironmentList,
    EnvironmentInspect,
    EnvironmentCreate,
    EnvironmentRebuild,
    EnvironmentRename,
    EnvironmentRemove,
    EnvironmentEnter,
    EnvironmentCheckpoint,
    Exec,
    /// Why a package stays.
    Why,
    /// Takes one request for a package back.
    Release,
    Export,
    /// Looks at exports, and repairs one if asked to.
    Exports,
    Unexport,
    /// Starts the program behind an export.
    Launch,
}

/// Something a backend may support in one environment. None implies another: a backend that can
/// prepare a transaction may still be unable to apply it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Capability {
    Inventory,
    Search,
    Info,
    Refresh,
    Prepare,
    Verify,
    Apply,
    Reconcile,
    Recovery,
    Offline,
    /// Says which installed package needs which other one.
    Dependents,
    /// Names the programs of a package and reads its desktop files and icons.
    EntryPoints,
}

impl fmt::Display for Capability {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Inventory => "inventory",
            Self::Search => "search",
            Self::Info => "info",
            Self::Refresh => "refresh",
            Self::Prepare => "prepare",
            Self::Verify => "verify",
            Self::Apply => "apply",
            Self::Reconcile => "reconcile",
            Self::Recovery => "recovery",
            Self::Offline => "offline",
            Self::Dependents => "dependents",
            Self::EntryPoints => "entry-points",
        })
    }
}

/// A package request after routing. `sources` holds only sources that the target serves and the
/// policy permits, and is never empty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageRequest {
    pub repository: Option<RepositoryName>,
    pub name: PackageName,
    pub version: Option<VersionConstraint>,
    pub sources: BTreeSet<SourceId>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackageCandidate {
    pub name: String,
    pub source_id: SourceId,
    pub repository: String,
    /// The backend's own version text, never normalized.
    pub version_raw: String,
    pub arch: String,
    pub description: Option<String>,
}

/// Everything known about one candidate. A field that the backend does not report is `None`,
/// which means unknown and never "none" or zero.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackageDetail {
    #[serde(flatten)]
    pub candidate: PackageCandidate,
    pub url: Option<String>,
    pub licenses: Option<Vec<String>>,
    /// The backend's own text, such as `120.56 KiB`. It may be rounded.
    pub download_size_raw: Option<String>,
    pub installed_size_raw: Option<String>,
    /// What all of this was read from.
    #[serde(default)]
    pub raw: Option<RawRecord>,
}

/// The local copy of one repository's package list that a lookup read.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackageIndex {
    pub source_id: SourceId,
    pub repository: String,
    /// When the repository published the list. `None` means that there is no local copy, so the
    /// lookup says nothing about this repository.
    pub published_at: Option<Timestamp>,
}

/// The records that a lookup found, and what it looked through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lookup<T> {
    /// Empty means that the lookup worked and found nothing.
    pub found: Vec<T>,
    pub indexes: Vec<PackageIndex>,
}

/// Why a package is installed, as its own package manager recorded it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum InstallReason {
    /// Somebody asked for this package.
    Explicit,
    /// Another package needed it.
    Dependency,
    /// The backend gave no reason. Never treat this as [`InstallReason::Dependency`].
    Unknown,
}

impl fmt::Display for InstallReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Explicit => "explicit",
            Self::Dependency => "dependency",
            Self::Unknown => "unknown-reason",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledPackage {
    pub name: String,
    pub arch: String,
    /// The backend's own version text, never normalized.
    pub version_raw: String,
    pub reason: InstallReason,
    /// The backend's own word for a package that is only partly installed, such as `unpacked`. It
    /// is not ready for use and satisfies no dependency.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub incomplete: Option<String>,
}

impl fmt::Display for InstalledPackage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {} ({}", self.name, self.version_raw, self.reason)?;
        if let Some(state) = &self.incomplete {
            write!(f, ", only {state}")?;
        }
        f.write_str(")")
    }
}

/// Why a backend could not do what it was asked. Adapters translate native errors into this and
/// use [`BackendFailure::Unknown`] for everything they do not recognize.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BackendFailure {
    #[error("does not support this request")]
    Unsupported,
    /// The package authority could not be reached, so nothing was attempted.
    #[error("is unavailable")]
    Unavailable,
    /// These files of the plan could not be fetched. Nothing was changed.
    #[error(
        "could not get {}, so nothing was changed. Check the network and the mirror. If the mirror \
         has other versions by now, `scud sources refresh` and a new plan help", .0.join(", ")
    )]
    NotFetched(Vec<String>),
    /// It says so itself, before it began with any change.
    #[error("has no space left on the disk, so nothing was changed. Make room and try again")]
    NoSpace,
    /// Its own records of these packages are cut off, as after an interruption in the middle of
    /// one. Scud does not repair them.
    #[error(
        "has an incomplete record of {} in its own database, as after a power cut. Scud does not \
         repair that database: an administrator has to install the package again with the package \
         manager itself. `scud reconcile` looks again after that", .0.join(", ")
    )]
    Damaged(Vec<String>),
    /// Another program holds the native lock. Nothing was attempted.
    #[error("is busy with another change")]
    Busy,
    /// The environment is not the one that the plan was made for. Nothing was changed.
    #[error("found another state than the plan was made for")]
    Stale(Vec<Component>),
    /// Nothing was changed.
    #[error(
        "took no checkpoint, so nothing was changed: {0} (`--no-checkpoint` goes on without a way \
         back)"
    )]
    NoCheckpoint(String),
    #[error("refused access")]
    PermissionDenied,
    #[error("could not verify an artifact")]
    VerificationFailed,
    #[error("completed only part of the change")]
    Partial,
    #[error("reported the unknown state `{0}`")]
    Unknown(StateCode),
}

/// A short native state name that is safe to show. Anything that does not look like a plain code,
/// such as a log line or a path, is replaced, so host output cannot leak through an error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StateCode(String);

impl StateCode {
    pub fn new(native: &str) -> Self {
        let plain = !native.is_empty()
            && native.len() <= 64
            && native
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'));
        Self(if plain { native } else { "unprintable" }.to_owned())
    }
}

impl fmt::Display for StateCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// One package authority, such as the host's pacman.
///
/// Creating an adapter must not touch the package database: `scud --version` has to work without
/// one. An adapter opens its database when a method first needs it.
///
/// `progress` takes short messages for people. They are never part of a result.
pub trait Backend {
    fn id(&self) -> &BackendId;

    /// The environments that this backend owns and the calling user may use, with their current
    /// generations.
    fn environments(&self) -> Result<Vec<EnvironmentRecord>, BackendFailure>;

    /// What this backend can do in `target`. A probe that fails is an error, not an empty set,
    /// which would claim that the backend supports nothing.
    fn capabilities(&self, target: &Target) -> Result<BTreeSet<Capability>, BackendFailure>;

    /// Whether an answer about `target` would first have to start it.
    fn is_idle(&self, _target: &Target) -> bool {
        false
    }

    /// Every installed package, or an error. A backend that could read only a part must fail.
    fn inventory(
        &self,
        target: &Target,
        progress: &mut dyn FnMut(&str),
    ) -> Result<Vec<InstalledPackage>, BackendFailure>;

    /// The names of the installed packages that `source` has, whatever version. A backend that
    /// does not know where a package came from does not support this.
    fn installed_from(
        &self,
        _target: &Target,
        _source: &SourceId,
        _progress: &mut dyn FnMut(&str),
    ) -> Result<BTreeSet<String>, BackendFailure> {
        Err(BackendFailure::Unsupported)
    }

    /// For each installed package, the installed ones that need it directly.
    fn dependents(
        &self,
        _target: &Target,
        _progress: &mut dyn FnMut(&str),
    ) -> Result<BTreeMap<String, Vec<String>>, BackendFailure> {
        Err(BackendFailure::Unsupported)
    }

    /// The programs, desktop files and icons of an installed package. All of them exist.
    fn entry_points(
        &self,
        _target: &Target,
        _package: &InstalledPackage,
        _progress: &mut dyn FnMut(&str),
    ) -> Result<EntryPoints, BackendFailure> {
        Err(BackendFailure::Unsupported)
    }

    /// One file that [`entry_points`](Self::entry_points) named, unless it has more than `limit`
    /// bytes.
    fn read_entry(
        &self,
        _target: &Target,
        _path: &str,
        _limit: u32,
        _progress: &mut dyn FnMut(&str),
    ) -> Result<Vec<u8>, BackendFailure> {
        Err(BackendFailure::Unsupported)
    }

    /// Candidates that match the request. It never refreshes the package lists.
    fn search(
        &self,
        target: &Target,
        request: &PackageRequest,
        progress: &mut dyn FnMut(&str),
    ) -> Result<Lookup<PackageCandidate>, BackendFailure>;

    /// Every candidate with exactly the requested name. It never refreshes the package lists.
    fn info(
        &self,
        target: &Target,
        request: &PackageRequest,
        progress: &mut dyn FnMut(&str),
    ) -> Result<Lookup<PackageDetail>, BackendFailure>;

    /// Fetches the current package lists of every repository for a later update. They are kept
    /// apart from the native ones, which stay as they are, and replace the earlier fetched ones
    /// only all together.
    fn refresh(
        &self,
        _target: &Target,
        _progress: &mut dyn FnMut(&str),
    ) -> Result<Vec<PackageIndex>, BackendFailure> {
        Err(BackendFailure::Unsupported)
    }

    /// What the native solver would do. It changes nothing, downloads nothing and takes no lock.
    /// An answer that it does not fully understand is an error.
    fn prepare(
        &self,
        _target: &Target,
        _change: &PackageChange,
        _progress: &mut dyn FnMut(&str),
    ) -> Result<Proposal, BackendFailure> {
        Err(BackendFailure::Unsupported)
    }

    /// Downloads the plan's files into the native cache and has the native package manager check
    /// them. It changes no installed package. The evidence covers every file that passed.
    fn verify(
        &self,
        _target: &Target,
        _plan: &Plan,
        _progress: &mut dyn FnMut(&str),
    ) -> Result<Vec<Evidence>, BackendFailure> {
        Err(BackendFailure::Unsupported)
    }

    /// What the native log says about the end of an operation. Asked when Scud itself was
    /// interrupted and never heard the result, so the answer is never [`Ending::Reported`].
    fn ending(&self, _target: &Target, _operation_id: &str) -> Result<Ending, BackendFailure> {
        Err(BackendFailure::Unsupported)
    }

    /// What can be seen of an environment without starting it. It takes no lock.
    fn examine(&self, _target: &Target) -> Result<Examination, BackendFailure> {
        Ok(Examination::default())
    }

    /// Lets go of the environment that was used last, so that its root can stop. Every method
    /// starts it again if it has to.
    fn leave(&self) {}

    /// What [`checkpoint`](Self::checkpoint) would store, what it would leave out, and why it could
    /// not do it right now. It stores nothing.
    fn recovery(
        &self,
        _target: &Target,
        _progress: &mut dyn FnMut(&str),
    ) -> Result<Recovery, BackendFailure> {
        Err(BackendFailure::Unsupported)
    }

    /// Stores the environment as it is, if it still has the packages of the plan. When it returns,
    /// the checkpoint is on the disk and recorded. After an error nothing of it is left or offered,
    /// and no package was changed.
    fn checkpoint(
        &self,
        _target: &Target,
        _plan: &Plan,
        _taken_at: Timestamp,
        _progress: &mut dyn FnMut(&str),
    ) -> Result<Recovery, BackendFailure> {
        Err(BackendFailure::Unsupported)
    }

    /// Ends what [`checkpoint`](Self::checkpoint) began. A checkpoint that was `used` replaces the
    /// older ones that were taken by themselves. Any other is removed. The answer says which could
    /// not be removed, and why.
    fn settle_checkpoint(
        &self,
        _target: &Target,
        _id: &CheckpointId,
        _used: bool,
    ) -> Result<Vec<String>, BackendFailure> {
        Err(BackendFailure::Unsupported)
    }

    /// Looks at the environments that a change left in the middle, and makes those usable again
    /// that are complete. It changes no package.
    fn settle(&self, _progress: &mut dyn FnMut(&str)) -> Result<(), BackendFailure> {
        Ok(())
    }

    /// The only method that may change installed packages. It holds the native lock, checks once
    /// more that the native solver still selects exactly the plan, and only then lets it go on.
    /// `operation_id` has to reach the native log.
    ///
    /// Any error may have come after a change, except [`BackendFailure::Busy`] and
    /// [`BackendFailure::Stale`].
    fn apply(
        &self,
        _target: &Target,
        _plan: &AuthorizedPlan,
        _operation_id: &str,
        _progress: &mut dyn FnMut(&str),
    ) -> Result<Completion, BackendFailure> {
        Err(BackendFailure::Unsupported)
    }
}
