use std::{collections::BTreeMap, fmt, str::FromStr};

use serde::{Deserialize, Serialize};

use crate::{
    Access, BackendId, ChangeRequest, Checkpoint, CheckpointId, Difference, Digest, Domain,
    EnvironmentId, EnvironmentName, Generation, InstalledPackage, ObservedRoot, Owner, RequestId,
    Retry, RuntimeProblem, RuntimeReport, Scope, Share, SourceId, Status, TargetIdentity,
    Timestamp,
};

/// The digest of an image index or manifest, as registries write it: `sha256:` and 64 digits.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ImageDigest(String);

impl ImageDigest {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for ImageDigest {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let digits = text.strip_prefix("sha256:").unwrap_or_default();
        if digits.len() == 64
            && digits
                .bytes()
                .all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'))
        {
            Ok(Self(text.to_owned()))
        } else {
            Err("an image digest is `sha256:` and 64 lowercase hexadecimal digits".to_owned())
        }
    }
}

impl TryFrom<String> for ImageDigest {
    type Error = String;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.parse()
    }
}

impl From<ImageDigest> for String {
    fn from(digest: ImageDigest) -> Self {
        digest.0
    }
}

impl fmt::Display for ImageDigest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The approved image that a root starts from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BaseImage {
    /// Registry and repository, such as `docker.io/library/ubuntu`.
    pub origin: String,
    /// The tag that was looked up when the image was approved. Scud never resolves it again.
    pub tag: String,
    /// The list of all architectures.
    pub index_digest: ImageDigest,
    /// The image for this root's architecture, one entry of that list.
    pub manifest_digest: ImageDigest,
}

/// A package repository of a guest, and the keyring inside that guest which has to sign it.
///
/// For DNF, the address is the one of the metalink, a suite is the ID of a repository, and there
/// are no components.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Repository {
    pub uri: String,
    pub suites: Vec<String>,
    pub components: Vec<String>,
    pub signed_by: String,
    /// The only signed release of a suite that may be used, if the suite moves to other packages
    /// under the same name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub snapshots: BTreeMap<String, Digest>,
}

/// What programs inside the root said about it. Nothing here is copied from the request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct GuestIdentity {
    pub distribution: String,
    pub release: String,
    /// The package manager's own name, such as `amd64`.
    pub package_arch: String,
    /// The versions of the programs that keep its packages, such as `apt` and `dpkg`.
    pub tools: BTreeMap<String, String>,
    pub repositories: Vec<Repository>,
    pub keyrings: Vec<Keyring>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Keyring {
    pub path: String,
    pub sha256: String,
}

/// Where one generation of a root stands. Only [`Ready`](Self::Ready) and
/// [`Running`](Self::Running) roots may be used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum EnvironmentState {
    /// Being built. No name leads to it as a usable root.
    Provisioning,
    /// Building it failed. It never was usable and never will be.
    Failed,
    Ready,
    Running,
    /// A change of its packages is under way, or was interrupted.
    Updating,
    /// A change did not end as planned.
    NeedsRepair,
    /// A newer generation took its place. The root still exists.
    Superseded,
    Archived,
    Removing,
    Removed,
}

impl EnvironmentState {
    pub const ALL: [Self; 10] = [
        Self::Provisioning,
        Self::Failed,
        Self::Ready,
        Self::Running,
        Self::Updating,
        Self::NeedsRepair,
        Self::Superseded,
        Self::Archived,
        Self::Removing,
        Self::Removed,
    ];

    /// Whether the state may follow this one at all. Two steps need more than permission:
    /// `Provisioning` to `Ready` needs an observed guest, and `Superseded` needs a successor.
    pub fn may_become(self, next: Self) -> bool {
        use EnvironmentState::{
            Archived, Failed, NeedsRepair, Provisioning, Ready, Removed, Removing, Running,
            Superseded, Updating,
        };
        matches!(
            (self, next),
            (Provisioning, Ready | Failed)
                | (Failed, Removed)
                | (Ready, Running | Updating | Superseded | Archived | Removing)
                | (Running, Ready)
                | (Updating, Ready | NeedsRepair)
                | (NeedsRepair, Ready | Updating | Superseded | Removing)
                | (Superseded | Archived, Removing)
                | (Removing, Removed)
        )
    }

