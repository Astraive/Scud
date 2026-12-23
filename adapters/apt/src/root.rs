//! Questions to the programs of a started root.

use std::{collections::BTreeSet, rc::Rc};

use scud_core::{
    BackendFailure, Component, EnvironmentError, EnvironmentState, EnvironmentView, InstallReason,
    InstalledPackage, RootGeneration, StateCode,
};
use scud_runtime::{Finished, Program, Runtime, Session};

pub type Progress<'p> = &'p mut dyn FnMut(&str);
type Result<T> = std::result::Result<T, BackendFailure>;

/// The exit code of Scud's own scripts for "somebody else is changing this".
const BUSY: i32 = 75;

/// Prints every package that dpkg knows, an empty line and the names that APT calls manual. APT
/// and dpkg lock with `fcntl`, and only Perl, which every Debian system has, can ask for such a
/// lock without taking it. The numbers are `F_GETLK`, `F_WRLCK` and `F_UNLCK` of 64-bit Linux.
const INSTALLED: &str = r#"locked() {
    perl -e 'for (@ARGV) {
        open(my $file, "<", $_) or next;
        my $lock = pack("s s x4 q q i x4", 1, 0, 0, 0, 0);
        fcntl($file, 5, $lock) or exit 0;
        exit 0 if (unpack("s s x4 q q i", $lock))[0] != 2;
    }
    exit 1' /var/lib/dpkg/lock-frontend /var/lib/dpkg/lock
}
state() { stat -c '%i %y' /var/lib/dpkg/status /var/lib/apt/extended_states 2> /dev/null; }
locked && exit 75
before=$(state)
dpkg-query --show --showformat '${Package}\t${Version}\t${Architecture}\t${db:Status-Status}\n' &&
    echo && apt-mark showmanual || exit
test "$(state)" = "$before" && ! locked || exit 75"#;

/// Changes whenever the package database or a package list does.
const FINGERPRINT: &str = "cd /var/lib && stat -c '%n %i %s %y' dpkg/status apt/lists/* \
     apt/extended_states /etc/apt/* /etc/apt/*.d/* 2> /dev/null; true";

/// A started root, as long as somebody uses it.
pub struct Root<'a> {
    session: Rc<Session<'a>>,
    runtime: &'a dyn Runtime,
    pub record: RootGeneration,
    pub state: EnvironmentState,
}

pub fn unknown(code: &str) -> BackendFailure {
    BackendFailure::Unknown(StateCode::new(code))
}

pub fn malformed() -> BackendFailure {
    unknown("unexpected-output")
}

/// What an error about the root means for a package command. Its text goes to the user.
pub fn failure(error: &EnvironmentError, progress: Progress) -> BackendFailure {
    progress(&error.to_string());
    match error {
        EnvironmentError::Busy(_) => BackendFailure::Busy,
        EnvironmentError::StaleGeneration { .. } => {
            BackendFailure::Stale(vec![Component::Proposal])
        }
        EnvironmentError::NotReady { .. } => unknown("environment-not-ready"),
        EnvironmentError::RootMissing(_) => unknown("root-missing"),
        EnvironmentError::Record(_) => unknown("environment-record-unusable"),
        _ => BackendFailure::Unavailable,
    }
}

impl<'a> Root<'a> {
    pub fn new(session: Rc<Session<'a>>, runtime: &'a dyn Runtime, view: &EnvironmentView) -> Self {
        Self {
            session,
            runtime,
            record: view.environment.root().clone(),
            state: view.state,
        }
    }

    pub fn execute<'p>(
        &self,
        arguments: impl IntoIterator<Item = &'p str>,
        progress: Progress,
    ) -> Result<Finished> {
        let program = Program {
            arguments: arguments.into_iter().collect(),
            directory: "/",
            variables: vec![
                // English messages, and names and descriptions as they are.
                ("LC_ALL", "C.UTF-8"),
                ("DEBIAN_FRONTEND", "noninteractive"),
                ("HOME", "/root"),
            ],
            sees_all: false,
        };
        self.runtime
            .execute(self.session.root(), &program)
            .map_err(|error| failure(&error, progress))
    }

    /// Runs a script of Scud and returns what it printed. It has to succeed.
    pub fn script(&self, script: &str, arguments: &[&str], progress: Progress) -> Result<String> {
        let fixed = ["/usr/bin/sh", "-c", script, "sh"];
        let words = fixed.into_iter().chain(arguments.iter().copied());
        let done = self.execute(words, progress)?;
        match done.code {
            0 => Ok(done.stdout),
            BUSY => Err(BackendFailure::Busy),
            _ => {
                for line in done.stderr.lines() {
                    progress(line);
                }
                Err(unknown("query-failed"))
            }
        }
    }

    pub fn fingerprint(&self, progress: Progress) -> Result<String> {
        self.script(FINGERPRINT, &[], progress)
    }

    /// Every package that is installed or was not finished, while nobody changes them. Kept
    /// configuration files alone are no package.
    pub fn inventory(&self, progress: Progress) -> Result<Vec<InstalledPackage>> {
        let text = self.script(INSTALLED, &[], progress)?;
        let (packages, manual) = text.split_once("\n\n").ok_or_else(malformed)?;
        inventory(packages, manual)
    }
}

fn inventory(packages: &str, manual: &str) -> Result<Vec<InstalledPackage>> {
    let manual: BTreeSet<_> = manual.lines().collect();
    let found: Vec<_> = packages
        .lines()
        .filter_map(|line| {
            let [name, version, arch, state] = line.split('\t').collect::<Vec<_>>()[..] else {
                return Some(Err(malformed()));
            };
            let incomplete = match state {
                "installed" => None,
                "config-files" | "not-installed" => return None,
                other => Some(other.to_owned()),
            };
            let qualified = format!("{name}:{arch}");
            let explicit = manual.contains(name) || manual.contains(qualified.as_str());
            Some(Ok(InstalledPackage {
                name: name.to_owned(),
                arch: arch.to_owned(),
                version_raw: version.to_owned(),
                reason: InstallReason::of_new(explicit),
                incomplete,
            }))
        })
        .collect::<Result<_>>()?;
    // dpkg is a package itself.
    if found.is_empty() {
        return Err(unknown("incomplete-installed-database"));
    }
    // Scud names an installed package by its name alone.
    let names: BTreeSet<_> = found.iter().map(|package| &package.name).collect();
    if names.len() != found.len() {
        return Err(unknown("package-of-two-architectures"));
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installed_incomplete_and_absent_are_three_things() {
        let text = "apt\t2.8.3\tamd64\tinstalled\njq\t1.7.1\tamd64\tunpacked\n\
            libjq1\t1.7.1\tamd64\thalf-configured\nman\t1.0\tall\tconfig-files\n";
        let found = inventory(text, "apt\njq:amd64\n").unwrap();
        let seen: Vec<_> = found.iter().map(ToString::to_string).collect();
        assert_eq!(
            seen,
            [
                "apt 2.8.3 (explicit)",
                "jq 1.7.1 (explicit, only unpacked)",
                "libjq1 1.7.1 (dependency, only half-configured)"
            ]
        );
    }

    #[test]
    fn a_list_that_is_not_understood_is_no_inventory() {
        for text in [
            "",
            "apt\t2.8.3\tamd64",
            "a\t1\tamd64\tinstalled\na\t1\ti386\tinstalled",
        ] {
            assert!(inventory(text, "").is_err(), "{text:?}");
        }
    }
}
