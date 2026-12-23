//! Looks at a root from inside and compares what is there with what was approved.
//!
//! That APT works proves little: Debian, Kali and Ubuntu all have it. So the root has to name its
//! distribution, release and architecture itself, and may only use the approved repositories.

use std::collections::BTreeSet;

use scud_core::{
    EnvironmentError, GuestIdentity, InstallReason, InstalledPackage, Keyring, Repository,
};

use crate::{ApprovedImage, Result, Runtime};

/// APT options that would let it use a repository without a valid signature.
const UNSAFE_OPTIONS: [&str; 5] = [
    "APT::Get::AllowUnauthenticated",
    "Acquire::AllowInsecureRepositories",
    "Acquire::AllowDowngradeToInsecureRepositories",
    "Acquire::AllowWeakRepositories",
    "Acquire::Check-Valid-Until",
];

/// Where APT has to look for repositories and keep their lists, as `apt-config shell` prints it.
/// With another place, it could use a repository that Scud never sees.
const PLACES: [(&str, &str); 3] = [
    ("Dir::Etc::sourcelist/f", "/etc/apt/sources.list"),
    ("Dir::Etc::sourceparts/d", "/etc/apt/sources.list.d/"),
    ("Dir::State::lists/d", "/var/lib/apt/lists/"),
];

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
    let mut problems: Vec<_> = [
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
    let package_arch = run(&["/usr/bin/dpkg", "--print-architecture"])?
        .trim()
        .to_owned();
    problems.extend(difference(
        "its architecture",
        &package_arch,
        &approved.package_arch,
    ));
    let apt_version = word(&run(&["/usr/bin/apt-get", "--version"])?, "apt ")?;
    let dpkg_version = word(&run(&["/usr/bin/dpkg", "--version"])?, "program version ")?;

    let (repositories, more) = repositories(run, &approved.repositories)?;
    problems.extend(more);
    if !problems.is_empty() {
        return Err(EnvironmentError::GuestMismatch(problems));
    }

    let paths: BTreeSet<_> = repositories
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
    let guest = GuestIdentity {
        distribution,
        release: version,
        package_arch,
        apt_version,
        dpkg_version,
        repositories,
        keyrings,
    };
    let installed = run(&[
        "/usr/bin/dpkg-query",
        "--show",
        "--showformat",
        "${Package}\\t${Version}\\t${Architecture}\\t${db:Status-Status}\\n",
    ])?;
    let manual = run(&["/usr/bin/apt-mark", "showmanual"])?;
    Ok((guest, inventory(&installed, &manual)?))
}