    pub fn is_usable(self) -> bool {
        matches!(self, Self::Ready | Self::Running)
    }

    /// Whether the runtime still holds something for a root in this state.
    pub fn has_root(self) -> bool {
        !matches!(self, Self::Failed | Self::Removed)
    }
}

impl fmt::Display for EnvironmentState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(match self {
            Self::Provisioning => "provisioning",
            Self::Failed => "failed",
            Self::Ready => "ready",
            Self::Running => "running",
            Self::Updating => "updating",
            Self::NeedsRepair => "needs-repair",
            Self::Superseded => "superseded",
            Self::Archived => "archived",
            Self::Removing => "removing",
            Self::Removed => "removed",
        })
    }
}

/// One root: what it was made from, where it stands and what was found inside it. Everything but
/// the state is written once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RootGeneration {
    pub generation: Generation,
    pub state: EnvironmentState,
    pub request_id: RequestId,
    pub created_at: Timestamp,
    pub distribution: SourceId,
    pub release: String,
    pub arch: String,
    /// The approved image that the root, or the checkpoint that it was made from, goes back to.
    pub image: BaseImage,
    /// `None` when the root was made from the approved image itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restored_from: Option<CheckpointId>,
    /// The repositories that the root may use.
    pub repositories: Vec<Repository>,
    pub backend: BackendId,
    /// The runtime's version when the root was made.
    pub backend_version: String,
    /// The runtime's name for the writable root. Only this generation writes to it.
    pub root: String,
    /// `None` until the root was looked at from inside.
    pub guest: Option<GuestIdentity>,
    /// The directories of the user that the root sees. Nothing else of the host is in it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shares: Vec<Share>,
    /// The packages that the root started with. `None` until it is ready.
    pub starting_inventory: Option<Vec<InstalledPackage>>,
    /// Why building it failed.
    pub failure: Option<String>,
}

/// An environment and every generation it ever had.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Environment {
    pub environment_id: EnvironmentId,
    #[serde(flatten)]
    pub owner: Owner,
    /// The generation that the environment's name stands for. `None` until one was ready.
    pub current: Option<Generation>,
    /// The runtime's names for persistent data. It belongs to the environment, not to a root.
    pub data_volumes: Vec<String>,
    /// Oldest first.
    pub generations: Vec<RootGeneration>,
    /// Oldest first.
    #[serde(default)]
    pub checkpoints: Vec<Checkpoint>,
}

impl Environment {
    pub fn generation(&self, generation: Generation) -> Option<&RootGeneration> {
        self.generations
            .iter()
            .find(|root| root.generation == generation)
    }

    pub fn checkpoint(&self, id: &CheckpointId) -> Option<&Checkpoint> {
        self.checkpoints.iter().find(|one| one.id == *id)
    }

    /// The current root, or the newest one while none has ever been ready.
    pub fn root(&self) -> &RootGeneration {
        self.current
            .and_then(|current| self.generation(current))
            .or(self.generations.last())
            .expect("an environment is created with its first generation")
    }

    pub fn state(&self) -> EnvironmentState {
        self.root().state
    }
}

/// An environment with the name that currently leads to it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvironmentView {
    /// `None` when its name was given to another environment or freed.
    pub name: Option<EnvironmentName>,
    pub state: EnvironmentState,
    #[serde(flatten)]
    pub environment: Environment,
}

impl EnvironmentView {
    pub fn identity(&self) -> TargetIdentity {
        let environment = &self.environment;
        TargetIdentity {
            environment_id: environment.environment_id.clone(),
            name: match &self.name {
                Some(name) => name.to_string(),
                None => environment.environment_id.to_string(),
            },
            backend: environment.root().backend.clone(),
            owner: environment.owner,
            generation: environment.current,
        }
    }
}

