//! What the installed packages of a root offer to people, and which of them need each other.

use std::collections::{BTreeMap, BTreeSet};

use scud_core::{BackendFailure, EntryPoints, InstalledPackage};

use crate::root::{Progress, Root, malformed, unknown};

type Result<T> = std::result::Result<T, BackendFailure>;

/// Prints every file that a package installs. RPM also names files that something else makes there,
/// such as `/usr/bin/nc` for each package that can be behind that link of `alternatives`.
const FILES: &str = r#"rpm --query --list --noghost "$1""#;

/// How many parentheses of a requirement can be inside each other.
const DEPTH: u8 = 100;

/// What to ask for each installed package: its name, what it provides and what it requires.
const RELATIONS: &str =
    "--queryformat=N\\t%{NAME}\\n[P\\t%{PROVIDENAME}\\n][R\\t%{REQUIRENAME}\\n]";

/// Prints who has each of these files. A package can require a file that its owner does not name
/// among what it provides, and under a path that leads there by a link, so RPM has to say it.
const OWNERS: &str = r#"for path; do
    test -e "$path" || continue
    if owners=$(rpm --query --whatprovides --queryformat '%{NAME}\n' "$path"); then
        printf '%s\n' "$owners" | while IFS= read -r owner; do printf '%s\t%s\n' "$path" "$owner"; done
    else
        case $owners in *' is not owned by any package') ;; *) exit 1 ;; esac
    fi
done"#;

impl Root<'_> {
    pub fn entries(&self, package: &InstalledPackage, progress: Progress) -> Result<EntryPoints> {
        // Two architectures of a package have different programs.
        let exact = format!("{}.{}", package.name, package.arch);
        self.0.entries(FILES, &exact, progress)
    }

    pub fn dependents(&self, progress: Progress) -> Result<BTreeMap<String, Vec<String>>> {
        let text = self.script(r#"rpm --query --all "$1""#, &[RELATIONS], progress)?;
        let relations = Relations::read(&text)?;
        let files: Vec<_> = relations.files().into_iter().collect();
        let owners = match files.is_empty() {
            true => String::new(),
            false => self.script(OWNERS, &files, progress)?,
        };
        relations.dependents(&owners)
    }
}

type Names<'t> = BTreeSet<&'t str>;

struct Relations<'t> {
    /// Each package with what it requires.
    installed: Vec<(&'t str, Vec<&'t str>)>,
    /// Every name that something installed answers to.
    providers: BTreeMap<&'t str, Names<'t>>,
}

impl<'t> Relations<'t> {
    fn read(text: &'t str) -> Result<Self> {
        let mut installed: Vec<(&str, Vec<&str>)> = Vec::new();
        let mut providers: BTreeMap<_, Names> = BTreeMap::new();
        for line in text.lines() {
            match (line.split_once('\t'), installed.last_mut()) {
                (Some(("N", name)), _) => installed.push((name, Vec::new())),
                (Some(("P", provided)), Some((package, _))) => {
                    providers.entry(provided).or_default().insert(*package);
                }
                (Some(("R", required)), Some((_, needs))) => needs.push(required),
                _ => return Err(malformed()),
            }
        }
        if installed.is_empty() {
            return Err(unknown("incomplete-installed-database"));
        }
        Ok(Self {
            installed,
            providers,
        })
    }

