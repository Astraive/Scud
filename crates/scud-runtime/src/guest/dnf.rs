//! What a root with DNF 5 and RPM says about itself.

use std::collections::{BTreeMap, BTreeSet};

use scud_core::{EnvironmentError, InstallReason, InstalledPackage, Repository};

use super::{Found, Run, covers, unapproved, word};
use crate::Result;

const DNF: &str = "/usr/bin/dnf5";

/// What to ask `rpm --query --all` for. The epoch is always there, so that two versions that look
/// alike stay apart until [`version`] leaves out one that means nothing.
pub const PACKAGES: &str = "--queryformat=%{NAME}\\t%{EPOCHNUM}:%{VERSION}-%{RELEASE}\\t%{ARCH}\\n";

/// What to ask `dnf5 repoquery --installed` for: the same, and why the package is there. Only DNF
/// knows that.
pub const REASONS: &str =
    "--queryformat=%{name}\\t%{epoch}:%{version}-%{release}\\t%{arch}\\t%{reason}\\n";

pub(super) fn look(run: Run, approved: &[Repository]) -> Result<Found> {
    let dnf = run(&[DNF, "--version"])?;
    let rpm = word(&run(&["/usr/bin/rpm", "--version"])?, "RPM version ")?;
    let arch = run(&["/usr/bin/rpm", "--eval", "%{_arch}"])?;
    let (repositories, problems) = repositories(run, approved)?;
    Ok(Found {
        package_arch: arch.trim().to_owned(),
        tools: [("dnf", word(&dnf, "dnf5 version ")?), ("rpm", rpm)].into(),
        repositories,
        problems,
    })
}

/// The repositories that DNF uses, and every way in which they or its options are not the approved
/// ones. DNF prints the configuration that is in force, wherever it comes from.
pub fn repositories(run: Run, approved: &[Repository]) -> Result<(Vec<Repository>, Vec<String>)> {
    let level = run(&["/usr/bin/rpm", "--eval", "%{_pkgverify_level}"])?;
    let dump = run(&[DNF, "--dump-repo-config=*"])?;
    let (repositories, mut problems) = configured(&dump);
    if level.trim() != "all" {
        problems.push(format!(
            "RPM's setting _pkgverify_level is {} instead of all",
            level.trim()
        ));
    }
    for repository in &repositories {
        if !approved.iter().any(|one| covers(one, repository)) {
            problems.push(unapproved(repository));
        }
    }
    if repositories.is_empty() {
        problems.push("it has no package repository".to_owned());
    }
    Ok((repositories, problems))
}

/// Reads `======== "fedora" repository configuration: ========` and the settings after it.
fn configured(dump: &str) -> (Vec<Repository>, Vec<String>) {
    let mut sections: Vec<(&str, BTreeMap<&str, &str>)> = Vec::new();
    for line in dump.lines() {
        if let Some(rest) = line.strip_prefix("======== ") {
            let id = rest.trim_start_matches('"').split('"').next();
            sections.push((id.unwrap_or_default(), BTreeMap::new()));
        } else if let (Some((key, value)), Some((_, settings))) =
            (line.split_once('='), sections.last_mut())
        {
            settings.insert(key.trim(), value.trim());
        }
    }
    let (mut repositories, mut problems) = (Vec::new(), Vec::new());
    for (id, settings) in sections {
        let get = |key| settings.get(key).copied().unwrap_or_default();
        if get("enabled") != "1" {
            continue;
        }
        // Without these, DNF would take packages that nobody signed, or lists from anybody.
        for (key, expected) in [("pkg_gpgcheck", "1"), ("sslverify", "1")] {
            if get(key) != expected {
                problems.push(format!("the repository {id} has {key}={}", get(key)));
            }
        }
        for key in ["baseurl", "mirrorlist", "sslcacert"] {
            if !get(key).is_empty() {
                problems.push(format!("the repository {id} has a {key}: {}", get(key)));
            }
        }
        repositories.push(Repository {
            uri: get("metalink").to_owned(),
            suites: vec![id.to_owned()],
            components: Vec::new(),
            signed_by: get("gpgkey").trim_start_matches("file://").to_owned(),
            snapshots: BTreeMap::new(),
        });
    }
    (repositories, problems)
}

/// What RPM itself calls the version. An epoch of 0 is the same as none, and any other one is part
/// of the version.
pub fn version(complete: &str) -> &str {
    complete.strip_prefix("0:").unwrap_or(complete)
}

pub fn installed(run: Run) -> Result<Vec<InstalledPackage>> {
    let packages = run(&["/usr/bin/rpm", "--query", "--all", PACKAGES])?;
    let reasons = run(&[DNF, "repoquery", "--installed", REASONS])?;
    inventory(&packages, &reasons).map_err(|line| {
        let problem = format!("its package database has an entry that is not understood: {line}");
        EnvironmentError::GuestMismatch(vec![problem])
    })
}

