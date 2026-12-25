//! Finishes what an operation left behind, with APT and dpkg.
//!
//! dpkg writes down how far it came with each package, so what is left is known. APT finishes the
//! last steps of what is unpacked and installs again what is only half installed. If one of them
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
    root::{Progress, Root},
};

type Result<T> = std::result::Result<T, BackendFailure>;

/// Runs a command after dpkg has put the notes of an interrupted run into its list. Without that
/// APT refuses to work. No package changes.
pub const FOLDED: &str = r#"dpkg --set-selections < /dev/null && exec "$@""#;

/// The same, and then lets dpkg do what APT does not count: waiting triggers. APT calls every
/// package wanted that it was asked for by name, so those that were not get their mark back.
pub const FINISHED: &str = r#"dependencies=$1; shift
dpkg --set-selections < /dev/null && "$@" &&
    dpkg --force-confdef --force-confold --configure --pending &&
    { test -z "$dependencies" || apt-mark auto $dependencies > /dev/null; }"#;

/// The package lists, and what keeps Scud from using them.
pub struct Lists<'l> {
    pub index: &'l Index,
    pub problems: Vec<Blocker>,
}

/// What to ask APT for, from a plan that it has answered.
pub fn request(actions: &[Action]) -> Vec<String> {
    let files = actions.iter().filter(|action| action.artifact.is_some());
    let names = files.filter_map(|action| {
        let version = action.after_version_raw.as_ref()?;
        Some(format!("{}={version}", action.name))
    });
    let fixed = ["install", "--reinstall"].map(str::to_owned);
    fixed.into_iter().chain(names).collect()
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
    if incomplete.is_empty() {
        proposal.nothing_to_do = true;
        return Ok(());
    }
    // The latest operation counts.
    let planned: BTreeMap<_, _> = open
        .iter()
        .flat_map(|receipt| &receipt.plan.proposal.actions)
        .filter(|action| action.after_version_raw.is_some())
        .map(|action| (action.name.as_str(), action))
        .collect();
    let half = |one: &&&InstalledPackage| one.incomplete.as_deref() == Some("half-installed");
    let mut names: BTreeSet<_> = incomplete
        .iter()
        .filter(half)
        .map(|one| one.name.clone())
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
        planned.contains_key(name) || incomplete.iter().any(|package| package.name == name)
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