/// The repositories that the root's APT uses, and every way in which they or its options are not
/// the approved ones. `run` runs a program in the root and returns what it printed.
pub fn repositories(
    run: impl Fn(&[&str]) -> Result<String>,
    approved: &[Repository],
) -> Result<(Vec<Repository>, Vec<String>)> {
    let mut problems = Vec::new();
    let options = run(&["/usr/bin/apt-config", "dump"])?;
    problems.extend(unsafe_options(&options));
    for (setting, expected) in PLACES {
        let place = run(&["/usr/bin/apt-config", "shell", "place", setting])?;
        if place.trim() != format!("place='{expected}'") {
            let option = setting.rsplit_once('/').map_or(setting, |(name, _)| name);
            problems.push(format!(
                "APT's option {option} gives {} instead of {expected}",
                place.trim().trim_start_matches("place=")
            ));
        }
    }
    let (mut repositories, mut found) = (Vec::new(), Vec::new());
    let listed = run(&[
        "/usr/bin/find",
        "/etc/apt/sources.list",
        "/etc/apt/sources.list.d",
        "-name",
        "*.list",
        "-o",
        "-name",
        "*.sources",
    ])?;
    for path in listed.lines() {
        let text = run(&["/usr/bin/cat", path])?;
        match sources(path, &text) {
            Ok(more) => found.extend(more),
            Err(problem) => problems.push(problem),
        }
    }
    for repository in found {
        if !approved.iter().any(|one| covers(one, &repository)) {
            problems.push(format!(
                "it uses {} {} signed by {}, which is not approved",
                repository.uri,
                repository.suites.join(" "),
                repository.signed_by
            ));
        }
        repositories.push(repository);
    }
    if repositories.is_empty() {
        problems.push("it has no package repository".to_owned());
    }
    Ok((repositories, problems))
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

fn unsafe_options(dump: &str) -> Vec<String> {
    dump.lines()
        .filter_map(|line| {
            let (option, value) = line.trim_end_matches(';').split_once(' ')?;
            // Every file in this list is a package list that belongs to no repository.
            if option.eq_ignore_ascii_case("APT::Sources::With::") {
                return Some(format!("APT's option {option} adds {value}"));
            }
            let option = UNSAFE_OPTIONS
                .into_iter()
                .find(|known| known.eq_ignore_ascii_case(option))?;
            // Every option in the list is unsafe when it is on, except the check of the date.
            let safe = match value.trim_matches('"').to_ascii_lowercase().as_str() {
                "" => true,
                "0" | "no" | "false" | "without" | "off" | "disable" => {
                    option != "Acquire::Check-Valid-Until"
                }
                _ => option == "Acquire::Check-Valid-Until",
            };
            (!safe).then(|| format!("APT's option {option} is {value}"))
        })
        .collect()
}

/// Reads one file of APT sources. Only the paragraph format can bind a repository to its keyring
/// in a way that this function fully understands, so anything else is a problem.
fn sources(path: &str, text: &str) -> std::result::Result<Vec<Repository>, String> {
    let lines = text
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'));
    if path.ends_with(".list") {
        return match lines.map(str::trim).find(|line| !line.is_empty()) {
            Some(line) => Err(format!("{path} has a repository without a keyring: {line}")),
            None => Ok(Vec::new()),
        };
    }
    let lines: Vec<_> = lines.collect();
    lines
        .split(|line| line.trim().is_empty())
        .filter(|paragraph| !paragraph.is_empty())
        .map(|paragraph| {
            let (mut uris, mut suites, mut components, mut signed_by) =
                (Vec::new(), Vec::new(), Vec::new(), Vec::new());
            for line in paragraph {
                let (key, value) = line
                    .split_once(':')
                    .filter(|_| !line.starts_with(char::is_whitespace))
                    .ok_or_else(|| format!("{path} has a line that is not understood: {line}"))?;
                let values = value.split_whitespace().map(str::to_owned).collect();
                match key {
                    "URIs" => uris = values,
                    "Suites" => suites = values,
                    "Components" => components = values,
                    "Signed-By" => signed_by = values,
                    "Types" if values == ["deb"] => {}
                    _ => return Err(format!("{path} has an option that is not approved: {line}")),
                }
            }
            match (&uris[..], &signed_by[..]) {
                ([uri], [keyring]) if keyring.starts_with('/') => Ok(Repository {
                    uri: uri.clone(),
                    suites,
                    components,
                    signed_by: keyring.clone(),
                }),
                _ => Err(format!("{path} does not name one address and one keyring")),
            }
        })
        .collect()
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

fn inventory(installed: &str, manual: &str) -> Result<Vec<InstalledPackage>> {
    let manual: BTreeSet<_> = manual.lines().map(str::trim).collect();
    let packages: Vec<_> = installed
        .lines()
        .map(|line| match line.split('\t').collect::<Vec<_>>()[..] {
            [name, version, arch, "installed"] if !name.is_empty() && !version.is_empty() => {
                let explicit =
                    manual.contains(name) || manual.contains(format!("{name}:{arch}").as_str());
                Ok(InstalledPackage {
                    name: name.to_owned(),
                    version_raw: version.to_owned(),
                    arch: arch.to_owned(),
                    reason: match explicit {
                        true => InstallReason::Explicit,
                        false => InstallReason::Dependency,
                    },
                    incomplete: None,
                })
            }
            _ => Err(EnvironmentError::GuestMismatch(vec![format!(
                "its package database has an entry that is not simply installed: {line}"
            )])),
        })
        .collect::<Result<_>>()?;
    if packages.is_empty() {
        return Err(EnvironmentError::GuestMismatch(vec![
            "its package database is empty".to_owned(),
        ]));
    }
    Ok(packages)
}

#[cfg(test)]
mod tests {
    use super::*;

    const UBUNTU: &str = "# See https://help.ubuntu.com/\n\n## Ubuntu\nTypes: deb\n\
        URIs: http://archive.ubuntu.com/ubuntu/\nSuites: noble noble-updates\n\
        Components: main universe\n\
        Signed-By: /usr/share/keyrings/ubuntu-archive-keyring.gpg\n";

    #[test]
    fn only_sources_with_one_keyring_are_understood() {
        let [found] = &sources("ubuntu.sources", UBUNTU).unwrap()[..] else {
            panic!()
        };
        assert_eq!(found.suites, ["noble", "noble-updates"]);
        assert_eq!(
            found.signed_by,
            "/usr/share/keyrings/ubuntu-archive-keyring.gpg"
        );
        assert_eq!(sources("sources.list", "# moved\n\n"), Ok(Vec::new()));
        for (path, text) in [
            ("a.list", "deb http://archive.ubuntu.com/ubuntu noble main"),
            (
                "a.list",
                "deb [trusted=yes] http://example.invalid noble main",
            ),
            (
                "a.sources",
                &UBUNTU.replace("Types: deb", "Types: deb\nTrusted: yes"),
            ),
            (
                "a.sources",
                &UBUNTU.replace("Types: deb", "Types: deb deb-src"),
            ),
            (
                "a.sources",
                &UBUNTU.replace("Signed-By: /usr", "Signed-By: usr"),
            ),
            ("a.sources", &UBUNTU.replace("Signed-By:", "Signed-By:\n ")),
            (
                "a.sources",
                "Types: deb\nURIs: http://archive.ubuntu.com/ubuntu/\n",
            ),
        ] {
            assert!(sources(path, text).is_err(), "{text}");
        }
    }

    #[test]
    fn a_repository_may_only_use_what_was_approved() {
        let approved = Repository {
            uri: "http://archive.ubuntu.com/ubuntu".to_owned(),
            suites: vec!["noble".to_owned(), "noble-updates".to_owned()],
            components: vec!["main".to_owned(), "universe".to_owned()],
            signed_by: "/usr/share/keyrings/ubuntu-archive-keyring.gpg".to_owned(),
        };
        let covered = |text: String| covers(&approved, &sources("a.sources", &text).unwrap()[0]);
        assert!(covered(UBUNTU.to_owned()));
        for (approved, other) in [
            ("archive.ubuntu.com", "archive.example.invalid"),
            ("noble-updates", "resolute"),
            ("universe", "contrib"),
            ("ubuntu-archive-keyring", "other-keyring"),
        ] {
            assert!(!covered(UBUNTU.replace(approved, other)), "{other}");
        }
    }

    #[test]
    fn options_that_skip_signatures_are_found() {
        let safe = "APT::Architecture \"amd64\";\nAcquire::AllowInsecureRepositories \"0\";\n\
            Acquire::Check-Valid-Until \"true\";\nAPT::Get::AllowUnauthenticated \"\";\n";
        assert_eq!(unsafe_options(safe), Vec::<String>::new());
        let found = unsafe_options(
            "Acquire::AllowInsecureRepositories \"true\";\nAcquire::check-valid-until \"no\";\n",
        );
        assert_eq!(found.len(), 2, "{found:?}");
        let more = "APT::Sources::With \"\";\nAPT::Sources::With:: \"/tmp/Packages\";\n";
        assert_eq!(unsafe_options(more).len(), 1);
    }

    #[test]
    fn half_installed_packages_are_no_inventory() {
        let good = "apt\t2.8.3\tamd64\tinstalled\ntzdata\t2025b\tall\tinstalled\n";
        let packages = inventory(good, "apt\n").unwrap();
        let reasons: Vec<_> = packages.iter().map(|package| package.reason).collect();
        assert_eq!(
            reasons,
            [InstallReason::Explicit, InstallReason::Dependency]
        );
        for bad in [
            "",
            "apt\t2.8.3\tamd64\tunpacked\n",
            "apt\t\tamd64\tinstalled\n",
            "apt\n",
        ] {
            assert!(inventory(bad, "").is_err(), "{bad:?}");
        }
    }

    #[test]
    fn os_release_values_lose_their_quotes() {
        let text =
            "PRETTY_NAME=\"Ubuntu 24.04.3 LTS\"\nID=ubuntu\nID_LIKE=debian\nVERSION_ID='24.04'\n";
        assert_eq!(os_release(text, "ID").as_deref(), Some("ubuntu"));
        assert_eq!(os_release(text, "VERSION_ID").as_deref(), Some("24.04"));
        assert_eq!(os_release(text, "VERSION"), None);
    }
}
