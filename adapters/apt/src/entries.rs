//! What the installed packages of a root offer to people, and which of them need each other.

use std::collections::{BTreeMap, BTreeSet};

use scud_core::{BackendFailure, EntryPoints, InstalledPackage};

use crate::root::{Progress, Root, malformed, unknown};

type Result<T> = std::result::Result<T, BackendFailure>;

/// Prints what each installed package needs and provides.
const RELATIONS: &str = "dpkg-query --show --showformat \
    '${Package}\\t${db:Status-Status}\\t${Pre-Depends}, ${Depends}\\t${Provides}\\n'";

/// Prints every file of a package in the places of commands, desktop files and icons. A command
/// has to be an executable file, or a link to one. The package's own list is the only source, so
/// a program that something else put there is none of its commands. Without that list it fails.
const ENTRIES: &str = r#"files=$(dpkg-query --listfiles "$1") || exit
printf '%s\n' "$files" | while IFS= read -r path; do
    case $path in
        /bin/*/* | /sbin/*/* | /usr/bin/*/* | /usr/sbin/*/* | /usr/games/*/*) ;;
        /bin/* | /sbin/* | /usr/bin/* | /usr/sbin/* | /usr/games/*)
            if test -f "$path" && test -x "$path"; then printf 'command %s\n' "$path"; fi ;;
        /usr/share/applications/*.desktop)
            if test -f "$path"; then printf 'desktop %s\n' "$path"; fi ;;
        /usr/share/icons/hicolor/*/apps/*.png | /usr/share/pixmaps/*.png)
            if test -f "$path"; then printf 'icon %s\n' "$path"; fi ;;
    esac
done"#;

/// Prints a file that is not larger than the limit.
const READ: &str = r#"test "$(stat -L -c %s "$1")" -le "$2" && base64 -w 0 "$1""#;

impl Root<'_> {
    pub fn entries(&self, package: &InstalledPackage, progress: Progress) -> Result<EntryPoints> {
        let text = self.script(ENTRIES, &[&package.name], progress)?;
        let mut found = EntryPoints::default();
        for line in text.lines() {
            let (kind, path) = line.split_once(' ').ok_or_else(malformed)?;
            let list = match kind {
                "command" => &mut found.commands,
                "desktop" => &mut found.desktop_files,
                "icon" => &mut found.icons,
                _ => return Err(malformed()),
            };
            list.push(path.to_owned());
        }
        Ok(found)
    }

    pub fn read(&self, path: &str, limit: u32, progress: Progress) -> Result<Vec<u8>> {
        let text = self.script(READ, &[path, &limit.to_string()], progress)?;
        base64(text.trim_end()).ok_or_else(malformed)
    }

    pub fn dependents(&self, progress: Progress) -> Result<BTreeMap<String, Vec<String>>> {
        dependents(&self.script(RELATIONS, &[], progress)?)
    }
}

fn base64(text: &str) -> Option<Vec<u8>> {
    let mut bytes = Vec::with_capacity(text.len() / 4 * 3);
    let (mut bits, mut count) = (0_u32, 0);
    for character in text.trim_end_matches('=').bytes() {
        let value = match character {
            b'A'..=b'Z' => character - b'A',
            b'a'..=b'z' => character - b'a' + 26,
            b'0'..=b'9' => character - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        bits = bits << 6 | u32::from(value);
        count += 6;
        if count >= 8 {
            count -= 8;
            bytes.push(u8::try_from(bits >> count & 0xff).ok()?);
        }
    }
    Some(bytes)
}

/// The names in one alternative of a relation, without versions and architectures.
fn name(relation: &str) -> &str {
    let relation = relation.trim();
    let end = relation.find([' ', '(', ':', '[']);
    &relation[..end.unwrap_or(relation.len())]
}

fn dependents(text: &str) -> Result<BTreeMap<String, Vec<String>>> {
    let mut installed = Vec::new();
    // Every name that something installed answers to.
    let mut providers: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for line in text.lines() {
        let [package, state, needs, provides] = line.split('\t').collect::<Vec<_>>()[..] else {
            return Err(malformed());
        };
        if ["config-files", "not-installed"].contains(&state) {
            continue;
        }
        installed.push((package, needs));
        let names = provides.split(',').map(name).chain([package]);
        for name in names.filter(|name| !name.is_empty()) {
            providers.entry(name).or_default().insert(package);
        }
    }
    if installed.is_empty() {
        return Err(unknown("incomplete-installed-database"));
    }
    let mut found: BTreeMap<String, BTreeSet<String>> = installed
        .iter()
        .map(|(package, _)| ((*package).to_owned(), BTreeSet::new()))
        .collect();
    for (package, needs) in &installed {
        for alternatives in needs.split(',').filter(|one| !one.trim().is_empty()) {
            let able: BTreeSet<_> = alternatives
                .split('|')
                .filter_map(|one| providers.get(name(one)))
                .flatten()
                .collect();
            // With several of them installed, it can do without each one. All of them are named,
            // because removing the others first would change that.
            for provider in able.into_iter().filter(|provider| *provider != package) {
                let own = found.entry((*provider).to_owned()).or_default();
                own.insert((*package).to_owned());
            }
        }
    }
    Ok(found
        .into_iter()
        .map(|(name, own)| (name, own.into_iter().collect()))
        .collect())
}

#[cfg(test)]
mod tests {
    use std::{fs, os::unix::fs::PermissionsExt, process::Command};

    use super::*;

    #[test]
    fn a_dependency_can_have_a_version_alternatives_or_another_name() {
        let text = "jq\tinstalled\t, libjq1 (= 1.7.1-3build1), libc6 (>= 2.38)\t\n\
            libjq1\tinstalled\t, libonig5 (>= 6.9.5), libc6:any\t\n\
            libonig5\tinstalled\tdpkg (>= 1.15), \t\n\
            libc6\tinstalled\t, \tlibc6-extra (= 2.39)\n\
            mail\tinstalled\t, exim4 | mail-transport-agent, absent | jq\t\n\
            postfix\tinstalled\t, \tmail-transport-agent\n\
            old\tconfig-files\t, libjq1\t\n";
        let found = dependents(text).unwrap();
        let of = |name: &str| found[name].iter().map(String::as_str).collect::<Vec<_>>();
        assert_eq!(of("libjq1"), ["jq"]);
        assert_eq!(of("libonig5"), ["libjq1"]);
        assert_eq!(of("libc6"), ["jq", "libjq1"]);
        assert_eq!(of("jq"), ["mail"]);
        assert_eq!(of("postfix"), ["mail"], "it provides the name");
        assert_eq!(of("mail"), [""; 0]);
        assert!(!found.contains_key("old"));
        assert!(dependents("jq\tinstalled\n").is_err());
        assert!(dependents("").is_err());
    }

    /// The script with a stand-in for dpkg-query, and real files of this machine.
    #[test]
    fn only_a_missing_list_is_a_failure() {
        let directory = tempfile::tempdir().unwrap();
        let entries = |stand_in: &str| {
            let program = directory.path().join("dpkg-query");
            fs::write(&program, format!("#!/bin/sh\n{stand_in}\n")).unwrap();
            fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
            let done = Command::new("/bin/sh")
                .args(["-c", ENTRIES, "sh", "some-package"])
                .env("PATH", directory.path())
                .output()
                .unwrap();
            (done.status.code(), String::from_utf8(done.stdout).unwrap())
        };
        let found = "command /usr/bin/env\n".to_owned();
        for last in [
            "/usr/bin/scud-is-not-there",
            "/usr/share/doc",
            "/usr/bin/env",
        ] {
            let (code, output) = entries(&format!("printf '%s\\n' /. /usr/bin/env {last}"));
            assert_eq!(code, Some(0), "{last}");
            assert!(output.starts_with(&found), "{output}");
        }
        assert_eq!(
            entries("echo /usr/bin/env; exit 2"),
            (Some(2), String::new())
        );
        assert_eq!(entries("exit 0"), (Some(0), String::new()));
    }

    #[test]
    fn bytes_come_back_as_they_were() {
        for (text, bytes) in [
            ("", &b""[..]),
            ("aQ==", b"i"),
            ("iVBORw0KGgo=", b"\x89PNG\r\n\x1a\n"),
            ("/+7d", b"\xff\xee\xdd"),
        ] {
            assert_eq!(base64(text).as_deref(), Some(bytes), "{text}");
        }
        assert_eq!(base64("a b="), None);
    }
}