    /// The required files that no package names among what it provides.
    fn files(&self) -> Names<'t> {
        let needs = self.installed.iter().flat_map(|(_, needs)| needs);
        needs
            .flat_map(|need| need.split(' '))
            .map(|word| word.trim_matches(['(', ')']))
            .filter(|word| word.starts_with('/') && !self.providers.contains_key(word))
            .collect()
    }

    fn dependents(mut self, owners: &'t str) -> Result<BTreeMap<String, Vec<String>>> {
        for line in owners.lines() {
            let (path, owner) = line.split_once('\t').ok_or_else(malformed)?;
            self.providers.entry(path).or_default().insert(owner);
        }
        let mut found: BTreeMap<&str, Names> = self
            .installed
            .iter()
            .map(|(package, _)| (*package, Names::new()))
            .collect();
        for (package, needs) in &self.installed {
            for need in needs {
                let mut rest = *need;
                let able = if need.starts_with('(') {
                    self.able(&mut rest, DEPTH).ok_or_else(malformed)?
                } else {
                    self.named(need)
                };
                // With several of them installed, it can do without each one. All of them are
                // named, because removing the others first would change that.
                for provider in able.into_iter().filter(|provider| provider != package) {
                    found.entry(provider).or_default().insert(*package);
                }
            }
        }
        Ok(found
            .into_iter()
            .map(|(name, own)| {
                (
                    name.to_owned(),
                    own.into_iter().map(str::to_owned).collect(),
                )
            })
            .collect())
    }

    fn named(&self, name: &str) -> Names<'t> {
        self.providers.get(name).cloned().unwrap_or_default()
    }

    /// The installed packages that fulfil the first dependency in the text, such as
    /// `(a >= 1 if (b or c))`, without a look at the versions. An operand is a name or another one
    /// in parentheses, up to `depth` of them. `None` if RPM's grammar has no such text.
    fn able(&self, rest: &mut &str, depth: u8) -> Option<Names<'t>> {
        let Some(inner) = rest.strip_prefix('(') else {
            let name = word(rest);
            if rest.trim_start().starts_with(['<', '=', '>']) {
                word(rest);
                word(rest);
            }
            return (!name.is_empty()).then(|| self.named(name));
        };
        let depth = depth.checked_sub(1)?;
        *rest = inner;
        let mut able = self.able(rest, depth)?;
        loop {
            if let Some(after) = rest.trim_start().strip_prefix(')') {
                *rest = after;
                return Some(able);
            }
            let operator = word(rest);
            *rest = rest.trim_start();
            let other = self.able(rest, depth)?;
            able = match operator {
                "and" | "or" => &able | &other,
                // One package has to be both, or the first one only.
                "with" => &able & &other,
                "without" => &able - &other,
                "if" | "unless" => {
                    let mut before = *rest;
                    let otherwise = if word(&mut before) == "else" {
                        *rest = before.trim_start();
                        self.able(rest, depth)?
                    } else {
                        Names::new()
                    };
                    let is_first = other.is_empty() == (operator == "unless");
                    if is_first { able } else { otherwise }
                }
                _ => return None,
            };
        }
    }
}

/// Takes the first word of the text. A closing parenthesis ends it, unless it was opened in it, as
/// in `libjq.so.1()(64bit)`.
fn word<'t>(rest: &mut &'t str) -> &'t str {
    let text = rest.trim_start();
    let mut open = 0_u32;
    let end = text.find(|character: char| match character {
        '(' => {
            open += 1;
            false
        }
        ')' if open > 0 => {
            open -= 1;
            false
        }
        ')' => true,
        _ => character.is_whitespace(),
    });
    let (word, after) = text.split_at(end.unwrap_or(text.len()));
    *rest = after;
    word
}

#[cfg(test)]
mod tests {
    use std::{fs, os::unix::fs::PermissionsExt, process::Command};

    use super::*;

    /// As RPM prints them.
    const INSTALLED: &str = "N\tjq\nP\tjq\nP\tjq(x86-64)\nR\t/bin/sh\nR\t/usr/bin/bash\n\
        R\tlibjq.so.1()(64bit)\nR\trpmlib(RichDependencies)\n\
        N\tjq-libs\nP\tjq-libs\nP\tlibjq.so.1()(64bit)\nR\tlibonig.so.5()(64bit)\n\
        N\toniguruma\nP\tlibonig.so.5()(64bit)\nP\toniguruma\nR\toniguruma\n\
        N\tbash\nP\t/bin/sh\nP\tbash\n\
        N\tgpg-pubkey\nP\tgpg(00)\nR\t(none)\n";

