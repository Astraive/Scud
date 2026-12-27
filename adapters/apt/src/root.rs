//! Questions to the programs of a started root.

use std::{collections::BTreeSet, ops::Deref};

use scud_core::{BackendFailure, InstallReason, InstalledPackage};
pub use scud_runtime::{Progress, malformed, unknown};

type Result<T> = std::result::Result<T, BackendFailure>;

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
dpkg-query --show --showformat '${Package}\t${Version}\t${Architecture}\t${db:Status-Status}\t${db:Status-Eflag}\n' &&
    echo && with_whole_list apt-mark showmanual || exit
test "$(state)" = "$before" && ! locked || exit 75"#;

/// Runs a program of APT that sees every package as dpkg does. dpkg notes each step in a file of
/// its own and only puts them into its list when it ends. After an interruption APT would read an
/// old list, so it gets a copy into which dpkg has put them. The copy needs no room on the disk.
pub const WHOLE_LIST: &str = r#"with_whole_list() {
    test -n "$(ls /var/lib/dpkg/updates)" || { "$@"; return; }
    copy=$(mktemp -d -p /dev/shm 2> /dev/null || mktemp -d) && mkdir "$copy/info" &&
        cp -a /var/lib/dpkg/status /var/lib/dpkg/updates "$copy" &&
        cp /var/lib/dpkg/info/format "$copy/info" &&
        dpkg --admindir="$copy" --set-selections < /dev/null &&
        "$@" -o Dir::State::status="$copy/status"
    set -- $?
    rm -rf "$copy"
    return "$1"
}"#;

/// Changes whenever the package database or a package list does.
const FINGERPRINT: &str = "cd /var/lib && stat -c '%n %i %s %y' dpkg/status apt/lists/* \
     apt/extended_states /etc/apt/* /etc/apt/*.d/* 2> /dev/null; true";

/// A started root whose packages APT and dpkg keep.
pub struct Root<'a>(pub scud_runtime::Root<'a>);

impl<'a> Deref for Root<'a> {
    type Target = scud_runtime::Root<'a>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Root<'_> {
    pub fn fingerprint(&self, progress: Progress) -> Result<String> {
        self.script(FINGERPRINT, &[], progress)
    }

    pub fn inventory(&self, progress: Progress) -> Result<Vec<InstalledPackage>> {
        installed(self, progress)
    }
}

/// Whether the files of a package with this state are not all there, so that dpkg refuses to go on
/// before it has unpacked them again. While dpkg replaces the files of a package, and already in
/// the script before that, it has the flag `reinstreq` and any state.
pub fn lacks_files(state: &str) -> bool {
    state == "half-installed" || state.contains(", ")
}

/// Every package that is installed or was not finished, while nobody changes them. Kept
/// configuration files alone are no package.
pub fn installed(root: &scud_runtime::Root, progress: Progress) -> Result<Vec<InstalledPackage>> {
    let text = root.script(&format!("{WHOLE_LIST}\n{INSTALLED}"), &[], progress)?;
    let (packages, manual) = text.split_once("\n\n").ok_or_else(malformed)?;
    inventory(packages, manual)
}

/// Whether dpkg has put its notes into its list, which it does when it ends. Each package that it
/// did not finish is in the list, but after a stop between two packages only the notes are left.
/// APT refuses to work as long as they are there, and it counts the same files.
pub fn has_ended(root: &scud_runtime::Root, progress: Progress) -> Result<bool> {
    let count = "ls /var/lib/dpkg/updates | grep -c '^[0-9]*$'; true";
    Ok(root.script(count, &[], progress)?.trim() == "0")
}

fn inventory(packages: &str, manual: &str) -> Result<Vec<InstalledPackage>> {
    let manual: BTreeSet<_> = manual.lines().collect();
    let found: Vec<_> = packages
        .lines()
        .filter_map(|line| {
            let [name, version, arch, state, flag] = line.split('\t').collect::<Vec<_>>()[..]
            else {
                return Some(Err(malformed()));
            };
            let incomplete = match (state, flag) {
                ("config-files" | "not-installed", _) => return None,
                ("installed", "ok") => None,
                (_, "ok") => Some(state.to_owned()),
                _ => Some(format!("{state}, {flag}")),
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
        let text = "apt\t2.8.3\tamd64\tinstalled\tok\njq\t1.7.1\tamd64\tunpacked\tok\n\
            libjq1\t1.7.1\tamd64\thalf-configured\tok\nman\t1.0\tall\tconfig-files\tok\n\
            nano\t7.2\tamd64\tunpacked\treinstreq\nvim\t9.1\tamd64\tinstalled\treinstreq\n";
        let found = inventory(text, "apt\njq:amd64\n").unwrap();
        let seen: Vec<_> = found.iter().map(ToString::to_string).collect();
        assert_eq!(
            seen,
            [
                "apt 2.8.3 (explicit)",
                "jq 1.7.1 (explicit, only unpacked)",
                "libjq1 1.7.1 (dependency, only half-configured)",
                "nano 7.2 (dependency, only unpacked, reinstreq)",
                "vim 9.1 (dependency, only installed, reinstreq)"
            ]
        );
    }

    #[test]
    fn a_list_that_is_not_understood_is_no_inventory() {
        for text in [
            "",
            "apt\t2.8.3\tamd64\tinstalled",
            "a\t1\tamd64\tinstalled\tok\na\t1\ti386\tinstalled\tok",
        ] {
            assert!(inventory(text, "").is_err(), "{text:?}");
        }
    }
}
