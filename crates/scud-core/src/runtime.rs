use std::fmt;

use serde::{Deserialize, Serialize};

use crate::{BackendId, EnvironmentId, Generation, ImageDigest, SourceId};

/// What a container runtime can do for this user on this machine, as observed just now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeReport {
    pub backend: BackendId,
    /// `None` when the runtime is missing or gave no version.
    pub version: Option<String>,
    /// The program that starts the containers, such as `crun 1.14.1`.
    pub oci_runtime: Option<String>,
    pub host: HostReport,
    /// Read from inside a user namespace that the runtime made, never from its configuration.
    pub mapping: Option<IdMapping>,
    pub storage: Option<StorageReport>,
    /// Everything that keeps Scud from creating an environment here. Empty means ready.
    pub problems: Vec<RuntimeProblem>,
    /// `None` until a container was really created and removed. Nothing above stands in for it.
    pub cycle: Option<ContainerCycle>,
}

impl RuntimeReport {
    pub fn is_ready(&self) -> bool {
        self.problems.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostReport {
    pub uid: u32,
    pub arch: String,
    pub kernel: String,
    pub distribution: Option<String>,
    pub kind: HostKind,
    /// What `systemd-detect-virt` calls the technology, such as `kvm`, or `qemu` when the
    /// processor is emulated.
    pub technology: Option<String>,
}

/// What the observations are about. A result from a virtual machine says nothing about a
/// physical one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HostKind {
    Physical,
    VirtualMachine,
    Container,
    Unknown,
}

/// How many IDs the user can really use inside a container.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdMapping {
    pub uids: u64,
    pub gids: u64,
}

/// Where the runtime keeps images and roots, and what is left there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageReport {
    pub path: String,
    pub driver: String,
    pub filesystem: String,
    pub available_bytes: u64,
    pub required_bytes: u64,
    /// `None` when the file system sets no limit.
    pub available_inodes: Option<u64>,
    pub required_inodes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeProblem {
    /// The stable name that programs match on.
    pub code: String,
    pub message: String,
}

/// What the runtime says about a root right now. The record cannot know this.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ObservedRoot {
    pub environment_id: EnvironmentId,
    pub generation: Generation,
    /// The runtime's name of it.
    pub root: String,
    pub state: RootState,
    /// The programs that run in it, without the one that only keeps it alive. `None` when that is
    /// not known.
    pub processes: Option<Vec<String>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RootState {
    /// The record has it and the runtime does not.
    Missing,
    Stopped,
    Running,
    Paused,
    /// The runtime did not answer, or with a word that Scud does not know.
    Unknown,
}

impl fmt::Display for RootState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Missing => "missing",
            Self::Stopped => "stopped",
            Self::Running => "running",
            Self::Paused => "paused",
            Self::Unknown => "unknown",
        })
    }
}

/// Proof that a container was created, ran and was removed again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContainerCycle {
    pub distribution: SourceId,
    pub release: String,
    pub manifest_digest: ImageDigest,
    pub container: String,
    pub container_id: String,
    /// The user namespace seen from inside the container.
    pub mapping: IdMapping,
    /// The states that the runtime reported, in order. The last one is `absent`.
    pub states: Vec<String>,
}
