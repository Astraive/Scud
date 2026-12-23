//! Who wants an installed package, and what else keeps it.
//!
//! The native package manager knows why a package is installed: somebody asked for it, or another
//! package needs it. It does not know who asked. Scud records that beside it, and neither record
//! replaces the other.

use std::{fmt, str::FromStr};

use serde::{Deserialize, Serialize};

use crate::{EnvironmentId, Export, InstallReason, InstalledPackage, PackageName, Timestamp};

/// Whoever asked for a package: a person, or a named profile or project of theirs.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum Requester {
    /// Somebody typed the command.
    Manual,
    Profile(PackageName),
    Project(PackageName),
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(
    "`{0}` is nobody who can ask for a package: use `manual`, `profile:<name>` or `project:<name>`"
)]
pub struct RequesterError(String);

impl FromStr for Requester {
    type Err = RequesterError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let error = || RequesterError(text.to_owned());
        let name = |name: &str| name.parse().map_err(|_| error());
        match text.split_once(':') {
            None if text == "manual" => Ok(Self::Manual),
            Some(("profile", own)) => name(own).map(Self::Profile),
            Some(("project", own)) => name(own).map(Self::Project),
            _ => Err(error()),
        }
    }
}

impl TryFrom<String> for Requester {
    type Error = RequesterError;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.parse()
    }
}

impl From<Requester> for String {
    fn from(requester: Requester) -> Self {
        requester.to_string()
    }
}

impl fmt::Display for Requester {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Manual => f.write_str("manual"),
            Self::Profile(name) => write!(f, "profile:{name}"),
            Self::Project(name) => write!(f, "project:{name}"),
        }
    }
}

/// One request for one package in one environment. The requester, the environment and the package
/// name are its identity, so asking twice is one request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Intent {
    pub requester: Requester,
    pub environment_id: EnvironmentId,
    pub name: String,
    /// The package as it was asked for, with any version that it has to have.
    pub requested: String,
    pub requested_at: Timestamp,
    /// The package that satisfied the request when Scud last looked.
    pub instance: InstalledPackage,
    /// When Scud found that the package is gone. The request stays, and nothing is installed again
    /// for it on its own.
    pub missing_since: Option<Timestamp>,
}

impl Intent {
    pub fn is_same(&self, other: &Self) -> bool {
        self.requester == other.requester && self.is_about(&other.environment_id, &other.name)
    }

    /// The same name in another environment is another package.
    pub fn is_about(&self, environment: &EnvironmentId, name: &str) -> bool {
        self.environment_id == *environment && self.name == name
    }
}

/// Everything that keeps one installed package.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Retention {
    pub environment_id: EnvironmentId,
    /// With the reason of the native package manager.
    pub package: InstalledPackage,
    /// Who asked for it through Scud.
    pub intents: Vec<Intent>,
    /// The operation of Scud that installed it. `None` when it came from outside.
    pub installed_by: Option<String>,
    /// The installed packages that need it, directly or through others, nearest first. `None` when
    /// the native package manager did not say.
    pub required_by: Option<Vec<Dependent>>,
    /// The commands and desktop entries that lead to it.
    pub exports: Vec<Export>,
    pub reasons: Vec<RetentionReason>,
}

/// An installed package that needs another one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Dependent {
    pub name: String,
    pub reason: InstallReason,
    /// The package in this chain that it needs.
    pub needs: String,
    pub requesters: Vec<Requester>,
}

/// Why a package has to stay. Without any reason it may be removed, which still takes a plan of
/// the native package manager and an approval of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RetentionReason {
    /// Somebody asked for it through Scud.
    Requested,
    /// Another installed package needs it.
    Required,
    /// Scud did not install it, so it is not Scud's to give up.
    InstalledOutside,
    /// The native package manager did not say why it is there, or what needs it.
    Unknown,
}

impl Retention {
    /// Works out the reasons from everything else.
    pub fn judge(mut self) -> Self {
        let required = self.required_by.as_ref();
        let found = [
            (RetentionReason::Requested, !self.intents.is_empty()),
            (
                RetentionReason::Required,
                required.is_some_and(|dependents| !dependents.is_empty()),
            ),
            (
                RetentionReason::InstalledOutside,
                self.installed_by.is_none(),
            ),
            (
                RetentionReason::Unknown,
                required.is_none() || self.package.reason == InstallReason::Unknown,
            ),
        ];
        self.reasons = found
            .into_iter()
            .filter_map(|(reason, applies)| applies.then_some(reason))
            .collect();
        self
    }
}

/// A request that was taken back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Release {
    /// Whether it was recorded. A preview only shows it.
    pub applied: bool,
    pub released: Intent,
    /// What still keeps the package. `None` when it is not installed any more.
    pub retention: Option<Retention>,
}

/// What goes away with a package besides the files that its own package manager removes, and what
/// stays.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Removal {
    /// The requests that end with it. A request of anybody else blocks the plan.
    pub intents: Vec<Intent>,
    /// The exports that start a program of it. Their unchanged files are deleted once the package
    /// is gone.
    pub exports: Vec<Export>,
    pub kept_data: Vec<KeptData>,
}

/// Data that a removal leaves where it is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct KeptData {
    /// In the environment.
    pub path: String,
    /// The package that the native package manager keeps it for. `None` when nobody recorded whose
    /// it is.
    pub owner: Option<String>,
    /// Whether deleting it later could be proposed at all. Scud has no command that does it.
    pub may_be_purged: bool,
}
