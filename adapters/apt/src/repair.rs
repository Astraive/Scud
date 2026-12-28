//! Finishes what an operation left behind, with APT and dpkg.
//!
//! dpkg writes down how far it came with each package, so what is left is known. APT finishes the
//! last steps of what is unpacked and installs again what is only half installed, or what dpkg was
//! just working on: that has the flag `reinstreq`, and dpkg configures no such package. The same goes
//! for a file that is not what its package says: the images of Debian and Ubuntu tell dpkg not to
//! wait for the disk, so a power cut can leave an empty file in a complete package. If one of them
//! needs a package that the operation did not come to, that one is installed too. APT is asked for
//! each of these packages by name and never to fix what it likes, because it could remove some.

use std::collections::{BTreeMap, BTreeSet};

use scud_core::{
    Action, ActionCause, BackendFailure, Blocker, Effect, InstallReason, InstalledPackage,
    Proposal, Receipt,
};

use crate::{
    change::additions,
    index::Index,
    root::{Progress, Root, has_ended, lacks_files},
};

type Result<T> = std::result::Result<T, BackendFailure>;

/// Runs a command after dpkg has put the notes of an interrupted run into its list. Without that
/// APT refuses to work. No package changes. Then APT also downloads the packages for which
/// [`is_stuck`] says that the command did not.
pub const FETCHED: &str = r#"stuck=$1; shift
dpkg --set-selections < /dev/null && "$@" || exit
test -n "$stuck" || exit 0
eval "$(apt-config shell cache Dir::Cache::archives/d)"
cd "$cache" && exec apt-get download $stuck"#;

/// Unpacks some packages with dpkg, whose digests and files are in the first word, and lets APT do
/// the rest. Then dpkg does what APT does not count: waiting triggers. APT calls every package
/// wanted that it was asked for by name, so those that were not get their mark back.
pub const FINISHED: &str = r#"stuck=$1; dependencies=$2; shift 2
dpkg --set-selections < /dev/null || exit
test -z "$stuck" || (
    eval "$(apt-config shell cache Dir::Cache::archives/d)"
    cd "$cache" && printf %s "$stuck" | sha256sum --check --quiet - &&
        dpkg --force-confdef --force-confold --unpack $(printf %s "$stuck" | cut -c 67-)
) || exit
"$@" &&
    dpkg --force-confdef --force-confold --configure --pending &&
    { test -z "$dependencies" || apt-mark auto $dependencies > /dev/null; }"#;

/// Prints dpkg's rules about the files that it leaves out, an empty line, and each file of some
/// packages that has other contents than the packaged ones or is missing, with a mark for
/// configuration files. dpkg reads the files with its rules in the order of their names.
const CHANGED: &str = r#"sed -n 's/^ *\(path-[a-z]*\)[ =]*/\1 /p' $(LC_ALL=C ls /etc/dpkg/dpkg.cfg.d/* 2> /dev/null) \
    /etc/dpkg/dpkg.cfg /dev/null
echo
for name; do
    dpkg --verify "$name" | sed -n "s|^..5...... |$name |p; s|^missing   |missing $name |p"
done"#;

/// The package lists, and what keeps Scud from using them.
pub struct Lists<'l> {
    pub index: &'l Index,
    pub problems: Vec<Blocker>,
}

/// Whether APT would only finish the last steps of this package, although it says in its
/// simulation that it installs it again. Then it stops with `Internal Error, No file name for`.
/// So dpkg gets the file from Scud.
pub fn is_stuck(action: &Action, installed: &[InstalledPackage]) -> bool {
    let mut own = installed.iter().filter(|one| one.name == action.name);
    let state = own.next().and_then(|one| one.incomplete.as_deref());
    action.effect == Effect::Reinstall && matches!(state, Some("unpacked" | "half-configured"))
}

/// What to ask APT for, from a plan that it has answered.
pub fn request(actions: &[Action], installed: &[InstalledPackage]) -> Vec<String> {
    let own = actions.iter().filter(|action| !is_stuck(action, installed));
    let fixed = ["install", "--reinstall"].map(str::to_owned);
    fixed.into_iter().chain(own.filter_map(versioned)).collect()
}

/// `jq=1.7.1`, if the plan has a file for it.
pub fn versioned(action: &Action) -> Option<String> {
    let version = action.after_version_raw.as_ref()?;
    action.artifact.as_ref()?;
    Some(format!("{}={version}", action.name))
}

