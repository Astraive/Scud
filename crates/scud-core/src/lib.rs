//! The contract between Scud's frontends and its package backends.
//!
//! A request becomes a [`PackageSelector`], [`EffectiveSettings`] decide where it may go, the
//! [`Router`] binds it to one [`Target`] and dispatches it to that target's [`Backend`], and the
//! result leaves as an [`Envelope`] whose [`Status`] also fixes the process exit code.

mod backend;
mod envelope;
mod environment;
mod error;
mod identifier;
mod inventory;
mod router;
mod runtime;
mod selector;
mod settings;
mod status;
mod target;
mod timestamp;

pub use backend::{
    ApplyOutcome, Backend, BackendFailure, Capability, InstallReason, InstalledPackage, Lookup,
    Operation, PackageCandidate, PackageDetail, PackageIndex, PackageRequest, StateCode,
};
pub use envelope::{Diagnostic, Envelope, Payload, SCHEMA_VERSION, Severity};
pub use environment::{
    BaseImage, Environment, EnvironmentError, EnvironmentPayload, EnvironmentState,
    EnvironmentView, GuestIdentity, ImageDigest, Keyring, OwnedStorage, Repository, Retirement,
    RootGeneration, StorageKind, Transition,
};
pub use error::{Cause, Domain, Error, Retry};
pub use identifier::{
    BackendId, EnvironmentId, EnvironmentName, IdentifierError, PackageName, RepositoryName,
    RequestId, SourceId,
};
pub use inventory::{
    Change, ChangeCause, ChangeKind, Inventory, Observation, ObservedPackage, Ownership,
};
pub use router::{Answer, Router};
pub use runtime::{
    ContainerCycle, HostKind, HostReport, IdMapping, RuntimeProblem, RuntimeReport, StorageReport,
};
pub use selector::{PackageSelector, Relation, SelectorError, VersionConstraint};
pub use settings::{
    EffectiveSettings, Layer, LayerSettings, Origin, OverriddenSetting, RefusedSource, Setting,
    SettingsError, SourceLimit, SourceRestriction,
};
pub use status::Status;
pub use target::{EnvironmentRecord, Generation, Owner, Scope, Target, TargetIdentity};
pub use timestamp::Timestamp;
