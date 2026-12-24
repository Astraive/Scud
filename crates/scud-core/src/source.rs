//! Sources that Scud reads itself, without an environment of their distribution.

use std::{fmt, path::PathBuf};

use serde::{Deserialize, Serialize};

use crate::{
    BackendId, ChangeRequest, Digest, EnvironmentFit, EnvironmentId, EnvironmentProposal,
    InstallReason, Origin, PackageCandidate, PackageDetail, PackageName, RepositoryName, SourceId,
    Timestamp,
};

/// A configured source. It binds an ID to one authority: a distribution release, the repositories
/// it takes packages from, and the keys that have to sign its metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceDescriptor {
    pub id: SourceId,
    pub ecosystem: Ecosystem,
    pub distribution: String,
    pub release: String,
    /// The name of the release in an `apt` repository, such as `noble`. An `rpm` repository has
    /// no such name.
    pub suite: Option<String>,
    /// What the metadata has to state as its origin: `Ubuntu`, or the CPE name of the
    /// distribution in an `rpm` repository, such as `cpe:/o:opensuse:leap:15.6`.
    pub origin: String,
    /// The distribution's own spelling, such as `amd64`.
    pub arch: String,
    pub repositories: Vec<RepositoryName>,
    /// Places with the same signed metadata, in the order in which they are tried.
    pub mirrors: Vec<String>,
    /// The only keys that count for this source.
    pub keyring: PathBuf,
    /// How long one refresh of this source may take.
    pub timeout_seconds: u16,
    /// How old fetched metadata may get before it counts as expired. The metadata may state an
    /// earlier end itself.
    pub max_age_days: u16,
}

/// The package system whose metadata and version rules a source follows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Ecosystem {
    /// Debian's: `InRelease` and `Packages`.
    Apt,
    /// RPM's: `repomd.xml` with a signature beside it. Fedora, whose signature is only on its
    /// packages, cannot be checked this way.
    Rpm,
}

impl fmt::Display for Ecosystem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Apt => "apt",
            Self::Rpm => "rpm",
        })
    }
}

/// A descriptor and the place that states it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfiguredSource {
    #[serde(flatten)]
    pub descriptor: SourceDescriptor,
    pub configured_by: Origin,
}

/// Everything about a source that a decision to trust it is about. A mirror is not part of it:
/// whoever serves the metadata, the same keys have to have signed it for the same release.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourcePolicy {
    pub source_id: SourceId,
    pub ecosystem: Ecosystem,
    pub distribution: String,
    pub release: String,
    pub suite: Option<String>,
    pub origin: String,
    pub arch: String,
    pub repositories: Vec<RepositoryName>,
    pub keyring_sha256: Digest,
}

impl SourcePolicy {
    pub fn new(source: &SourceDescriptor, keyring_sha256: Digest) -> Self {
        Self {
            source_id: source.id.clone(),
            ecosystem: source.ecosystem,
            distribution: source.distribution.clone(),
            release: source.release.clone(),
            suite: source.suite.clone(),
            origin: source.origin.clone(),
            arch: source.arch.clone(),
            repositories: source.repositories.clone(),
            keyring_sha256,
        }
    }

    /// Names exactly this policy. Any change of it gives another revision.
    pub fn revision(&self) -> Digest {
        Digest::of_value(self)
    }

    /// Whether both take the same signed metadata, and differ at most in the repositories.
    pub fn same_authority(&self, other: &Self) -> bool {
        let same_repositories = Self {
            repositories: other.repositories.clone(),
            ..self.clone()
        };
        same_repositories == *other
    }
}

/// Whether Scud may use a source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Trust {
    /// The environment's own package manager decides, by its own configuration.
    Native,
    /// The user approved exactly the current policy.
    Approved,
    /// Nobody approved it yet.
    NotApproved,
    /// An earlier policy was approved, and the source or its keys changed since.
    Changed,
    /// The user disabled it.
    Disabled,
    /// `policy.allowed_sources` leaves it out.
    Excluded,
    /// Its keys cannot be read, so there is no policy that could be trusted.
    NoKeys,
}

/// What is known about the age of a source's metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Freshness {
    /// The last attempt to fetch it succeeded.
    Fetched,
    /// A later attempt failed, so it is what an earlier one left.
    Retained,
    /// It is older than it may get, or older than it says itself.
    Expired,
    /// There is none. Nothing can be said about the packages of this source.
    Unavailable,
}