/// One step of an environment, with what was true before and after it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Transition {
    pub environment_id: EnvironmentId,
    #[serde(flatten)]
    pub owner: Owner,
    /// The generation that the step was about.
    pub generation: Generation,
    pub state_before: Option<EnvironmentState>,
    pub state_after: EnvironmentState,
    pub name_before: Option<EnvironmentName>,
    pub name_after: Option<EnvironmentName>,
    pub current_before: Option<Generation>,
    pub current_after: Option<Generation>,
    pub registry_revision_before: u64,
    pub registry_revision_after: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StorageKind {
    /// Read-only and shared by every root that starts from it.
    BaseImage,
    /// The writable part of one generation.
    Root,
    /// What a root was at one moment. It shares the base image with the roots.
    Checkpoint,
    /// Persistent data of one environment.
    DataVolume,
}

/// One storage item and who answers for it. Only a base image has more than one user and no owner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OwnedStorage {
    pub kind: StorageKind,
    /// The runtime's name, or the digest of an image.
    pub name: String,
    pub owner: Option<EnvironmentId>,
    pub used_by: Vec<EnvironmentId>,
    /// Only for a checkpoint. The size of everything else changes, and only the runtime knows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
}

/// What removing an environment takes away and what it leaves.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Retirement {
    pub roots: Vec<String>,
    /// The runtime's names of the checkpoints.
    pub checkpoints: Vec<String>,
    /// Images that no other environment of this registry uses. The runtime keeps them.
    pub unused_images: Vec<ImageDigest>,
    /// Persistent data. It is never removed together with a root.
    pub kept_volumes: Vec<String>,
}

/// The result of an environment command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged, rename_all_fields = "camelCase")]
pub enum EnvironmentPayload {
    Runtime {
        runtime: Box<RuntimeReport>,
    },
    List {
        environments: Vec<EnvironmentView>,
        storage: Vec<OwnedStorage>,
        /// The current root of every environment that has one.
        observed: Vec<ObservedRoot>,
    },
    /// An environment that would see something of the user's, and that nobody agreed to yet.
    AccessPreview {
        name: EnvironmentName,
        distribution: SourceId,
        release: String,
        shares: Vec<Share>,
        access: Vec<Access>,
    },
    /// A removal that nobody agreed to yet.
    Preview {
        environment: Box<EnvironmentView>,
        retirement: Retirement,
    },
    CheckpointTaken {
        environment: Box<EnvironmentView>,
        checkpoint: CheckpointId,
        /// The directories of the root that are not in it.
        excluded: Vec<String>,
        transitions: Vec<Transition>,
    },
    /// A way back that nobody agreed to yet.
    RollbackPreview {
        environment: Box<EnvironmentView>,
        checkpoint: CheckpointId,
        /// What would be another one, with the packages of now as `before`. `None` when nobody can
        /// read those.
        packages: Option<Vec<Difference>>,
        /// The operations whose effect would be lost, oldest first.
        lost: Vec<LostOperation>,
        /// The root that stays beside the new one, with every file that is newer than the
        /// checkpoint.
        kept_root: String,
        /// Persistent data and shared directories. They stay as they are now.
        kept_data: Vec<String>,
    },
    Changed {
        environment: Box<EnvironmentView>,
        /// Empty when the request had been carried out before.
        transitions: Vec<Transition>,
        removed: Option<Retirement>,
    },
    Inspect {
        environment: Box<EnvironmentView>,
        /// What the current root can reach.
        access: Vec<Access>,
        /// Every root that should exist.
        observed: Vec<ObservedRoot>,
    },
}