/// Joins what RPM has with DNF's reasons. The error is the line that was not understood.
pub fn inventory(
    packages: &str,
    reasons: &str,
) -> std::result::Result<Vec<InstalledPackage>, String> {
    let reasons: BTreeMap<_, _> = reasons
        .lines()
        .filter_map(|line| line.rsplit_once('\t'))
        .collect();
    let mut found = Vec::new();
    for line in packages.lines() {
        let [name, complete, arch] = line.split('\t').collect::<Vec<_>>()[..] else {
            return Err(line.to_owned());
        };
        // RPM keeps the keys that it trusts like packages without an architecture.
        if name == "gpg-pubkey" {
            continue;
        }
        found.push(InstalledPackage {
            name: name.to_owned(),
            version_raw: version(complete).to_owned(),
            arch: arch.to_owned(),
            reason: match reasons.get(line) {
                Some(&("User" | "External User" | "Group")) => InstallReason::Explicit,
                Some(&("Dependency" | "Weak Dependency")) => InstallReason::Dependency,
                _ => InstallReason::Unknown,
            },
            incomplete: None,
        });
    }
    if found.is_empty() {
        return Err("there is none".to_owned());
    }
    // RPM adds the new version before it takes the old one away. Both at once mean that somebody
    // interrupted it.
    let mut names = BTreeSet::new();
    let twice: BTreeSet<_> = found
        .iter()
        .filter(|package| !names.insert(package.name.clone()))
        .map(|package| package.name.clone())
        .collect();
    for package in &mut found {
        if twice.contains(&package.name) {
            package.incomplete = Some("one of two versions".to_owned());
        }
    }
    found.sort();
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FEDORA: &str = "======== \"fedora\" repository configuration: ========\n\
        baseurl = \nenabled = 1\ngpgkey = file:///usr/share/pki/rpm-gpg/KEY\n\
        metalink = https://mirrors.fedoraproject.org/metalink?repo=fedora-45&arch=x86_64\n\
        mirrorlist = \npkg_gpgcheck = 1\nsslverify = 1\n";

    #[test]
    fn only_enabled_repositories_count_and_every_one_needs_signatures() {
        let (found, problems) = configured(FEDORA);
        assert_eq!(problems, Vec::<String>::new());
        let [fedora] = &found[..] else { panic!() };
        assert_eq!(
            (
                fedora.uri.as_str(),
                &fedora.suites[0],
                fedora.signed_by.as_str()
            ),
            (
                "https://mirrors.fedoraproject.org/metalink?repo=fedora-45&arch=x86_64",
                &"fedora".to_owned(),
                "/usr/share/pki/rpm-gpg/KEY"
            )
        );
        for (setting, other) in [
            ("pkg_gpgcheck = 1", "pkg_gpgcheck = 0"),
            ("sslverify = 1", "sslverify = 0"),
            ("baseurl = ", "baseurl = http://example.invalid"),
        ] {
            assert_eq!(
                configured(&FEDORA.replace(setting, other)).1.len(),
                1,
                "{other}"
            );
        }
        assert_eq!(
            configured(&FEDORA.replace("enabled = 1", "enabled = 0")).0,
            []
        );
    }

    #[test]
    fn versions_that_look_alike_stay_apart() {
        let packages = "vim\t2:9.2-1\tx86_64\nxim\t0:9.2-1\tx86_64\nyim\t0:9.2-2\tnoarch\n\
            gpg-pubkey\t0:4f50-6888\t(none)\n";
        let reasons = "vim\t2:9.2-1\tx86_64\tUser\nxim\t0:9.2-1\tx86_64\tDependency\n";
        let found = inventory(packages, reasons).unwrap();
        let seen: Vec<_> = found.iter().map(ToString::to_string).collect();
        assert_eq!(
            seen,
            [
                "vim 2:9.2-1 (explicit)",
                "xim 9.2-1 (dependency)",
                "yim 9.2-2 (unknown-reason)"
            ]
        );
    }

    #[test]
    fn two_versions_of_a_package_are_an_interrupted_update() {
        let packages = "a\t0:1-1\tx86_64\na\t0:2-1\tx86_64\nb\t0:1-1\tx86_64\n";
        let found = inventory(packages, "").unwrap();
        let incomplete: Vec<_> = found.iter().map(|one| one.incomplete.is_some()).collect();
        assert_eq!(incomplete, [true, true, false]);
        assert!(inventory("", "").is_err() && inventory("a 1", "").is_err());
    }
}