/// The planned packages that nobody asked for, as words of a script.
pub fn dependencies(actions: &[Action]) -> String {
    let own = actions.iter().filter(|action| {
        action.after_version_raw.is_some() && action.reason == InstallReason::Dependency
    });
    own.map(|action| action.name.as_str())
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn plan(
    root: &Root,
    proposal: &mut Proposal,
    open: &[Receipt],
    installed: &[InstalledPackage],
    lists: Lists,
    progress: Progress,
) -> Result<()> {
    let incomplete: Vec<_> = installed
        .iter()
        .filter(|one| one.incomplete.is_some())
        .collect();
    let touched: BTreeSet<_> = open.iter().flat_map(Receipt::packages).collect();
    let touched = installed
        .iter()
        .map(|one| one.name.as_str())
        .filter(|name| touched.contains(name));
    let damaged = damaged(&root.script(CHANGED, &touched.collect::<Vec<_>>(), progress)?);
    let absent: Vec<_> = open
        .iter()
        .flat_map(|receipt| &receipt.plan.proposal.actions)
        .filter(|action| action.cause == ActionCause::Requested && action.effect == Effect::Install)
        .map(|action| action.name.as_str())
        .filter(|name| installed.iter().all(|one| one.name != *name))
        .collect();

    if !absent.is_empty() {
        proposal.remarks.push(format!(
            "asked for and not installed, because its turn had not come: {}. A repair only finishes \
             what dpkg has begun, so install it again after that",
            absent.join(", ")
        ));
    }
    if incomplete.is_empty() && damaged.is_empty() {
        proposal.nothing_to_do = has_ended(root, progress)?;
        if !proposal.nothing_to_do {
            proposal.remarks.push(
                "every package is complete, but dpkg was stopped before it had put its notes into \
                 its list, and APT refuses to work until it has"
                    .to_owned(),
            );
        }
        return Ok(());
    }
    // The latest operation counts.
    let planned: BTreeMap<_, _> = open
        .iter()
        .flat_map(|receipt| &receipt.plan.proposal.actions)
        .filter(|action| action.after_version_raw.is_some())
        .map(|action| (action.name.as_str(), action))
        .collect();
    let half = |one: &&&InstalledPackage| one.incomplete.as_deref().is_some_and(lacks_files);
    let mut names: BTreeSet<_> = incomplete
        .iter()
        .filter(half)
        .map(|one| one.name.clone())
        .chain(damaged.iter().cloned())
        .collect();
    let missing = planned.values().filter(|action| {
        let mut known = installed.iter().filter(|one| one.name == action.name);
        !known.any(|one| Some(&one.version_raw) == action.after_version_raw.as_ref())
    });
    let missing: Vec<_> = missing.map(|action| action.name.clone()).collect();
    let missing = root.offered(&missing, progress)?;
    let rest = incomplete.iter().map(|one| one.name.clone()).collect();
    // As little as possible, and more only if that alone does not go together.
    let mut more = [missing, rest].into_iter();
    let simulation = loop {
        let request = ["install", "--reinstall"].into_iter();
        let request: Vec<_> = request.chain(names.iter().map(String::as_str)).collect();
        let simulation = root.simulate(&request, progress)?;
        if simulation.refusal.is_none() && simulation.removed.is_empty() {
            break simulation;
        }
        match more.next() {
            Some(more) => names.extend(more),
            None => break simulation,
        }
    };
    let is_refused = simulation.refusal.is_some();
    let is_known = |name: &str| {
        planned.contains_key(name)
            || damaged.contains(name)
            || incomplete.iter().any(|package| package.name == name)
    };
    let cause = |name: &str| match is_known(name) {
        true => ActionCause::Repair,
        false => ActionCause::Dependency,
    };
    additions(
        root,
        proposal,
        simulation,
        installed,
        lists.index,
        cause,
        progress,
    )?;
    proposal.nothing_to_do = false;
    if is_refused || !proposal.actions.is_empty() {
        proposal.blockers.extend(lists.problems);
    }
    if is_refused {
        return Ok(());
    }
    for package in incomplete {
        if proposal
            .actions
            .iter()
            .any(|action| action.name == package.name)
        {
            continue;
        }
        proposal.actions.push(Action {
            effect: Effect::Configure,
            cause: ActionCause::Repair,
            name: package.name.clone(),
            arch: package.arch.clone(),
            before_version_raw: Some(package.version_raw.clone()),
            after_version_raw: Some(package.version_raw.clone()),
            reason: package.reason,
            artifact: None,
        });
    }
    // APT writes down only at its end which packages nobody asked for.
    for action in &mut proposal.actions {
        if let Some(planned) = planned.get(action.name.as_str()) {
            action.reason = planned.reason;
        }
    }
    Ok(())
}

/// The packages in lines like `libjq1   /usr/lib/libjq.so`, `missing libjq1   /usr/lib/libjq.so` and
/// `nano c /etc/nanorc`. Somebody may have changed or deleted a configuration file, and dpkg itself
/// has left out what its rules say, such as the documentation.
fn damaged(changed: &str) -> BTreeSet<String> {
    let (rules, files) = changed.split_once("\n\n").unwrap_or(("", changed));
    let rules: Vec<_> = rules
        .lines()
        .filter_map(|line| line.split_once(' '))
        .collect();
    let mut found = BTreeSet::new();
    for line in files.lines() {
        let missing = line.strip_prefix("missing ");
        let Some((name, rest)) = missing.unwrap_or(line).split_once(' ') else {
            continue;
        };
        let is_left_out = missing.is_some() && is_left_out(rest.trim_start(), &rules);
        if !rest.starts_with("c ") && !is_left_out {
            found.insert(name.to_owned());
        }
    }
    found
}

/// Whether dpkg does not unpack a file. The last rule that fits decides.
fn is_left_out(path: &str, rules: &[(&str, &str)]) -> bool {
    let mut rules = rules.iter().rev();
    let last = rules.find(|(_, pattern)| fits(pattern, path));
    last.is_some_and(|(rule, _)| *rule == "path-exclude")
}

/// The patterns of dpkg, in which `*` also stands for `/`. One with a set of characters or an
/// escaped one, which no image has, fits everything, so that nothing is called damaged by mistake.
fn fits(pattern: &str, path: &str) -> bool {
    if pattern.contains(['[', '\\']) {
        return true;
    }
    match pattern.split_at_checked(1) {
        None => path.is_empty() && pattern.is_empty(),
        Some(("*", rest)) => {
            let mut ends = path.char_indices().map(|(at, _)| at).chain([path.len()]);
            ends.any(|at| fits(rest, &path[at..]))
        }
        Some((first, rest)) => {
            let mut left = path.chars();
            let next = left.next();
            (first == "?" && next.is_some() || next.is_some_and(|one| first == one.to_string()))
                && fits(rest, left.as_str())
        }
    }
}

#[cfg(test)]
mod tests {
    use scud_core::{Artifact, Digest};

    use super::*;

    #[test]
    fn a_changed_configuration_file_is_no_damage() {
        let text = "libjq1   /usr/lib/libjq.so\nnano c /etc/nanorc\nlibjq1   /usr/lib/other\n";
        assert_eq!(damaged(&format!("\n{text}")), ["libjq1".to_owned()].into());
        assert_eq!(damaged("\nmissing nano c /etc/nanorc\n"), BTreeSet::new());
    }

    #[test]
    fn a_missing_file_is_damage_unless_dpkg_left_it_out() {
        // The rules of Ubuntu's image, and one of somebody else.
        let rules = "path-exclude /usr/share/man/*\npath-exclude /usr/share/doc/*\n\
            path-include /usr/share/doc/*/copyright\npath-include /usr/share/doc/*/changelog.Debian.*\n\
            path-exclude /opt/?/data\n";
        for (path, is_damaged) in [
            ("/usr/bin/nano", true),
            ("/usr/share/man/man1/nano.1.gz", false),
            ("/usr/share/doc/nano/examples/a", false),
            ("/usr/share/doc/nano/copyright", true),
            ("/usr/share/doc/nano/changelog.Debian.gz", true),
            ("/opt/a/data", false),
            ("/opt/ab/data", true),
            ("/opt/a/data/more", true),
        ] {
            let found = damaged(&format!("{rules}\nmissing nano   {path}\n"));
            assert_eq!(found.contains("nano"), is_damaged, "{path}");
        }
        // Without a rule there is no reason for a missing file.
        assert!(!damaged("\nmissing nano   /usr/share/man/a\n").is_empty());
        assert!(damaged("path-exclude /usr/[a-z]*\n\nmissing nano   /opt/a\n").is_empty());
    }

    #[test]
    fn dpkg_gets_what_apt_would_only_configure() {
        let action = |name: &str| Action {
            effect: Effect::Reinstall,
            cause: ActionCause::Repair,
            name: name.to_owned(),
            arch: "amd64".to_owned(),
            before_version_raw: Some("1".to_owned()),
            after_version_raw: Some("1".to_owned()),
            reason: InstallReason::Explicit,
            artifact: Some(Artifact {
                source_id: "ubuntu-24.04".parse().unwrap(),
                repository: "noble".to_owned(),
                file_name: format!("{name}_1_amd64.deb"),
                sha256: Digest::of(name),
            }),
        };
        let package = |(name, state): (&str, Option<&str>)| InstalledPackage {
            name: name.to_owned(),
            arch: "amd64".to_owned(),
            version_raw: "1".to_owned(),
            reason: InstallReason::Explicit,
            incomplete: state.map(str::to_owned),
        };
        // What APT does with a package in each state, asked with 2.8.4: with `reinstreq` it
        // installs it again, and dpkg refuses to configure it. Without that flag it announces the
        // same of the second and the third one and stops with an internal error.
        let states = [
            (None, false, false),
            (Some("unpacked"), false, true),
            (Some("half-configured"), false, true),
            (Some("half-installed"), true, false),
            (Some("half-installed, reinstreq"), true, false),
            (Some("unpacked, reinstreq"), true, false),
            (Some("half-configured, reinstreq"), true, false),
            (Some("triggers-pending, reinstreq"), true, false),
            (Some("installed, reinstreq"), true, false),
            (Some("triggers-pending"), false, false),
        ];
        for (state, lacks, stuck) in states {
            let (action, installed) = (action("nano"), [package(("nano", state))]);
            assert_eq!(state.is_some_and(lacks_files), lacks, "{state:?}");
            assert_eq!(is_stuck(&action, &installed), stuck, "{state:?}");
            let own: &[&str] = if stuck { &[] } else { &["nano=1"] };
            let expected = [&["install", "--reinstall"], own].concat();
            assert_eq!(request(&[action], &installed), expected, "{state:?}");
        }
    }
}
