//! Finds out what Podman can really do for this user here. It changes no setting, asks for no
//! privilege and creates no container.

use std::{env, fs, process::Command};

use rustix::{process::geteuid, system::uname};
use scud_core::{HostKind, HostReport, IdMapping, RuntimeProblem, RuntimeReport};
use scud_runtime::{Runtime, mapped_ids};
use serde::Deserialize;

use crate::{Podman, Result, command::json, storage};

/// The releases, as major and minor version, whose answers this adapter was tested with.
const QUALIFIED: [(u32, u32); 2] = [(4, 9), (6, 2)];

/// The programs that start containers for Podman and with which a root was built and replaced.
const QUALIFIED_RUNTIMES: [&str; 2] = ["crun", "runc"];

/// The architectures on which a root was really built.
const QUALIFIED_ARCHITECTURES: [&str; 1] = ["x86_64"];

/// Distributions use IDs up to 65535.
const NEEDED_IDS: u64 = 65_536;

#[derive(Deserialize)]
pub struct Info {
    host: Host,
    pub store: storage::Store,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Host {
    cgroup_version: String,
    oci_runtime: OciRuntime,
    security: Security,
    service_is_remote: bool,
}

#[derive(Deserialize)]
struct OciRuntime {
    name: String,
    version: String,
}

#[derive(Deserialize)]
struct Security {
    rootless: bool,
}

pub fn problem(code: &str, message: impl Into<String>) -> RuntimeProblem {
    RuntimeProblem {
        code: code.to_owned(),
        message: message.into(),
    }
}

impl Podman {
    pub(crate) fn report(&self) -> RuntimeReport {
        let mut report = RuntimeReport {
            backend: self.backend(),
            version: None,
            oci_runtime: None,
            host: host(),
            mapping: None,
            storage: None,
            problems: Vec::new(),
            cycle: None,
        };
        if !QUALIFIED_ARCHITECTURES.contains(&report.host.arch.as_str()) {
            report.problems.push(problem(
                "architecture-unqualified",
                format!("no root was tested on {}", report.host.arch),
            ));
        }
        if report.host.uid == 0 {
            // Podman would work as root, but its containers would then have root's rights.
            report.problems.push(problem(
                "runtime-as-root",
                "environments belong to an ordinary user, and this is root",
            ));
            return report;
        }
        if let Err(found) = self.examine(&mut report) {
            report.problems.push(found);
        }
        report
    }

    /// Fills in the report. An error ends it, because nothing after it could be found out.
    fn examine(&self, report: &mut RuntimeReport) -> std::result::Result<(), RuntimeProblem> {
        let version = self
            .version()
            .map_err(|error| problem("runtime-missing", error.to_string()))?;
        report.version = Some(version.clone());
        if !is_qualified(&version) {
            let known = QUALIFIED.map(|(major, minor)| format!("{major}.{minor}"));
            report.problems.push(problem(
                "runtime-version-unqualified",
                format!(
                    "Podman {version} was not tested; {} were",
                    known.join(" and ")
                ),
            ));
        }
        let mapping = self
            .mapping()
            .map_err(|error| problem("user-namespace-unavailable", error.to_string()))?;
        if mapping.uids < NEEDED_IDS || mapping.gids < NEEDED_IDS {
            report.problems.push(problem(
                "id-mapping-too-small",
                format!(
                    "a container could use {} user and {} group IDs, but {NEEDED_IDS} are needed; \
                     an administrator can assign more in /etc/subuid and /etc/subgid",
                    mapping.uids, mapping.gids
                ),
            ));
        }
        report.mapping = Some(mapping);
        let info = self
            .info()
            .map_err(|error| problem("runtime-unusable", error.to_string()))?;
        let runtime = &info.host.oci_runtime;
        report.oci_runtime = Some(first_line(&runtime.name, &runtime.version));
        if !QUALIFIED_RUNTIMES.contains(&runtime.name.as_str()) {
            report.problems.push(problem(
                "oci-runtime-unqualified",
                format!(
                    "Podman starts containers with {}, which was not tested; {} were",
                    runtime.name,
                    QUALIFIED_RUNTIMES.join(" and ")
                ),
            ));
        }
        if info.host.service_is_remote || !info.host.security.rootless {
            report.problems.push(problem(
                "runtime-not-rootless",
                "Podman does not run as this user on this machine",
            ));
        }
        if info.host.cgroup_version != "v2" {
            report.problems.push(problem(
                "cgroups-unqualified",
                format!(
                    "this machine uses cgroups {}; containers were only tested with v2",
                    info.host.cgroup_version
                ),
            ));
        }
        let storage = storage::examine(&info.store)?;
        report
            .problems
            .extend(storage::problems(&info.store, &storage));
        report.storage = Some(storage);
        Ok(())
    }