/// One complete set of metadata that passed every check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    /// The SHA-256 of the signed file, which names every other file by its own.
    pub revision: Digest,
    /// The policy that it was checked under.
    pub policy_revision: Digest,
    /// The keys that signed it, by their fingerprints.
    pub signed_by: Vec<String>,
    pub published_at: Timestamp,
    pub valid_until: Option<Timestamp>,
    pub mirror: String,
    pub pages: Vec<Page>,
    /// The number of different packages.
    pub records: u64,
    /// The number of records that only repeated another one.
    pub repeated: u64,
}

/// The package list of one repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    pub repository: RepositoryName,
    pub file_name: String,
    pub sha256: Digest,
}

/// The last time that Scud tried to fetch the metadata of a source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Attempt {
    pub at: Timestamp,
    /// `None` when it succeeded.
    pub failure: Option<SourceFailure>,
}

/// Why a source could not be used or fetched. Programs match on the code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[error("{message}")]
#[serde(rename_all = "camelCase")]
pub struct SourceFailure {
    pub code: SourceProblem,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SourceProblem {
    NotApproved,
    PolicyChanged,
    Disabled,
    Excluded,
    /// Another Scud process is fetching this source.
    Busy,
    /// Nothing answered, or what answered does not have the metadata.
    Unreachable,
    Timeout,
    /// No key of this source signed the metadata.
    Signature,
    /// It is signed metadata of another origin, release or architecture.
    WrongRelease,
    Expired,
    /// It is dated later than now.
    NotYetValid,
    /// The mirror has older metadata than Scud already had from the same authority.
    MirrorLags,
    /// A file is not the one that the signed metadata names, or cannot be read completely.
    Incomplete,
    /// Two different packages have the same identity.
    Collision,
    /// Scud cannot use its own files or a program that it needs.
    Local,
}

/// A source with everything that decides whether its candidates count.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceReport {
    pub source_id: SourceId,
    /// The backend or package system that owns its metadata.
    pub ecosystem: String,
    /// `None` when the native package manager does not say.
    pub distribution: Option<String>,
    pub release: Option<String>,
    pub trust: Trust,
    /// The policy that counts now. `None` for a native source, whose policy Scud does not make.
    pub policy_revision: Option<Digest>,
    /// Who approved that policy, and when.
    pub approval: Option<SourceApproval>,
    /// The last approval, if it was about another policy. It counts for nothing any more.
    pub replaced: Option<SourceApproval>,
    /// `None` for a native source. Its lists have dates of their own.
    pub freshness: Option<Freshness>,
    pub fetched_at: Option<Timestamp>,
    pub snapshot: Option<Snapshot>,
    pub last_attempt: Option<Attempt>,
    /// The environments that take packages from it.
    pub environments: Vec<EnvironmentId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceApproval {
    pub policy: SourcePolicy,
    /// The approval counts for this user alone.
    pub actor_uid: u32,
    pub approved_at: Timestamp,
}

/// A candidate of any source. Its source, ecosystem, distribution, release, repository, name,
/// version and architecture together are its identity, each as the source writes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogEntry {
    #[serde(flatten)]
    pub candidate: PackageCandidate,
    #[serde(flatten)]
    pub placement: Placement,
}

/// Everything known about one candidate of any source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogDetail {
    #[serde(flatten)]
    pub detail: PackageDetail,
    #[serde(flatten)]
    pub placement: Placement,
    /// Whether the package may be passed on to others. Scud has no verified source for that, so
    /// it is always `None`. `licenses` is what the package system displays, and permits nothing.
    pub redistributable: Option<bool>,
}

/// Where a candidate comes from, where it can go and where it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Placement {
    pub ecosystem: String,
    pub distribution: Option<String>,
    pub release: Option<String>,
    /// The applications that the settings count this package to.
    pub applications: Vec<PackageName>,
    /// The CPU that `arch` stands for in the kernel's spelling. `None` when it fits every CPU or
    /// is not known.
    pub cpu: Option<String>,
    /// Whether this machine has that CPU. It says nothing about the libraries that the package
    /// needs: those come from an environment of its own distribution.
    pub cpu_fits: Option<bool>,
    /// The SHA-256 of the package file, if the metadata names it.
    pub artifact_sha256: Option<Digest>,
    /// The environments that take packages from this source. Empty when there is none yet.
    pub environments: Vec<EnvironmentId>,
    /// Where it is installed, in whatever version. `None` when an environment did not answer.
    pub installed: Option<Vec<InstalledInstance>>,
}

