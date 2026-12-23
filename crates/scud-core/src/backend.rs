use std::{collections::BTreeSet, fmt};

use serde::{Deserialize, Serialize};

use crate::{
    BackendId, EnvironmentRecord, PackageName, RepositoryName, SourceId, Target, Timestamp,
    VersionConstraint,
};

/// What Scud was asked to do, as it appears in results.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Operation {
    Settings,
    Inventory,
    Search,
    Info,
    Apply,
    EnvironmentDoctor,
    EnvironmentList,
    EnvironmentInspect,
    EnvironmentCreate,
    EnvironmentRebuild,
    EnvironmentRename,
    EnvironmentRemove,
}

/// Something a backend may support in one environment. None implies another: a backend that can
/// prepare a transaction may still be unable to apply it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Capability {
    Inventory,
    Search,
    Info,
    Prepare,
    Verify,
    Apply,
    Reconcile,
    Recovery,
    Offline,
}

impl fmt::Display for Capability {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Inventory => "inventory",
            Self::Search => "search",
            Self::Info => "info",
            Self::Prepare => "prepare",
            Self::Verify => "verify",
            Self::Apply => "apply",
            Self::Reconcile => "reconcile",
            Self::Recovery => "recovery",
            Self::Offline => "offline",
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
}

/// What a completed mutation did. `Unchanged` is something the backend states, never a default.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApplyOutcome {
    Changed,
    Unchanged,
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

    /// Every installed package, or an error. A backend that could read only a part must fail.
    fn inventory(
        &self,
        target: &Target,
        progress: &mut dyn FnMut(&str),
    ) -> Result<Vec<InstalledPackage>, BackendFailure>;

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

    /// The only method that may change anything. Read-only adapters keep this default.
    fn apply(
        &self,
        _target: &Target,
        _request: &PackageRequest,
        _progress: &mut dyn FnMut(&str),
    ) -> Result<ApplyOutcome, BackendFailure> {
        Err(BackendFailure::Unsupported)
    }
}
