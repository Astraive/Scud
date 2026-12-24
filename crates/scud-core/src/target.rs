use std::{collections::BTreeSet, fmt};

use serde::{Deserialize, Serialize};

use crate::{
    BackendId, Digest, EnvironmentId, EnvironmentState, Share, SourceDescriptor, SourceId,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Scope {
    System,
    User,
}

impl fmt::Display for Scope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::System => "system",
            Self::User => "user",
        })
    }
}

/// Who owns an environment. A user-scope environment always names its owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "scope", rename_all = "kebab-case")]
pub enum Owner {
    System,
    User {
        #[serde(rename = "ownerUid")]
        uid: u32,
    },
}

impl Owner {
    pub fn scope(self) -> Scope {
        match self {
            Self::System => Scope::System,
            Self::User { .. } => Scope::User,
        }
    }
}

/// The committed state of an environment that an observation or plan refers to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Generation(pub u64);

/// An environment as its own backend describes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentRecord {
    pub environment_id: EnvironmentId,
    /// For people only. Two environments may share a name.
    pub name: String,
    #[serde(flatten)]
    pub owner: Owner,
    /// `None` when the backend does not count its generations.
    pub generation: Option<Generation>,
    pub sources: BTreeSet<SourceId>,
    /// `None` for the host's own system.
    #[serde(default)]
    pub userland: Option<Userland>,
    /// `None` when the backend does not keep one, as for the host's own system.
    #[serde(default)]
    pub state: Option<EnvironmentState>,
    /// The directories of the user that it can reach.
    #[serde(default)]
    pub shares: Vec<Share>,
}

/// The distribution of an environment, and where its package manager gets packages from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Userland {
    pub distribution: String,
    pub release: String,
    /// The distribution's own spelling, such as `amd64`.
    pub arch: String,
    pub repositories: Vec<UserlandRepository>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserlandRepository {
    pub suites: Vec<String>,
    pub components: Vec<String>,
    /// The keyring that has to sign it.
    pub keyring_sha256: Option<Digest>,
}

impl Userland {
    /// Whether everything that `source` lists is also offered here, by the names of the
    /// distribution. Whether it is the same is up to the keys, or to the digest of each file.
    pub fn offers(&self, source: &SourceDescriptor) -> bool {
        self.repository(source).is_some()
    }

    /// Whether `source` with this keyring and the environment have one authority.
    pub fn has_authority(&self, source: &SourceDescriptor, keyring: &Digest) -> bool {
        self.repository(source)
            .is_some_and(|repository| repository.keyring_sha256.as_ref() == Some(keyring))
    }

    fn repository(&self, source: &SourceDescriptor) -> Option<&UserlandRepository> {
        let suite = source.suite.as_ref()?;
        let same = self.distribution == source.distribution
            && self.release == source.release
            && self.arch == source.arch;
        let holds = |repository: &&UserlandRepository| {
            let mut components = source.repositories.iter();
            repository.suites.contains(suite)
                && components.all(|one| repository.components.iter().any(|own| own == one.as_str()))
        };
        self.repositories.iter().find(holds).filter(|_| same)
    }
}

/// The serialized form of a target. It reports where something happened and grants nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetIdentity {
    pub environment_id: EnvironmentId,
    pub name: String,
    pub backend: BackendId,
    #[serde(flatten)]
    pub owner: Owner,
    pub generation: Option<Generation>,
}

/// Proof that an environment was resolved through the backend that owns it.
///
/// Only the [`Router`](crate::Router) creates one, from a record the backend reported. There is
/// no conversion from a path or from a [`TargetIdentity`]:
///
/// ```compile_fail
/// let target = scud_core::Target::from(std::path::Path::new("/mnt/root"));
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target(TargetIdentity);

impl Target {
    pub(crate) fn bind(backend: &BackendId, record: &EnvironmentRecord) -> Self {
        Self(TargetIdentity {
            environment_id: record.environment_id.clone(),
            name: record.name.clone(),
            backend: backend.clone(),
            owner: record.owner,
            generation: record.generation,
        })
    }

    pub fn identity(&self) -> &TargetIdentity {
        &self.0
    }
}