/// One installed package. The environment is part of what it is: the same candidate can be
/// installed in several.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledInstance {
    pub environment_id: EnvironmentId,
    pub name: String,
    pub arch: String,
    pub version_raw: String,
    pub reason: InstallReason,
}

/// Every candidate that an installation could be about, and what became of each.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Routing {
    /// What was asked for, as it was typed.
    pub request: String,
    pub considered: Vec<Considered>,
    /// The environments of other distributions, when a package of a configured source was chosen.
    pub environments: Vec<EnvironmentFit>,
    /// The environment that this command made for the package.
    pub created: Option<EnvironmentId>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Considered {
    #[serde(flatten)]
    pub entry: CatalogEntry,
    pub decision: Decision,
}

/// Why a candidate was chosen or left out. Each reason is about the first thing that applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Decision {
    Selected,
    /// It could be used, and the native package manager has the package too.
    NativePreferred,
    /// It could be used, and the native package manager prefers another repository.
    OtherRepositoryFirst,
    /// It could be used, and so could another source. The request has to name one.
    Ambiguous,
    SourceDisabled,
    /// The source policy leaves it out.
    SourceExcluded,
    /// Its source or keys changed since somebody approved them.
    PolicyChanged,
    /// The metadata is too old to promise that the package is still there.
    StaleMetadata,
    WrongArchitecture,
    /// It changes the host's kernel, drivers, firmware or boot loader, which no root has.
    HostOnly,
}

/// An installation that cannot be planned yet. It has no plan ID, so nobody can approve it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingPlan {
    pub change: ChangeRequest,
    /// The chosen package. Its sizes are its own, without any dependency.
    pub package: CatalogDetail,
    /// What has to exist before a package manager can work out the whole change.
    pub missing: Vec<MissingEnvironment>,
    /// The environment that Scud could make for it. `None` when it has no approved image for that,
    /// or may not make one here.
    pub proposal: Option<EnvironmentProposal>,
    /// Always `false`: which other packages the change needs is not known.
    pub solved: bool,
}

/// An environment that would take packages from the source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MissingEnvironment {
    pub distribution: Option<String>,
    pub release: Option<String>,
    pub arch: String,
}

/// What trusting a source means. Nothing is used before a user approved it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceReview {
    pub policy: SourcePolicy,
    /// The digest of `policy`, which names exactly what is approved.
    pub policy_revision: Digest,
    /// The keys in the keyring, by their fingerprints.
    pub keys: Vec<String>,
    /// The last approval, if it was about another policy. The metadata that was fetched under it
    /// does not count any more.
    pub replaces: Option<SourceApproval>,
    pub approved: bool,
}

/// What disabling or enabling a source means. It never changes or removes a package.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceSwitch {
    pub source_id: SourceId,
    pub enabled: bool,
    /// The changes that are not possible while the source is disabled, for each environment.
    pub blocked: Vec<BlockedChanges>,
    /// The installed packages that came from this source and get no update while it is disabled.
    /// `None` when an environment does not say where its packages came from.
    pub dependants: Option<Vec<InstalledInstance>>,
    /// Whether this was recorded, or only shown.
    pub applied: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlockedChanges {
    pub environment_id: EnvironmentId,
    pub changes: Vec<ChangeRequest>,
}

/// The record of a package as its own package system wrote it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RawRecord {
    /// The adapter that read it.
    pub adapter: BackendId,
    /// The format and its version, such as `deb822-1`.
    pub format: String,
    pub text: String,
}

/// The CPU in the kernel's spelling that a distribution's architecture stands for.
pub fn cpu(arch: &str) -> Option<&'static str> {
    Some(match arch {
        "amd64" | "x86_64" => "x86_64",
        "arm64" | "aarch64" => "aarch64",
        "i386" | "i486" | "i586" | "i686" => "i686",
        "armhf" | "armv7h" | "armv7hl" => "armv7l",
        "ppc64el" | "ppc64le" => "ppc64le",
        "riscv64" => "riscv64",
        "s390x" => "s390x",
        _ => return None,
    })
}
