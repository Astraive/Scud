use serde::{Deserialize, Serialize};

use crate::{
    BackendFailure, BackendId, Blocker, Capability, Component, Digest, EnvironmentError,
    EnvironmentFit, EnvironmentId, ExportError, HostComponent, IdentifierError, Misfit, NoRecovery,
    Operation, Origin, PackageName, PackageSelector, RequestId, Requester, RequesterError, Scope,
    SelectorError, SettingsError, SourceFailure, SourceId, SourceProblem, Status, TargetIdentity,
};

/// A failed operation: what went wrong, during which operation and, once resolved, where.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{cause}")]
pub struct Error {
    pub cause: Box<Cause>,
    pub operation: Option<Operation>,
    pub target: Option<Box<TargetIdentity>>,
}

impl Error {
    pub fn new(cause: impl Into<Cause>, operation: Option<Operation>) -> Self {
        Self {
            cause: Box::new(cause.into()),
            operation,
            target: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Cause {
    /// The command line itself is malformed.
    #[error("{0}")]
    Arguments(String),
    #[error(transparent)]
    Identifier(#[from] IdentifierError),
    #[error(transparent)]
    Selector(#[from] SelectorError),
    #[error(transparent)]
    Settings(#[from] SettingsError),
    #[error("environment `{environment}` does not serve source `{requested}`")]
    SourceConflict {
        requested: SourceId,
        environment: EnvironmentId,
    },
    #[error("environment `{environment}` is not in {scope} scope, which {scoped_by} asks for")]
    ScopeConflict {
        environment: EnvironmentId,
        scope: Scope,
        scoped_by: Origin,
    },
    #[error("source `{refused}` is excluded by {excluded_by}")]
    SourceRefused {
        refused: SourceId,
        excluded_by: Origin,
    },
    #[error(
        "source `{source_id}` means two things: {first} and {second} both define it; give one of them another ID"
    )]
    SourceIdReused {
        source_id: SourceId,
        first: String,
        second: String,
    },
    #[error(
        "version `{0}` has no meaning for several package systems at once; name the source, as in `source:package`"
    )]
    IncomparableVersions(String),
    /// Nothing was found, and a source could not say whether it has the package.
    #[error("no match in what Scud has, but that is no proof that there is none: {}", .0.join("; "))]
    InsufficientEvidence(Vec<String>),
    /// Something that `scud doctor` looks at could not be looked at.
    #[error("Scud could not look at everything, so more may be wrong: {}", .0.join("; "))]
    NotExamined(Vec<String>),
    /// Some source has the package, and none of the candidates may be used.
    #[error("`{package}` cannot be installed: {}", .reasons.join("; "))]
    NoEligibleCandidate {
        package: String,
        reasons: Vec<String>,
    },
    #[error(
        "{package} can only be installed in an environment of {userland}, and {}",
        none_fits(.unfit)
    )]
    EnvironmentRequired {
        package: String,
        userland: String,
        /// Those of the same userland, with the reasons against each.
        unfit: Vec<EnvironmentFit>,
    },
    #[error(
        "the package manager of `{environment}` would not install the file of `{package}` that its \
         source lists{}", .listed.as_ref().map_or_else(
            || ", because the list has no SHA-256 of it".to_owned(),
            |digest| format!(" with the SHA-256 {digest}")
        )
    )]
    AnotherFile {
        package: String,
        environment: EnvironmentId,
        listed: Option<Digest>,
    },
    #[error("`{application}` is an application and no package; name one of its packages: {}", .packages.join(", "))]
    ApplicationIsNoPackage {
        application: PackageName,
        packages: Vec<String>,
    },
    #[error("{0}")]
    OldMetadata(String),
    #[error("no source `{0}` is configured")]
    UnknownSource(SourceId),
    /// A configured source could not be used. The failure says why.
    #[error("{0}")]
    Source(SourceFailure),
    #[error("every source of environment `{0}` is excluded by `policy.allowed_sources`")]
    NoPermittedSource(EnvironmentId),
    #[error("environment `{0}` is not configured")]
    UnknownEnvironment(EnvironmentId),
    #[error("no configured environment in {0} scope serves this request")]
    NoEnvironment(Scope),
    #[error("more than one environment fits ({}); name one with `--env`", join(.0))]
    AmbiguousEnvironment(Vec<EnvironmentId>),
    #[error("none of the package lists that were looked through has `{0}`")]
    PackageNotFound(PackageSelector),
    #[error(
        "`{package}` is {component}; an environment cannot have it, so install it on the host, without `--env`"
    )]
    HostOnly {
        package: String,
        component: HostComponent,
    },
    #[error("environment `{environment}` is no place for this package: {}", reasons(.misfits))]
    EnvironmentUnfit {
        environment: EnvironmentId,
        misfits: Vec<Misfit>,
    },
    #[error("this is not what Scud would create now; look at the proposal again: {0}")]
    StaleProposal(String),
    #[error("more than one package fits: {}; name one of them", .0.join(", "))]
    AmbiguousPackage(Vec<String>),
    #[error("backend `{backend}` does not support `{capability}` for this request")]
    MissingCapability {
        backend: BackendId,
        capability: Capability,
    },
    #[error("the plan is out of date: {} changed; look at the new plan and approve that one", components(.0))]
    StalePlan(Vec<Component>),
    #[error("the plan cannot be applied: {}", messages(.0))]
    PlanBlocked(Vec<Blocker>),
    #[error("these files have no complete proof of origin: {}", .0.join(", "))]
    Unverified(Vec<String>),
    #[error("nobody approved the plan")]
    NotApproved,
    /// Somebody interrupted Scud before the change of this root began.
    #[error("this was not started, because Scud was interrupted before; nothing changed here")]
    NotStarted,
    #[error("this change needs root; run the same command as root")]
    RootRequired,
    #[error("the outcome of operation {0} is not known; run `scud reconcile` first")]
    Unresolved(String),
    #[error(
        "operation {id} did not end as planned: {}{}", .problems.join("; "),
        if *.needs_repair {
            ". `scud repair`, with the same `--env` if there was one, shows what would finish it"
        } else {
            ""
        }
    )]
    NotAsPlanned {
        id: String,
        needs_repair: bool,
        problems: Vec<String>,
    },
    #[error("another Scud operation is running")]
    OperationRunning,
    #[error(
        "request `{request}` was operation {operation}, for something else, for an older \
         generation of the environment or for an environment that was removed; use a new request ID"
    )]
    RequestReused {
        request: RequestId,
        operation: String,
    },
    #[error("there is no operation {0}")]
    UnknownOperation(String),
    #[error("operation {operation} cannot be taken back: {}", no_way_back(*.reason))]
    NoWayBack {
        operation: String,
        /// `None` when its record is from before Scud took checkpoints.
        reason: Option<NoRecovery>,
    },
    /// Without its record an operation may not start.
    #[error("the record of operations cannot be used: {0}")]
    Journal(String),
    #[error("backend `{backend}` {failure}")]
    Backend {
        backend: BackendId,
        failure: BackendFailure,
    },
    #[error(transparent)]
    Environment(#[from] EnvironmentError),
    #[error(transparent)]
    Export(#[from] ExportError),
    #[error("`{requester}` never asked for `{package}` in {environment}")]
    NoSuchIntent {
        requester: Requester,
        package: PackageName,
        environment: EnvironmentId,
    },
    #[error("{0}")]
    Requester(#[from] RequesterError),
}

fn no_way_back(reason: Option<NoRecovery>) -> String {
    let reason_text = reason.map_or_else(
        || "its record is older than checkpoints".to_owned(),
        |reason| reason.to_string(),
    );
    match reason {
        Some(NoRecovery::NativeHost | NoRecovery::NothingToDo | NoRecovery::NothingChanged) => {
            reason_text
        }
        _ => format!(
            "{reason_text}. Instead, `scud env rebuild` gives the environment a new root with the \
             same `/home`"
        ),
    }
}

fn components(changed: &[Component]) -> String {
    let names: Vec<_> = changed.iter().map(Component::to_string).collect();
    names.join(" and ")
}

fn messages(blockers: &[Blocker]) -> String {
    let messages: Vec<_> = blockers
        .iter()
        .map(|blocker| blocker.message.as_str())
        .collect();
    messages.join("; ")
}

fn reasons(misfits: &[Misfit]) -> String {
    let reasons: Vec<_> = misfits.iter().map(Misfit::to_string).collect();
    reasons.join(", ")
}

fn none_fits(unfit: &[EnvironmentFit]) -> String {
    let named = unfit
        .iter()
        .map(|fit| format!("`{}`: {}", fit.name, reasons(&fit.misfits)));
    let named: Vec<_> = named.collect();
    match &named[..] {
        [] => "there is none".to_owned(),
        named => format!("none fits ({})", named.join("; ")),
    }
}

fn join(ids: &[EnvironmentId]) -> String {
    let ids: Vec<_> = ids.iter().map(EnvironmentId::as_str).collect();
    ids.join(", ")
}

/// The part of Scud that refused or failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Domain {
    Request,
    Settings,
    Target,
    Policy,
    Capability,
    Backend,
    /// A source that Scud reads itself, or its metadata.
    Source,
    /// Scud's own record of what is installed.
    Store,
}

/// Whether repeating the same request makes sense.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Retry {
    /// It fails again until the request, settings or permissions change.
    Never,
    /// Nothing was changed, so it may simply be repeated.
    Safe,
    /// The outcome is uncertain. Observe the target again first.
    AfterReconcile,
}