    fn info(&self) -> Result<Info> {
        json(&self.podman(["info", "--format", "json"])?.success()?)
    }

    /// Where Podman keeps its images and containers.
    pub(crate) fn store(&self) -> Result<storage::Store> {
        Ok(self.info()?.store)
    }

    pub(crate) fn version(&self) -> Result<String> {
        let text = self.podman(["--version"])?.success()?;
        Ok(text
            .trim()
            .strip_prefix("podman version ")
            .unwrap_or("unknown")
            .to_owned())
    }

    /// Has Podman enter a user namespace and reads there what the kernel mapped.
    fn mapping(&self) -> Result<IdMapping> {
        let count = |file| {
            let text = self.podman(["unshare", "cat", file])?.success()?;
            Ok(mapped_ids(&text).unwrap_or(0))
        };
        Ok(IdMapping {
            uids: count("/proc/self/uid_map")?,
            gids: count("/proc/self/gid_map")?,
        })
    }
}

fn is_qualified(version: &str) -> bool {
    let mut numbers = version.split('.').map(|part| part.parse().ok());
    match (numbers.next(), numbers.next(), numbers.next()) {
        (Some(Some(major)), Some(Some(minor)), Some(Some(_patch))) => {
            QUALIFIED.contains(&(major, minor))
        }
        _ => false,
    }
}

/// `crun version 1.14.1` and several more lines become `crun 1.14.1`.
fn first_line(name: &str, version: &str) -> String {
    let line = version.lines().next().unwrap_or_default();
    format!("{name} {}", line.rsplit(' ').next().unwrap_or_default())
}

fn host() -> HostReport {
    let detect = |kind| {
        let output = Command::new("/usr/bin/systemd-detect-virt")
            .arg(kind)
            .output()
            .ok()?;
        Some(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    };
    let (kind, technology) = host_kind(detect("--container"), detect("--vm"));
    let system = fs::read_to_string("/etc/os-release").unwrap_or_default();
    let distribution = system
        .lines()
        .find_map(|line| line.strip_prefix("PRETTY_NAME="));
    HostReport {
        uid: geteuid().as_raw(),
        arch: env::consts::ARCH.to_owned(),
        kernel: uname().release().to_string_lossy().into_owned(),
        distribution: distribution.map(|name| name.trim_matches('"').to_owned()),
        kind,
        technology,
    }
}

/// Only two clear answers of `none` make a physical machine.
fn host_kind(container: Option<String>, vm: Option<String>) -> (HostKind, Option<String>) {
    match (container.as_deref(), vm.as_deref()) {
        (Some("none"), Some("none")) => (HostKind::Physical, None),
        (Some("none"), Some(name)) if !name.is_empty() => (HostKind::VirtualMachine, vm),
        (Some(name), _) if name != "none" && !name.is_empty() => (HostKind::Container, container),
        _ => (HostKind::Unknown, None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_tested_releases_are_qualified() {
        for version in ["4.9.3", "4.9.5", "6.2.1"] {
            assert!(is_qualified(version), "{version}");
        }
        for version in [
            "4.8.3",
            "4.10.0",
            "5.0.0",
            "6.1.9",
            "6.3.0",
            "7.0.0",
            "6.2.0-rc1",
            "6.2",
            "unknown",
            "",
        ] {
            assert!(!is_qualified(version), "{version}");
        }
    }

    #[test]
    fn a_guest_is_never_called_a_physical_machine() {
        let kind = |container: Option<&str>, vm: Option<&str>| {
            let own = |name: &str| name.to_owned();
            host_kind(container.map(own), vm.map(own)).0
        };
        assert_eq!(kind(Some("none"), Some("none")), HostKind::Physical);
        for vm in ["kvm", "qemu", "microsoft"] {
            assert_eq!(kind(Some("none"), Some(vm)), HostKind::VirtualMachine);
        }
        assert_eq!(kind(Some("docker"), Some("kvm")), HostKind::Container);
        for unclear in [
            (None, None),
            (None, Some("none")),
            (Some("none"), None),
            (Some(""), Some("")),
        ] {
            assert_eq!(kind(unclear.0, unclear.1), HostKind::Unknown);
        }
    }
}
