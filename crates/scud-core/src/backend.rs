use std::{collections::BTreeSet, fmt};

use serde::{Deserialize, Serialize};

use crate::{BackendId, EnvironmentRecord, PackageName, SourceId, Target, VersionConstraint};

/// What Scud was asked to do, as it appears in results.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Operation {
    Settings,
    Inventory,
    Search,
    Apply,
}

/// Something a backend may support in one environment. None implies another: a backend that can
/// prepare a transaction may still be unable to apply it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Capability {
    Inventory,
    Search,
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
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledPackage {
    pub name: String,
    pub version_raw: String,
    pub arch: String,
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

    fn inventory(
        &self,
        target: &Target,
        progress: &mut dyn FnMut(&str),
    ) -> Result<Vec<InstalledPackage>, BackendFailure>;

    /// An empty list means that the lookup worked and found nothing.
    fn search(
        &self,
        target: &Target,
        request: &PackageRequest,
        progress: &mut dyn FnMut(&str),
    ) -> Result<Vec<PackageCandidate>, BackendFailure>;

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
