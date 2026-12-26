//! The contract between Scud's frontends and its package backends.
//!
//! A request becomes a [`PackageSelector`], [`EffectiveSettings`] decide where it may go, the
//! [`Router`] binds it to one [`Target`] and dispatches it to that target's [`Backend`], and the
//! result leaves as an [`Envelope`] whose [`Status`] also fixes the process exit code.
//!
//! A change takes a longer way. The backend's [`Proposal`] becomes a [`Plan`] with a [`PlanId`],
//! an [`Approval`] and [`Evidence`] turn that into an [`AuthorizedPlan`], and only that can be
//! applied. The [`Receipt`] says what a fresh look at the environment found afterwards.

mod access;
mod backend;
mod diagnosis;
mod digest;
mod envelope;
mod environment;
mod error;
mod export;
mod history;
mod identifier;
mod intent;
mod inventory;
mod placement;
mod plan;
mod receipt;
mod recovery;
mod reuse;
mod router;
mod runtime;
mod selector;
mod settings;
mod source;
mod status;
mod target;
mod timestamp;

pub use access::{Access, Resource, Share, ShareRequest, access};
pub use backend::{
    Backend, BackendFailure, Capability, InstallReason, InstalledPackage, Lookup, Operation,
    PackageCandidate, PackageDetail, PackageIndex, PackageRequest, StateCode,
};
pub use diagnosis::{
    CheckpointNow, Concern, ConcernCode, Diagnosis, Examination, InspectedAction,
    InspectedApproval, InspectedChange, InspectedOutcome, InspectedPackage, InspectedPlace,
    InspectedPlan, InspectedRecovery, InspectedStep, InspectedSystem, InspectedText, Inspection,
    LeftOut, NativeLock, TextKind,
};
pub use digest::{Digest, DigestError};
pub use envelope::{Diagnostic, Envelope, Payload, RootResults, SCHEMA_VERSION, Severity};
pub use environment::{
    BaseImage, Environment, EnvironmentError, EnvironmentPayload, EnvironmentState,
    EnvironmentView, GuestIdentity, ImageDigest, Keyring, LostOperation, OwnedStorage, Repository,
    Retirement, RootGeneration, StorageKind, Transition,
};
pub use error::{Cause, Domain, Error, Retry};
pub use export::{
    DefaultHandler, EntryPoints, Export, ExportChange, ExportEffect, ExportError, ExportKind,
    ExportState, Finding, FindingCode, HandlerChange, HandlerChoice, InspectedExport, ManagedFile,
    Provider,
};
pub use history::{Authority, Event, HistoryError, TransactionState};
pub use identifier::{
    BackendId, CheckpointId, EnvironmentId, EnvironmentName, ExportId, IdentifierError,
    PackageName, RepositoryName, RequestId, SourceId,
};
pub use intent::{
    Dependent, Intent, KeptData, Release, Removal, Requester, RequesterError, Retention,
    RetentionReason,
};
pub use inventory::{
    Change, ChangeCause, ChangeKind, Difference, Inventory, Observation, ObservedPackage,
    Ownership, differences,
};
pub use placement::HostComponent;
pub use plan::{
    Action, ActionCause, Approval, ApprovalMethod, Artifact, AuthorizedPlan, Blocker, BlockerCode,
    ChangeRequest, Component, Effect, Evidence, Impact, Inputs, Leftovers, NotAuthorized,
    PackageChange, Plan, PlanId, PlanIdError, Policy, Proposal, SignatureVerdict, SourceTrust,
};
pub use receipt::{Asked, Completion, Ending, Outcome, OutcomeState, Receipt};
pub use recovery::{Checkpoint, CheckpointRequester, NoRecovery, Recovery, StoredCheckpoint};
pub use reuse::{EnvironmentFit, EnvironmentProposal, Misfit, ProposedEnvironment};
pub use router::{Answer, Router};
pub use runtime::{
    ContainerCycle, HostKind, HostReport, IdMapping, ObservedRoot, RootState, RuntimeProblem,
    RuntimeReport, StorageReport,
};
pub use selector::{PackageSelector, Relation, SelectorError, VersionConstraint};
pub use settings::{
    Application, EffectiveSettings, Layer, LayerSettings, Origin, OverriddenSetting, RefusedSource,
    Setting, SettingsError, SourceLimit, SourceRestriction,
};
pub use source::{
    Attempt, BlockedChanges, CatalogDetail, CatalogEntry, ConfiguredSource, Considered, Decision,
    Ecosystem, Freshness, InstalledInstance, MissingEnvironment, Page, PendingPlan, Placement,
    RawRecord, Routing, Snapshot, SourceApproval, SourceDescriptor, SourceFailure, SourcePolicy,
    SourceProblem, SourceReport, SourceReview, SourceSwitch, Trust, cpu,
};
pub use status::Status;
pub use target::{
    EnvironmentRecord, Generation, Owner, Scope, Target, TargetIdentity, Userland,
    UserlandRepository,
};
pub use timestamp::Timestamp;