/// A recorded change of packages that a rollback takes back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LostOperation {
    pub operation_id: String,
    pub change: ChangeRequest,
    /// `None` for an update.
    pub package: Option<String>,
    pub started_at: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EnvironmentError {
    #[error("there is no environment `{0}`")]
    Unknown(String),
    #[error("`{name}` is the name of more than one environment ({}); name one by its ID or with `--scope`", places(.found))]
    Ambiguous {
        name: String,
        found: Vec<(Scope, EnvironmentId)>,
    },
    #[error("the name `{name}` already belongs to {environment}")]
    NameTaken {
        name: EnvironmentName,
        environment: EnvironmentId,
    },
    #[error("`{0}` cannot be a name, because it would look like something else")]
    ReservedName(EnvironmentName),
    #[error("request `{request}` was used before to create something else")]
    RequestConflict { request: RequestId },
    #[error("request `{request}` failed before ({failure}); use a new request")]
    RequestFailed { request: RequestId, failure: String },
    #[error("{environment} belongs to another {what}")]
    OtherAuthority {
        environment: EnvironmentId,
        what: &'static str,
    },
    #[error(
        "generation {} of {environment} is not the current one{}",
        .asked.0,
        .current.map(|current| format!(", which is {}", current.0)).unwrap_or_default()
    )]
    StaleGeneration {
        environment: EnvironmentId,
        asked: Generation,
        current: Option<Generation>,
    },
    #[error("{environment} is {state}, so this is not possible")]
    NotReady {
        environment: EnvironmentId,
        state: EnvironmentState,
    },
    #[error("the root of {0} is missing in the container runtime; a rebuild makes a new one")]
    RootMissing(EnvironmentId),
    #[error("no checkpoint of {environment} was taken: {reason}")]
    CheckpointRefused {
        environment: EnvironmentId,
        reason: String,
    },
    #[error("the packages of {0} changed in the meantime")]
    PackagesChanged(EnvironmentId),
    #[error(
        "there is no checkpoint `{0}` any more: it was removed, or a newer update took its place"
    )]
    CheckpointGone(CheckpointId),
    #[error("the checkpoint `{0}` is not finished, so nobody can go back to it")]
    CheckpointUnfinished(CheckpointId),
    #[error("the container runtime no longer has what the checkpoint `{0}` stored")]
    CheckpointMissing(CheckpointId),
    #[error("the root of generation {} was made from the checkpoint `{id}` and needs it", .generation.0)]
    CheckpointInUse {
        id: CheckpointId,
        generation: Generation,
    },
    #[error("this needs a terminal for input and output")]
    TerminalRequired,
    #[error("the program cannot show a window here: {0}")]
    DisplayUnavailable(String),
    #[error("there is no program `{0}` that can be started in the root")]
    CommandNotFound(String),
    #[error(
        "{0} was replaced while the root runs, which still has the old directory; \
         end the programs in the environment and try again"
    )]
    DirectoryReplaced(String),
    #[error("a root that is {from} cannot become {to}")]
    IllegalTransition {
        from: EnvironmentState,
        to: EnvironmentState,
    },
    #[error("{name} already belongs to {owner}")]
    StorageOwned { name: String, owner: EnvironmentId },
    #[error("another Scud command is working on {0}")]
    Busy(EnvironmentId),
    #[error("no image is approved for {distribution} {release} on {arch}")]
    ImageNotApproved {
        distribution: SourceId,
        release: String,
        arch: String,
    },
    #[error("nothing was shared: {}", .0.join("; "))]
    ShareRefused(Vec<String>),
    #[error("the image is not the approved one: {0}")]
    ImageMismatch(String),
    #[error("the root is not what was asked for: {}", .0.join("; "))]
    GuestMismatch(Vec<String>),
    #[error("this machine cannot hold an environment yet: {}", messages(.0))]
    RuntimeNotReady(Box<RuntimeReport>),
    #[error("the container runtime failed: {0}")]
    Runtime(String),
    #[error("Scud's record of environments cannot be used: {0}")]
    Record(String),
    #[error("Scud creates and changes environments in user scope only")]
    UserScopeOnly,
    #[error("this Scud has no place or no container runtime for environments")]
    Unsupported,
}