    #[test]
    fn a_dependency_can_be_a_package_a_library_or_a_file() {
        let relations = Relations::read(INSTALLED).unwrap();
        assert_eq!(relations.files(), Names::from(["/usr/bin/bash"]));
        let found = relations.dependents("/usr/bin/bash\tbash\n").unwrap();
        let of = |name: &str| found[name].iter().map(String::as_str).collect::<Vec<_>>();
        assert_eq!(of("bash"), ["jq"]);
        assert_eq!(of("jq-libs"), ["jq"]);
        assert_eq!(of("oniguruma"), ["jq-libs"], "and not itself");
        assert_eq!(of("jq"), [""; 0]);
        for bad in [
            "",
            "jq\n",
            "P\tjq\n",
            "N\tjq\nX\tjq\n",
            "N\tjq\nR\t(jq xor sh)\n",
        ] {
            let read = Relations::read(bad).and_then(|relations| relations.dependents(""));
            assert!(read.is_err(), "{bad}");
        }
    }

    #[test]
    fn a_condition_counts_as_it_is() {
        for (text, expected) in [
            ("(a or b)", &["a", "b"][..]),
            ("(a >= 1.0-1 or absent)", &["a"]),
            ("(a and b and /usr/bin/a)", &["a", "b"]),
            ("(a if b)", &["a"]),
            ("(a if absent)", &[]),
            ("(a if absent else b)", &["b"]),
            ("(a if (absent or b = 2:1) else b)", &["a"]),
            ("(a unless b)", &[]),
            ("(a unless absent)", &["a"]),
            ("(a unless b else b)", &["b"]),
            ("(lib()(64bit) with lib)", &["a"]),
            ("(lib without b)", &["a"]),
            ("((a if absent) or (b and lib()(64bit)))", &["a", "b"]),
        ] {
            let packages = format!(
                "N\ta\nP\ta\nP\tlib\nP\tlib()(64bit)\nP\t/usr/bin/a\nN\tb\nP\tb\nP\tlib\n\
                 N\tc\nR\t{text}\n"
            );
            let relations = Relations::read(&packages).unwrap();
            assert_eq!(relations.files(), Names::new());
            let found = relations.dependents("").unwrap();
            let needed: Vec<_> = ["a", "b"]
                .into_iter()
                .filter(|name| !found[*name].is_empty())
                .collect();
            assert_eq!(needed, expected, "{text}");
        }
        let nested = |depth: usize| "(".repeat(depth) + "a" + &")".repeat(depth);
        let dependents = |text: &str| {
            let packages = format!("N\ta\nP\ta\nR\t{text}\n");
            Relations::read(&packages).unwrap().dependents("")
        };
        assert!(dependents(&nested(100)).is_ok());
        for bad in ["(a", "(a if)", "()", "(a b)", "(a and"].map(str::to_owned) {
            assert!(dependents(&bad).is_err(), "{bad}");
        }
        for depth in [101, 100_000] {
            assert!(dependents(&nested(depth)).is_err(), "{depth}");
        }
    }

    /// The script with a stand-in for RPM, and real files of this machine.
    #[test]
    fn a_file_without_an_owner_is_no_failure_and_an_unread_database_is_one() {
        let directory = tempfile::tempdir().unwrap();
        let owners = |stand_in: &str| {
            let program = directory.path().join("rpm");
            fs::write(&program, format!("#!/bin/sh\n{stand_in}\n")).unwrap();
            fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
            let done = Command::new("/bin/sh")
                .args(["-c", OWNERS, "sh", "/usr/bin/scud-is-not-there"])
                .args(["/usr/bin/env", "/usr/bin/id"])
                .env("PATH", directory.path())
                .output()
                .unwrap();
            (done.status.code(), String::from_utf8(done.stdout).unwrap())
        };
        assert_eq!(
            owners("echo one; echo two"),
            (
                Some(0),
                "/usr/bin/env\tone\n/usr/bin/env\ttwo\n/usr/bin/id\tone\n/usr/bin/id\ttwo\n"
                    .to_owned()
            )
        );
        assert_eq!(
            owners("echo 'file /usr/bin/env is not owned by any package'; exit 1"),
            (Some(0), String::new())
        );
        assert_eq!(
            owners("echo 'error: cannot open Packages database' >&2; exit 1"),
            (Some(1), String::new())
        );
    }
}
