use serde::{Deserialize, Serialize};

use crate::{
    BackendFailure, BackendId, Capability, EnvironmentError, EnvironmentId, IdentifierError,
    Operation, Origin, PackageSelector, Scope, SelectorError, SettingsError, SourceId, Status,
    TargetIdentity,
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
    #[error("more than one package fits: {}; name one of them", .0.join(", "))]
    AmbiguousPackage(Vec<String>),
    #[error("backend `{backend}` does not support `{capability}` for this request")]
    MissingCapability {
        backend: BackendId,
        capability: Capability,
    },
    #[error("backend `{backend}` {failure}")]
    Backend {
        backend: BackendId,
        failure: BackendFailure,
    },
    #[error(transparent)]
    Environment(#[from] EnvironmentError),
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
            Self::AmbiguousPackage(_) => {
                ("package-ambiguous", Domain::Request, Rejected, Retry::Never)
            }
            Self::MissingCapability { .. } => (
                "missing-capability",
                Domain::Capability,
                Rejected,
                Retry::Never,
            ),
            Self::Environment(error) => error.classify(),
            Self::Backend { failure, .. } => match failure {
                BackendFailure::Unsupported => (
                    "missing-capability",
                    Domain::Capability,
                    Rejected,
                    Retry::Never,
                ),
                BackendFailure::Unavailable => {
                    ("backend-unavailable", Domain::Backend, Failed, Retry::Safe)
                }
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
