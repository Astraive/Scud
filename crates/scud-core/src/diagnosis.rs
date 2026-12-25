//! What needs attention, and one operation without what is about a person.

use std::{collections::BTreeMap, fmt, path::PathBuf};

use serde::{Deserialize, Serialize};

use crate::{
    ApprovalMethod, BackendId, BlockerCode, ChangeRequest, CheckpointId, Effect, EnvironmentId,
    Generation, InstallReason, NoRecovery, OutcomeState, PlanId, Scope, Timestamp,
    TransactionState,
};

/// What a backend sees of its environment without starting or changing anything.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Examination {
    /// The package manager's own lock, if there is one now.
    pub lock: Option<NativeLock>,
    /// Where its packages, their files and its records are.
    pub places: Vec<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeLock {
    pub path: PathBuf,
    /// The processes of the package manager that this user can see.
    pub processes: Vec<u32>,
    /// Whether it is older than the last start of the machine.
    pub predates_boot: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ConcernCode {
    /// Nobody knows how an operation ended.
    OperationUnresolved,
    /// A change did not end as planned.
    NeedsRepair,
    /// The record has an environment in the middle of something.
    EnvironmentNotReady,
    /// The container runtime does not have the current root of an environment.
    RootMissing,
    /// The container runtime did not say how a root is.
    RootUnknown,
    /// The container runtime does not have what a checkpoint stored.
    CheckpointMissing,
    /// The container runtime did not say whether it has it.
    CheckpointUnknown,
    /// The container runtime has a problem of its own.
    RuntimeNotReady,
    /// The native package manager's lock, while a process of it runs.
    NativeLockHeld,
    /// The same without any process of it.
    NativeLockLeft,
    /// The native package manager did not say how it is.
    NativeUnreadable,
    RecordUnreadable,
    RoomLow,
    RoomUnknown,
}

impl fmt::Display for ConcernCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::OperationUnresolved => "operation-unresolved",
            Self::NeedsRepair => "needs-repair",
            Self::EnvironmentNotReady => "environment-not-ready",
            Self::RootMissing => "root-missing",
            Self::RootUnknown => "root-unknown",
            Self::CheckpointMissing => "checkpoint-missing",
            Self::CheckpointUnknown => "checkpoint-unknown",
            Self::RuntimeNotReady => "runtime-not-ready",
            Self::NativeLockHeld => "native-lock-held",
            Self::NativeLockLeft => "native-lock-left",
            Self::NativeUnreadable => "native-unreadable",
            Self::RecordUnreadable => "record-unreadable",
            Self::RoomLow => "room-low",
            Self::RoomUnknown => "room-unknown",
        })
    }
}

/// One thing that needs attention.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Concern {
    pub code: ConcernCode,
    /// The environment that it is about. `None` when it is about several, or nobody knows.
    pub environment_id: Option<EnvironmentId>,
    /// Whether Scud could look at it. If not, more may be wrong there.
    pub examined: bool,
    /// For people.
    pub message: String,
    /// The command that leads on.
    pub next: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Diagnosis {
    /// Whose environments and records were looked at, beside those of the machine.
    pub owner_uid: u32,
    pub findings: Vec<Concern>,
}

/// One recorded operation as somebody else may read it.
///
/// Everything here was chosen. What a record has besides, now or later, is only counted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Inspection {
    pub operation_id: String,
    /// Of Scud now and then, and of the native package manager.
    pub versions: BTreeMap<String, String>,
    pub place: InspectedPlace,
    pub plan: InspectedPlan,
    /// `None` when nobody had to agree.
    pub approval: Option<InspectedApproval>,
    /// The operations that this one was to finish.
    pub repairs: Vec<String>,
    /// How many files passed the native checks.
    pub verified_files: usize,
    pub started_at: Timestamp,
    pub history: Vec<InspectedStep>,
    /// Whether the package manager said that it succeeded. `None` while it has said nothing.
    pub reported_success: Option<bool>,
    /// `None` while nobody knows.
    pub outcome: Option<InspectedOutcome>,
    /// `None` in older records.
    pub recovery: Option<InspectedRecovery>,
    /// What `scud doctor` finds for this root.
    pub findings: Vec<ConcernCode>,
    pub left_out: LeftOut,
    /// The free text, if somebody asked for it. Scripts can print anything.
    pub messages: Option<Vec<InspectedText>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InspectedPlace {
    pub environment_id: EnvironmentId,
    pub backend: BackendId,
    pub scope: Scope,
    pub generation: Option<Generation>,
    /// `None` for the host, and for a root that Scud has no record of any more.
    pub system: Option<InspectedSystem>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InspectedSystem {
    pub distribution: String,
    pub release: String,
    pub arch: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InspectedPlan {
    pub id: PlanId,
    pub change: ChangeRequest,
    /// The name alone. `None` for an update.
    pub package: Option<String>,
    pub actions: Vec<InspectedAction>,
    pub blockers: Vec<BlockerCode>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InspectedAction {
    pub effect: Effect,
    pub name: String,
    pub arch: String,
    pub before: Option<String>,
    pub after: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InspectedApproval {
    pub method: ApprovalMethod,
    pub at: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InspectedStep {
    pub state: TransactionState,
    pub at: Timestamp,
    /// Since the state before. `None` for the first one, and if the clock went back.
    pub seconds: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InspectedOutcome {
    pub state: OutcomeState,
    pub at: Timestamp,
    pub changes: Vec<InspectedChange>,
    /// How many ways there are in which the packages differ from the plan.
    pub problems: usize,
    /// How many scripts, hooks and other steps failed.
    pub failed_steps: usize,
}

/// Whether there was a way back from the change, and what became of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum InspectedRecovery {
    Checkpoint {
        id: CheckpointId,
        bytes: u64,
        now: CheckpointNow,
    },
    None {
        reason: NoRecovery,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CheckpointNow {
    Kept,
    /// Scud has removed it, for example because a newer update took its place.
    Removed,
    /// Scud's record has it, and the container runtime does not.
    Missing,
    /// The record or the container runtime did not say.
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InspectedChange {
    pub name: String,
    pub arch: String,
    pub before: Option<InspectedPackage>,
    pub after: Option<InspectedPackage>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InspectedPackage {
    pub version: String,
    pub reason: InstallReason,
    /// Whether it is only partly installed.
    pub incomplete: bool,
}

/// How much of each kind the record has that is not shown.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LeftOut {
    /// Names that people gave: to the environment, to whoever asked, and to a source of their own.
    pub names: usize,
    /// Numbers of users.
    pub users: usize,
    pub requests: usize,
    /// Shared directories and files that somebody has to compare.
    pub paths: usize,
    /// Addresses of repositories.
    pub addresses: usize,
    /// Everything that a package manager, a script or Scud wrote for people.
    pub messages: usize,
    /// Values that do not look like what they should be.
    pub unexpected: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InspectedText {
    pub kind: TextKind,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TextKind {
    Blocker,
    Remark,
    Message,
    FailedStep,
    NewConfiguration,
    Problem,
}

impl fmt::Display for TextKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Blocker => "blocker",
            Self::Remark => "remark",
            Self::Message => "message",
            Self::FailedStep => "failed step",
            Self::NewConfiguration => "new configuration",
            Self::Problem => "problem",
        })
    }
}