fn places(found: &[(Scope, EnvironmentId)]) -> String {
    let places: Vec<_> = found
        .iter()
        .map(|(scope, id)| format!("{id} in {scope} scope"))
        .collect();
    places.join(", ")
}

fn messages(report: &RuntimeReport) -> String {
    let messages: Vec<_> = report
        .problems
        .iter()
        .map(|problem: &RuntimeProblem| problem.message.as_str())
        .collect();
    messages.join("; ")
}

impl EnvironmentError {
    pub(crate) fn classify(&self) -> (&'static str, Domain, Status, Retry) {
        use Status::{Failed, Rejected, Unauthorized, VerificationFailed};
        let (code, domain, status, retry) = match self {
            Self::Unknown(_) => ("target-not-configured", Domain::Target, Rejected, None),
            Self::Ambiguous { .. } => ("target-ambiguous", Domain::Target, Rejected, None),
            Self::NameTaken { .. } | Self::ReservedName(_) => {
                ("environment-name-taken", Domain::Request, Rejected, None)
            }
            Self::RequestConflict { .. } | Self::RequestFailed { .. } => {
                ("request-already-used", Domain::Request, Rejected, None)
            }
            Self::OtherAuthority { .. } => {
                ("target-of-another-owner", Domain::Target, Rejected, None)
            }
            Self::StaleGeneration { .. } => ("stale-generation", Domain::Target, Rejected, None),
            Self::NotReady { .. } | Self::IllegalTransition { .. } => {
                ("environment-not-ready", Domain::Target, Rejected, None)
            }
            Self::RootMissing(_) => ("root-missing", Domain::Target, Rejected, None),
            Self::CheckpointRefused { .. } => (
                "checkpoint-refused",
                Domain::Target,
                Rejected,
                Some(Retry::Safe),
            ),
            Self::PackagesChanged(_) => ("stale-plan", Domain::Target, Rejected, None),
            Self::CheckpointGone(_) => ("checkpoint-gone", Domain::Target, Rejected, None),
            Self::CheckpointUnfinished(_) => {
                ("checkpoint-unfinished", Domain::Target, Rejected, None)
            }
            Self::CheckpointMissing(_) => ("checkpoint-missing", Domain::Target, Rejected, None),
            Self::CheckpointInUse { .. } => ("checkpoint-in-use", Domain::Target, Rejected, None),
            Self::TerminalRequired => ("terminal-required", Domain::Request, Rejected, None),
            Self::DisplayUnavailable(_) => ("display-unavailable", Domain::Target, Rejected, None),
            Self::CommandNotFound(_) => ("command-not-found", Domain::Request, Rejected, None),
            Self::DirectoryReplaced(_) => (
                "directory-replaced",
                Domain::Target,
                Rejected,
                Some(Retry::Safe),
            ),
            Self::StorageOwned { .. } => ("storage-already-owned", Domain::Store, Rejected, None),
            Self::Busy(_) => ("environment-busy", Domain::Store, Failed, Some(Retry::Safe)),
            Self::ImageNotApproved { .. } => {
                ("image-not-approved", Domain::Policy, Unauthorized, None)
            }
            Self::ShareRefused(_) => ("share-refused", Domain::Capability, Rejected, None),
            Self::ImageMismatch(_) => ("image-mismatch", Domain::Backend, VerificationFailed, None),
            Self::GuestMismatch(_) => ("guest-mismatch", Domain::Backend, VerificationFailed, None),
            Self::RuntimeNotReady(_) => ("runtime-not-ready", Domain::Capability, Rejected, None),
            Self::Runtime(_) => ("runtime-failed", Domain::Backend, Failed, Some(Retry::Safe)),
            Self::Record(_) => (
                "environment-record-unusable",
                Domain::Store,
                Failed,
                Some(Retry::AfterReconcile),
            ),
            Self::UserScopeOnly | Self::Unsupported => {
                ("missing-capability", Domain::Capability, Rejected, None)
            }
        };
        (code, domain, status, retry.unwrap_or(Retry::Never))
    }
}
