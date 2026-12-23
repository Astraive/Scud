//! Looks at a root from inside and compares what is there with what was approved.
//!
//! That APT works proves little: Debian, Kali and Ubuntu all have it. So the root has to name its
//! distribution, release and architecture itself, and may only use the approved repositories.

use std::collections::{BTreeMap, BTreeSet};

use scud_core::{
    EnvironmentError, GuestIdentity, InstalledPackage, Keyring, Repository, RootGeneration,
    SourceId,
};

use crate::{ApprovedImage, Result, Runtime};

mod apt;
pub mod dnf;

/// Runs a program in the root and returns what it printed.
pub type Run<'r> = &'r dyn Fn(&[&str]) -> Result<String>;

/// What keeps the packages of a distribution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackageManager {
    /// APT and dpkg.
    Apt,
    /// DNF 5 and RPM.
    Dnf,
}

impl PackageManager {
    /// `None` for a distribution whose packages Scud cannot handle.
    pub fn of(distribution: &SourceId) -> Option<Self> {
        match distribution.as_str() {
            "debian" | "kali" | "ubuntu" => Some(Self::Apt),
            "fedora" => Some(Self::Dnf),
            _ => None,
        }
    }

    fn required(distribution: &SourceId) -> Result<Self> {
        Self::of(distribution).ok_or_else(|| {
            let problem = format!("Scud does not know the package manager of `{distribution}`");
            EnvironmentError::GuestMismatch(vec![problem])
        })
    }
}

/// What a package manager says about itself and its repositories.
struct Found {
    package_arch: String,
    tools: BTreeMap<&'static str, String>,
    repositories: Vec<Repository>,
    problems: Vec<String>,
}

/// Reads the identity and the packages of a started root. Everything comes from programs inside
/// it. A root that is not the approved one is an error that names every difference.
pub fn observe(
    runtime: &dyn Runtime,
    name: &str,
    approved: &ApprovedImage,
) -> Result<(GuestIdentity, Vec<InstalledPackage>)> {
    let run = |command: &[&str]| runtime.run(name, command);
    let release = run(&["/usr/bin/cat", "/etc/os-release"])?;
    let field = |key| os_release(&release, key).unwrap_or_default();
    let (distribution, version) = (field("ID"), field("VERSION_ID"));
    let problems: Vec<_> = [
        difference(
            "its distribution",
            &distribution,
            approved.distribution.as_str(),
        ),
        difference("its release", &version, &approved.release),
    ]
    .into_iter()
    .flatten()
    .collect();
    if !problems.is_empty() {
        // The rest is about another system. Asking its package manager would explain nothing.
        return Err(EnvironmentError::GuestMismatch(problems));
    }
    let manager = PackageManager::required(&approved.distribution)?;
    let found = match manager {
        PackageManager::Apt => apt::look(&run, &approved.repositories),
        PackageManager::Dnf => dnf::look(&run, &approved.repositories),
    }?;
    let mut problems = found.problems;
    problems.extend(difference(
        "its architecture",
        &found.package_arch,
        &approved.package_arch,
    ));
    if !problems.is_empty() {
        return Err(EnvironmentError::GuestMismatch(problems));
    }

    let paths: BTreeSet<_> = found
        .repositories
        .iter()
        .map(|one| one.signed_by.clone())
        .collect();
    let mut keyrings = Vec::new();
    for path in paths {
        let printed = run(&["/usr/bin/sha256sum", &path])?;
        let sha256 = printed
            .split_whitespace()
            .next()
            .unwrap_or_default()
            .to_owned();
        keyrings.push(Keyring { path, sha256 });
    }
    let tools = found.tools.into_iter();
    let guest = GuestIdentity {
        distribution,
        release: version,
        package_arch: found.package_arch,
        tools: tools
            .map(|(name, version)| (name.to_owned(), version))
            .collect(),
        repositories: found.repositories,
        keyrings,
    };
    let installed = match manager {
        PackageManager::Apt => apt::installed(&run),
        PackageManager::Dnf => dnf::installed(&run),
    }?;
    Ok((guest, installed))
}

/// The repositories that a root uses, and every way in which they or the options of its package
/// manager are not the approved ones.
pub fn repositories(run: Run, record: &RootGeneration) -> Result<(Vec<Repository>, Vec<String>)> {
    match PackageManager::required(&record.distribution)? {
        PackageManager::Apt => apt::repositories(run, &record.repositories),
        PackageManager::Dnf => dnf::repositories(run, &record.repositories),
    }
}

fn difference(what: &str, found: &str, expected: &str) -> Option<String> {
    (found != expected).then(|| format!("{what} is `{found}` instead of `{expected}`"))
}

/// One value of `/etc/os-release`, without its quotes.
fn os_release(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let value = line.strip_prefix(key)?.strip_prefix('=')?.trim();
        let quoted = |quote| value.strip_prefix(quote)?.strip_suffix(quote);
        Some(quoted('"').or(quoted('\'')).unwrap_or(value).to_owned())
    })
}

/// The word after `before`.
fn word(text: &str, before: &str) -> Result<String> {
    text.split_once(before)
        .and_then(|(_, rest)| rest.split_whitespace().next())
        .map(str::to_owned)
        .ok_or_else(|| EnvironmentError::Runtime(format!("no version after `{before}`")))
}

/// Whether everything that `used` offers is part of `approved`.
fn covers(approved: &Repository, used: &Repository) -> bool {
    let address = |uri: &str| uri.trim_end_matches('/').to_owned();
    address(&approved.uri) == address(&used.uri)
        && approved.signed_by == used.signed_by
        && used
            .suites
            .iter()
            .all(|suite| approved.suites.contains(suite))
        && used
            .components
            .iter()
            .all(|one| approved.components.contains(one))
}

fn unapproved(repository: &Repository) -> String {
    let key = match repository.signed_by.as_str() {
        "" => "without a key".to_owned(),
        path => format!("signed by {path}"),
    };
    let words = [repository.uri.clone(), repository.suites.join(" "), key];
    let words: Vec<_> = words.into_iter().filter(|word| !word.is_empty()).collect();
    format!("it uses {}, which is not approved", words.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn os_release_values_lose_their_quotes() {
        let text =
            "PRETTY_NAME=\"Ubuntu 24.04.3 LTS\"\nID=ubuntu\nID_LIKE=debian\nVERSION_ID='24.04'\n";
        assert_eq!(os_release(text, "ID").as_deref(), Some("ubuntu"));
        assert_eq!(os_release(text, "VERSION_ID").as_deref(), Some("24.04"));
        assert_eq!(os_release(text, "VERSION"), None);
    }
}
