//! What DNF's own solver says about a change, without making it.
//!
//! DNF writes a transaction into a directory instead of running it, as JSON and with every package
//! file that it needs. Later it replays exactly that. So the plan has DNF's own words, and nothing
//! is read from a table for people except the reasons why there is no solution.

use std::collections::{BTreeMap, BTreeSet};

use scud_core::{
    Action, ActionCause, Artifact, BackendFailure, Blocker, BlockerCode, Digest, Effect,
    InstallReason, InstalledPackage, SourceId,
};
use scud_runtime::dnf::version;
use serde::{Deserialize, de::IgnoredAny};

use crate::root::{Progress, Root, malformed, unknown};

type Result<T> = std::result::Result<T, BackendFailure>;

/// Where the package files of the last plan stay until they are installed. DNF puts the files of a
/// stored transaction only beside it, not into its own cache, and would download them anew for
/// each step. It takes a file that is there already if the digest is the one in the list.
pub const KEPT: &str = "/var/cache/scud/packages";

/// Makes room for a transaction, with the files that are there already.
const BEGIN: &str = r#"rm -rf "$1" && mkdir -p "$1/packages" "$2" || exit
for file in "$2"/*.rpm; do test ! -e "$file" || ln "$file" "$1/packages" || exit; done"#;

/// Takes away the files that this transaction does not have, and keeps the others for the next one.
const KEEP: &str = r#"cd "$1/packages" || exit
has_any=
for file in *.rpm; do
    if grep -qF "/$file\"" ../transaction.json; then has_any=yes; else rm -f "$file"; fi
done
test -z "$has_any" || { rm -rf "$2" && mkdir -p "$2" && ln *.rpm "$2"; }"#;

/// Prints the stored transaction, and for each of its files the digest, the size, the name, what
/// package it is and which others it replaces.
const STORED: &str = r#"cd "$1" && cat transaction.json || exit
for file in packages/*.rpm; do
    test -e "$file" || continue
    printf '\036%s\t%s\t%s\t' "$(sha256sum < "$file" | cut -d ' ' -f 1)" "$(stat -c %s "$file")" "$file"
    rpm --query --package --nosignature "$2" "$file" || exit
done"#;

/// How the system calls a full disk.
pub const NO_SPACE: &str = "No space left on device";

const FILE: &str = "--queryformat=%{NAME}\\t%{EPOCHNUM}:%{VERSION}-%{RELEASE}\\t%{ARCH}\\n\
    [%{OBSOLETENAME}\\n]";

#[derive(Debug, Deserialize)]
struct Transaction {
    #[serde(default)]
    rpms: Vec<Step>,
    #[serde(default)]
    groups: Vec<IgnoredAny>,
    #[serde(default)]
    environments: Vec<IgnoredAny>,
}

#[derive(Debug, Deserialize)]
struct Step {
    nevra: String,
    action: String,
    reason: String,
    repo_id: String,
    package_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct File {
    sha256: Digest,
    size: u64,
    name: String,
    version: String,
    arch: String,
    replaces: Vec<String>,
}

/// DNF's answer to one request.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Solution {
    pub actions: Vec<Action>,
    pub blockers: Vec<Blocker>,
    /// Packages that DNF left out of an update, because they fit no other one.
    pub skipped: Vec<String>,
    /// The size of all files together.
    pub bytes: u64,
}

/// What a plan is made for.
#[derive(Debug, Clone, Copy)]
pub struct Wanted<'w> {
    /// The one package that somebody asked for. `None` for a whole update.
    pub name: Option<&'w str>,
    /// The packages that a repair asks for by name.
    pub repairs: &'w [&'w str],
    /// Whether everything else that is older is to be updated too.
    pub is_update: bool,
    pub source: &'w SourceId,
    pub installed: &'w [InstalledPackage],
}

impl Root<'_> {
    /// Lets DNF solve a request and store the transaction in a new directory of the root.
    pub fn solve(
        &self,
        directory: &str,
        request: &[&str],
        wanted: Wanted,
        progress: Progress,
    ) -> Result<Solution> {
        self.script(BEGIN, &[directory, KEPT], progress)?;
        let store = format!("--store={directory}");
        let words: Vec<_> = request.iter().copied().chain([store.as_str()]).collect();
        let done = self.dnf(&words, progress)?;
        let printed = format!("{}\n{}", done.stdout, done.stderr);
        if done.code != 0 && printed.contains(NO_SPACE) {
            return Err(BackendFailure::NoSpace);
        }
        if done.code != 0 {
            let blockers = refusal(&printed);
            if blockers.is_empty() {
                for line in done.stderr.lines() {
                    progress(&format!("dnf: {line}"));
                }
                let failed_to_fetch = ["Cannot download", "Failed to download", "Curl error"];
                return Err(
                    match failed_to_fetch.iter().any(|text| printed.contains(text)) {
                        true => BackendFailure::Unavailable,
                        false => unknown("dnf-error"),
                    },
                );
            }
            return Ok(Solution {
                blockers,
                ..Solution::default()
            });
        }
        let skipped = skipped(&printed);
        if printed.lines().any(|line| line.trim() == "Nothing to do.") {
            return Ok(Solution {
                skipped,
                ..Solution::default()
            });
        }
        self.script(KEEP, &[directory, KEPT], progress)?;
        let text = self.script(STORED, &[directory, FILE], progress)?;
        Ok(Solution {
            skipped,
            ..solution(&text, wanted)?
        })
    }
}

/// Why DNF found no solution: the lines after `Failed to resolve the transaction:`, one blocker for
/// each problem.
fn refusal(printed: &str) -> Vec<Blocker> {
    let Some((_, reasons)) = printed.split_once("Failed to resolve the transaction:\n") else {
        return Vec::new();
    };
    let mut problems: Vec<String> = Vec::new();
    for line in reasons
        .lines()
        .take_while(|line| !line.starts_with("You can try"))
    {
        let line = line.trim_end();
        match problems.last_mut().filter(|_| line.starts_with(' ')) {
            Some(problem) => {
                problem.push_str("; ");
                problem.push_str(line.trim_start().trim_start_matches("- "));
            }
            None if line.is_empty() => {}
            None => problems.push(line.to_owned()),
        }
    }
    problems
        .into_iter()
        .map(|message| Blocker {
            code: match message.as_str() {
                text if text.contains("protected packages") => BlockerCode::Protected,
                text if text.contains(" conflicts with ") => BlockerCode::Conflict,
                _ => BlockerCode::UnsatisfiedDependency,
            },
            message,
        })
        .collect()
}

/// The packages in the tables `Skipping packages with conflicts:` and `... with broken
/// dependencies:`.
fn skipped(printed: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut is_inside = false;
    for line in printed.lines() {
        if line.starts_with(' ') {
            found.extend(line.split_whitespace().next().filter(|_| is_inside));
        } else {
            is_inside = line.starts_with("Skipping packages");
        }
    }
    found.into_iter().map(str::to_owned).collect()
}

/// Reads all of a stored transaction. An effect that Scud has no word for is an error, so nothing
/// happens that the plan does not show.
fn solution(text: &str, wanted: Wanted) -> Result<Solution> {
    let mut parts = text.split('\u{1e}');
    let transaction = parts.next().unwrap_or_default();
    let transaction: Transaction = serde_json::from_str(transaction).map_err(|_| malformed())?;
    if !transaction.groups.is_empty() || !transaction.environments.is_empty() {
        return Err(unknown("unexpected-effect"));
    }
    let mut files: BTreeMap<_, _> = parts.map(file).collect::<Result<_>>()?;
    let known: BTreeMap<_, _> = wanted
        .installed
        .iter()
        .map(|package| {
            (
                nevra(&package.name, &package.version_raw, &package.arch),
                package,
            )
        })
        .collect();
    // Somebody installed the package with RPM alone, and DNF would only note that it was wanted.
    if !transaction.rpms.is_empty()
        && transaction
            .rpms
            .iter()
            .all(|step| step.action == "Reason Change")
    {
        return Ok(Solution::default());
    }
    let (coming, going): (Vec<_>, Vec<_>) = transaction
        .rpms
        .into_iter()
        .partition(|step| step.package_path.is_some());

    let mut solution = Solution::default();
    let mut replaced: BTreeSet<_> = going
        .iter()
        .filter(|step| step.action == "Replaced")
        .map(|step| step.nevra.as_str())
        .collect();
    // Which new package stands in the place of which name.
    let mut replacing = BTreeMap::new();
    for step in &coming {
        let path = step.package_path.as_deref().unwrap_or_default();
        let path = path.strip_prefix("./").unwrap_or(path);
        let file = files.remove(path).ok_or_else(malformed)?;
        if nevra(&file.name, &file.version, &file.arch) != step.nevra {
            return Err(malformed());
        }
        let old: Vec<_> = known.values().filter(|one| one.name == file.name).collect();
        let same = old.iter().find(|one| one.version_raw == file.version);
        let before = same.or(old.first()).copied();
        let effect = match (step.action.as_str(), before) {
            ("Install", None) => Effect::Install,
            ("Upgrade", Some(_)) => Effect::Upgrade,
            ("Downgrade", Some(_)) => Effect::Downgrade,
            ("Reinstall", Some(before)) if before.version_raw == file.version => Effect::Reinstall,
            _ => return Err(unknown("unexpected-effect")),
        };
        if let Some(before) = before {
            // The old version goes in the same step.
            let old = nevra(&before.name, &before.version_raw, &before.arch);
            if !replaced.remove(old.as_str()) {
                return Err(unknown("inconsistent-transaction"));
            }
        }
        if old.len() > 1 {
            // An interrupted update left an older version beside this one.
            replacing.insert(file.name.clone(), file.name.clone());
        }
        let cause = match wanted.name {
            Some(name) if name == file.name => ActionCause::Requested,
            _ if wanted.repairs.contains(&file.name.as_str()) => ActionCause::Repair,
            None if wanted.is_update => ActionCause::Update,
            _ => ActionCause::Dependency,
        };
        solution.bytes += file.size;
        for name in &file.replaces {
            replacing.insert(name.clone(), file.name.clone());
        }
        solution.actions.push(Action {
            effect,
            reason: match before {
                _ if cause == ActionCause::Requested => InstallReason::Explicit,
                Some(before) => before.reason,
                None => match step.reason.as_str() {
                    "User" | "Group" => InstallReason::Explicit,
                    _ => InstallReason::Dependency,
                },
            },
            cause,
            name: file.name,
            arch: file.arch,
            before_version_raw: before.map(|before| before.version_raw.clone()),
            after_version_raw: Some(file.version),
            artifact: Some(Artifact {
                source_id: wanted.source.clone(),
                repository: repository(&step.repo_id).to_owned(),
                file_name: path.trim_start_matches("packages/").to_owned(),
                sha256: file.sha256,
            }),
        });
    }
    for step in &going {
        let is_replaced = step.action == "Replaced";
        if is_replaced && !replaced.contains(step.nevra.as_str()) {
            continue;
        }
        let before = known
            .get(&step.nevra)
            .ok_or_else(|| unknown("inconsistent-transaction"))?;
        let cause = match (step.action.as_str(), replacing.get(&before.name)) {
            ("Replaced", Some(name)) => ActionCause::ReplacedBy { name: name.clone() },
            ("Remove", _) if wanted.name == Some(before.name.as_str()) => ActionCause::Requested,
            ("Remove", _) => ActionCause::Dependency,
            // It would go for a reason that nothing explains.
            _ => return Err(unknown("unexpected-effect")),
        };
        solution.actions.push(Action {
            effect: Effect::Remove,
            cause,
            name: before.name.clone(),
            arch: before.arch.clone(),
            before_version_raw: Some(before.version_raw.clone()),
            after_version_raw: None,
            reason: before.reason,
            artifact: None,
        });
    }
    if !files.is_empty() || solution.actions.is_empty() {
        return Err(malformed());
    }
    // DNF can answer the same request with the same packages in another order, and RPM has its own.
    // An approval is about the packages.
    solution.actions.sort_by_cached_key(|action| {
        let is_wanted = action.cause == ActionCause::Requested;
        let own = (action.name.clone(), action.arch.clone());
        let version = action.before_version_raw.clone();
        (action.effect == Effect::Remove, !is_wanted, own, version)
    });
    Ok(solution)
}

fn file(text: &str) -> Result<(String, File)> {
    let mut lines = text.lines();
    let first: Vec<_> = lines.next().unwrap_or_default().split('\t').collect();
    let [sha256, size, path, name, complete, arch] = first[..] else {
        return Err(malformed());
    };
    let file = File {
        sha256: sha256.to_owned().try_into().map_err(|_| malformed())?,
        size: size.parse().map_err(|_| malformed())?,
        name: name.to_owned(),
        version: version(complete).to_owned(),
        arch: arch.to_owned(),
        replaces: lines
            .filter(|line| !line.is_empty())
            .map(str::to_owned)
            .collect(),
    };
    Ok((path.to_owned(), file))
}

/// DNF's own name of one exact package. It leaves out an epoch of 0, as [`version`] does.
pub fn nevra(name: &str, version: &str, arch: &str) -> String {
    format!("{name}-{version}.{arch}")
}

/// A stored package says where it came from as `@stored_transaction(fedora)`.
fn repository(id: &str) -> &str {
    let inner = id.strip_prefix("@stored_transaction(");
    inner.and_then(|id| id.strip_suffix(')')).unwrap_or(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn package(name: &str, version: &str) -> InstalledPackage {
        InstalledPackage {
            name: name.to_owned(),
            arch: "x86_64".to_owned(),
            version_raw: version.to_owned(),
            reason: InstallReason::Dependency,
            incomplete: None,
        }
    }

    fn solve(json: &str, files: &[&str], name: Option<&str>) -> Result<Solution> {
        let source = "fedora".parse().unwrap();
        let digest = "a".repeat(64);
        let files: Vec<_> = files
            .iter()
            .map(|file| format!("\u{1e}{digest}\t10\t{file}\n"))
            .collect();
        let installed = [
            package("old", "1-1"),
            package("twice", "1-1"),
            package("twice", "2-1"),
            package("vim", "2:9.1-1"),
        ];
        let wanted = Wanted {
            name,
            repairs: &["twice"],
            is_update: name.is_none(),
            source: &source,
            installed: &installed,
        };
        solution(&format!("{json}{}", files.concat()), wanted)
    }

    fn step(nevra: &str, action: &str, path: Option<&str>) -> String {
        let path = path.map_or_else(String::new, |path| {
            format!(r#","package_path":"./packages/{path}""#)
        });
        format!(
            r#"{{"nevra":"{nevra}","action":"{action}","reason":"User","repo_id":"@stored_transaction(updates)"{path}}}"#
        )
    }

    fn rpms(steps: &[String]) -> String {
        format!(r#"{{"rpms":[{}],"version":"1.0"}}"#, steps.join(","))
    }

    #[test]
    fn every_replaced_package_is_shown_with_its_reason() {
        let json = rpms(&[
            step("vim-2:9.2-1.x86_64", "Upgrade", Some("vim.rpm")),
            step("vim-2:9.1-1.x86_64", "Replaced", None),
            step("new-1-1.x86_64", "Install", Some("new.rpm")),
            step("old-1-1.x86_64", "Replaced", None),
        ]);
        let files = [
            "packages/vim.rpm\tvim\t2:9.2-1\tx86_64",
            "packages/new.rpm\tnew\t0:1-1\tx86_64\nold\nolder",
        ];
        let found = solve(&json, &files, None).unwrap();
        let seen: Vec<_> = found
            .actions
            .iter()
            .map(|one| {
                (
                    one.name.as_str(),
                    one.effect,
                    one.before_version_raw.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            seen,
            [
                ("new", Effect::Install, None),
                ("vim", Effect::Upgrade, Some("2:9.1-1")),
                ("old", Effect::Remove, Some("1-1")),
            ]
        );
        let name = "new".to_owned();
        assert_eq!(found.actions[2].cause, ActionCause::ReplacedBy { name });
        let artifact = found.actions[1].artifact.as_ref().unwrap();
        assert_eq!(
            (
                artifact.repository.as_str(),
                artifact.file_name.as_str(),
                found.bytes
            ),
            ("updates", "vim.rpm", 20)
        );
        // Without the reason in the new package's file, nothing explains why the old one goes.
        let files = [files[0], "packages/new.rpm\tnew\t0:1-1\tx86_64"];
        assert_eq!(
            solve(&json, &files, None),
            Err(unknown("unexpected-effect"))
        );
    }

    #[test]
    fn an_effect_without_a_word_is_no_plan() {
        let file = ["packages/vim.rpm\tvim\t2:9.2-1\tx86_64"];
        for steps in [
            vec![step("vim-2:9.2-1.x86_64", "Reinstall", Some("vim.rpm"))],
            vec![step("vim-2:9.2-1.x86_64", "Upgrade", Some("vim.rpm"))],
            vec![step("vim-9.2-1.x86_64", "Upgrade", Some("vim.rpm"))],
            vec![
                step("vim-2:9.1-1.x86_64", "Reason Change", None),
                step("old-1-1.x86_64", "Remove", None),
            ],
            Vec::new(),
        ] {
            assert!(solve(&rpms(&steps), &file, None).is_err(), "{steps:?}");
        }
        // Nothing is installed, changed or removed.
        let reason = rpms(&[step("vim-2:9.1-1.x86_64", "Reason Change", None)]);
        assert_eq!(solve(&reason, &[], Some("vim")), Ok(Solution::default()));
        let group = r#"{"groups":[{"id":"core"}],"rpms":[],"version":"1.0"}"#;
        assert_eq!(solve(group, &[], None), Err(unknown("unexpected-effect")));
    }

    #[test]
    fn the_order_of_dnf_makes_no_other_plan() {
        let steps =
            ["new", "b", "a"].map(|name| (format!("{name}-1-1.x86_64"), name.to_owned() + ".rpm"));
        let step = |(nevra, file): &(String, String)| step(nevra, "Install", Some(file));
        let files =
            ["new", "b", "a"].map(|name| format!("packages/{name}.rpm\t{name}\t1-1\tx86_64"));
        let files = files.each_ref().map(String::as_str);
        let one = solve(&rpms(&steps.each_ref().map(step)), &files, Some("new")).unwrap();
        let [new, b, a] = steps.each_ref().map(step);
        let other = solve(&rpms(&[a, new, b]), &files, Some("new")).unwrap();
        assert_eq!(one, other);
        let names: Vec<_> = one.actions.iter().map(|one| one.name.as_str()).collect();
        assert_eq!(names, ["new", "a", "b"], "the requested one is the first");
    }

    #[test]
    fn the_older_of_two_versions_goes_when_the_new_one_is_installed_again() {
        let json = rpms(&[
            step("twice-2-1.x86_64", "Reinstall", Some("twice.rpm")),
            step("twice-1-1.x86_64", "Replaced", None),
            step("twice-2-1.x86_64", "Replaced", None),
        ]);
        let found = solve(&json, &["packages/twice.rpm\ttwice\t2-1\tx86_64"], None).unwrap();
        let name = "twice".to_owned();
        let seen: Vec<_> = found
            .actions
            .iter()
            .map(|one| (one.effect, one.before_version_raw.as_deref(), &one.cause))
            .collect();
        assert_eq!(
            seen,
            [
                (Effect::Reinstall, Some("2-1"), &ActionCause::Repair),
                (
                    Effect::Remove,
                    Some("1-1"),
                    &ActionCause::ReplacedBy { name }
                ),
            ]
        );
    }

    #[test]
    fn a_removal_names_who_goes_with_it() {
        let json = rpms(&[
            step("old-1-1.x86_64", "Remove", None),
            step("vim-2:9.1-1.x86_64", "Remove", None),
        ]);
        let found = solve(&json, &[], Some("old")).unwrap();
        let causes: Vec<_> = found.actions.iter().map(|one| one.cause.clone()).collect();
        assert_eq!(causes, [ActionCause::Requested, ActionCause::Dependency]);
    }

    #[test]
    fn a_refusal_keeps_dnfs_own_reasons() {
        let printed = "Repositories loaded.\nFailed to resolve the transaction:\n\
            Problem 1: The operation would result in broken dependencies for the following protected packages: dnf5\n\
            Problem 2: package a requires b, but none of the providers can be installed\n\
            \x20 - conflicting requests\nYou can try to add to command line:\n  --skip-broken\n";
        let clash = "Failed to resolve the transaction:\nProblem: installed package a-1-1.noarch conflicts with a < 2 provided by b\n";
        assert_eq!(refusal(clash)[0].code, BlockerCode::Conflict);
        let found = refusal(printed);
        let codes: Vec<_> = found.iter().map(|one| one.code).collect();
        assert_eq!(
            codes,
            [BlockerCode::Protected, BlockerCode::UnsatisfiedDependency]
        );
        assert!(found[1].message.ends_with("; conflicting requests"));
        assert!(refusal("Something else").is_empty());
        let table = "Upgrading:\n a x86_64 1 updates\nSkipping packages with broken dependencies:\n b x86_64 2 updates\n\n";
        assert_eq!(skipped(table), ["b"]);
    }
}