impl Cause {
    /// The stable name that programs match on. The message is for people and may change.
    pub fn code(&self) -> &'static str {
        self.classify().0
    }

    pub fn domain(&self) -> Domain {
        self.classify().1
    }

    pub fn status(&self) -> Status {
        self.classify().2
    }

    pub fn retry(&self) -> Retry {
        self.classify().3
    }

    fn classify(&self) -> (&'static str, Domain, Status, Retry) {
        use Status::{Failed, Partial, Rejected, Unauthorized, VerificationFailed};
        match self {
            Self::Arguments(_) => ("invalid-arguments", Domain::Request, Rejected, Retry::Never),
            Self::Identifier(_) => (
                "invalid-identifier",
                Domain::Request,
                Rejected,
                Retry::Never,
            ),
            Self::Selector(_) => ("invalid-selector", Domain::Request, Rejected, Retry::Never),
            Self::Settings(error) => (error.code(), Domain::Settings, Rejected, Retry::Never),
            Self::SourceConflict { .. } => {
                ("source-conflict", Domain::Request, Rejected, Retry::Never)
            }
            Self::ScopeConflict { .. } => {
                ("scope-conflict", Domain::Request, Rejected, Retry::Never)
            }
            Self::SourceRefused { .. } | Self::NoPermittedSource(_) => {
                ("source-refused", Domain::Policy, Unauthorized, Retry::Never)
            }
            Self::SourceIdReused { .. } => {
                ("source-id-reused", Domain::Settings, Rejected, Retry::Never)
            }
            Self::UnknownSource(_) => ("unknown-source", Domain::Request, Rejected, Retry::Never),
            Self::Source(failure) => failure.code.classify(),
            Self::IncomparableVersions(_) => (
                "version-incomparable",
                Domain::Request,
                Rejected,
                Retry::Never,
            ),
            Self::InsufficientEvidence(_) => {
                ("insufficient-evidence", Domain::Source, Failed, Retry::Safe)
            }
            Self::NotExamined(_) => ("insufficient-evidence", Domain::Store, Failed, Retry::Safe),
            Self::NoEligibleCandidate { .. } => (
                "no-eligible-candidate",
                Domain::Policy,
                Rejected,
                Retry::Never,
            ),
            Self::AnotherFile { .. } => (
                "candidate-mismatch",
                Domain::Backend,
                VerificationFailed,
                Retry::Never,
            ),
            Self::EnvironmentRequired { .. } => (
                "environment-required",
                Domain::Target,
                Rejected,
                Retry::Never,
            ),
            Self::ApplicationIsNoPackage { .. } => (
                "application-no-package",
                Domain::Request,
                Rejected,
                Retry::Never,
            ),
            Self::OldMetadata(_) => ("source-metadata-old", Domain::Source, Failed, Retry::Safe),
            Self::UnknownEnvironment(_) | Self::NoEnvironment(_) => (
                "target-not-configured",
                Domain::Target,
                Rejected,
                Retry::Never,
            ),
            Self::AmbiguousEnvironment(_) => {
                ("target-ambiguous", Domain::Target, Rejected, Retry::Never)
            }
            Self::PackageNotFound(_) => {
                ("package-not-found", Domain::Request, Rejected, Retry::Never)
            }
            Self::HostOnly { .. } => ("host-only", Domain::Capability, Rejected, Retry::Never),
            Self::EnvironmentUnfit { .. } => {
                ("environment-unfit", Domain::Target, Rejected, Retry::Never)
            }
            Self::StaleProposal(_) => ("stale-proposal", Domain::Target, Rejected, Retry::Never),
            Self::AmbiguousPackage(_) => {
                ("package-ambiguous", Domain::Request, Rejected, Retry::Never)
            }
            Self::MissingCapability { .. } => (
                "missing-capability",
                Domain::Capability,
                Rejected,
                Retry::Never,
            ),
            Self::Export(error) => error.classify(),
            Self::NoSuchIntent { .. } => {
                ("intent-unknown", Domain::Request, Rejected, Retry::Never)
            }
            Self::Requester(_) => (
                "invalid-identifier",
                Domain::Request,
                Rejected,
                Retry::Never,
            ),
            Self::Environment(error) => error.classify(),
            Self::StalePlan(_) => ("stale-plan", Domain::Request, Rejected, Retry::Never),
            Self::PlanBlocked(_) => ("plan-blocked", Domain::Request, Rejected, Retry::Never),
            Self::Unverified(_) => (
                "verification-failed",
                Domain::Policy,
                VerificationFailed,
                Retry::Never,
            ),
            Self::NotApproved => ("not-approved", Domain::Request, Rejected, Retry::Never),
            Self::NotStarted => ("not-started", Domain::Request, Rejected, Retry::Safe),
            Self::RootRequired => (
                "permission-denied",
                Domain::Policy,
                Unauthorized,
                Retry::Never,
            ),
            Self::Unresolved(_) => (
                "operation-unresolved",
                Domain::Store,
                Failed,
                Retry::AfterReconcile,
            ),
            Self::NotAsPlanned {
                needs_repair: true, ..
            } => (
                "needs-repair",
                Domain::Backend,
                Partial,
                Retry::AfterReconcile,
            ),
            Self::NotAsPlanned {
                needs_repair: false,
                ..
            } => ("not-applied", Domain::Backend, Failed, Retry::Safe),
            Self::OperationRunning => ("backend-busy", Domain::Store, Failed, Retry::Safe),
            Self::RequestReused { .. } => (
                "request-already-used",
                Domain::Request,
                Rejected,
                Retry::Never,
            ),
            Self::UnknownOperation(_) => {
                ("unknown-operation", Domain::Request, Rejected, Retry::Never)
            }
            Self::NoWayBack {
                reason: Some(NoRecovery::NativeHost),
                ..
            } => (
                "rollback-of-host",
                Domain::Capability,
                Rejected,
                Retry::Never,
            ),
            Self::NoWayBack { .. } => ("no-checkpoint", Domain::Request, Rejected, Retry::Never),
            Self::Journal(_) => ("journal-unusable", Domain::Store, Failed, Retry::Safe),
            Self::Backend { failure, .. } => match failure {
                BackendFailure::Stale(_) => ("stale-plan", Domain::Request, Rejected, Retry::Never),
                BackendFailure::Busy => ("backend-busy", Domain::Backend, Failed, Retry::Safe),
                BackendFailure::Unsupported => (
                    "missing-capability",
                    Domain::Capability,
                    Rejected,
                    Retry::Never,
                ),
                BackendFailure::NoCheckpoint(_) => {
                    ("checkpoint-failed", Domain::Backend, Failed, Retry::Safe)
                }
                BackendFailure::Unavailable | BackendFailure::NotFetched(_) => {
                    ("backend-unavailable", Domain::Backend, Failed, Retry::Safe)
                }
                BackendFailure::NoSpace => ("no-space-left", Domain::Backend, Failed, Retry::Safe),
                BackendFailure::Damaged(_) => (
                    "package-database-damaged",
                    Domain::Backend,
                    Failed,
                    Retry::AfterReconcile,
                ),
                BackendFailure::PermissionDenied => (
                    "permission-denied",
                    Domain::Backend,
                    Unauthorized,
                    Retry::Never,
                ),
                BackendFailure::VerificationFailed => (
                    "verification-failed",
                    Domain::Backend,
                    VerificationFailed,
                    Retry::Never,
                ),
                BackendFailure::Partial => (
                    "partial-change",
                    Domain::Backend,
                    Partial,
                    Retry::AfterReconcile,
                ),
                BackendFailure::Unknown(_) => (
                    "unknown-backend-state",
                    Domain::Backend,
                    Failed,
                    Retry::AfterReconcile,
                ),
            },
        }
    }
}

impl SourceProblem {
    fn classify(self) -> (&'static str, Domain, Status, Retry) {
        use Status::{Failed, Unauthorized, VerificationFailed};
        let policy = |code| (code, Domain::Policy, Unauthorized, Retry::Never);
        let invalid = |code| (code, Domain::Source, VerificationFailed, Retry::Never);
        let missing = |code| (code, Domain::Source, Failed, Retry::Safe);
        match self {
            Self::NotApproved => policy("source-not-approved"),
            Self::PolicyChanged => policy("source-policy-changed"),
            Self::Disabled => policy("source-disabled"),
            Self::Excluded => policy("source-refused"),
            Self::Signature => invalid("source-signature-invalid"),
            Self::WrongRelease => invalid("source-wrong-release"),
            Self::Expired => invalid("source-metadata-expired"),
            Self::NotYetValid => invalid("source-metadata-not-yet-valid"),
            Self::MirrorLags => invalid("source-mirror-lags"),
            Self::Incomplete => invalid("source-metadata-incomplete"),
            Self::Collision => invalid("source-identity-collision"),
            Self::Busy => missing("source-busy"),
            Self::Unreachable => missing("source-unavailable"),
            Self::Timeout => missing("source-timeout"),
            Self::Local => missing("source-record-unusable"),
        }
    }
}
