//! Finishes what an operation left behind, in one transaction of pacman.
//!
//! `pacman -Su` with names installs these packages again and updates everything else that is older
//! than pacman's own lists. So the repair of an update that was cut off is never a partial one, and
//! every script and hook runs again. The lists stay the ones that the update came from.
//!
//! pacman deletes the old record of a package before it writes the new one, so a full disk or a
//! kill can lose a package that was installed all the time. Such a one is asked for too, and so is
//! the package that an interrupted installation was for.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    process::Stdio,
};

use scud_core::{
    Action, ActionCause, BackendFailure, Blocker, BlockerCode, Effect, InstallReason, Proposal,
    Receipt, Timestamp,
};

use crate::{
    PacmanBackend,
    change::{blocker, mark, view},
    command::Progress,
    is_held, left_behind,
    log::{Line, lines},
};

/// What some operations left of one package.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Left {
    /// It is installed, and nobody knows whether it is whole.
    Doubtful,
    /// It is not installed, although it was before or was to be, with the reason that it had or
    /// was to get.
    Missing(InstallReason),
    /// It was removed as asked, without a sign that the scripts and hooks of that have finished.
    Removed,
}

/// What pacman has and what it can get.
struct Seen<'s> {
    installed: BTreeSet<&'s str>,
    offered: BTreeSet<&'s str>,
}

/// What `open`, oldest first, left of each package, and which of them did. The last one that says
/// something about it counts.
fn left<'r>(open: &'r [Receipt], seen: &Seen, log: &str) -> BTreeMap<&'r str, (Left, &'r Receipt)> {
    let mut all = BTreeMap::new();
    for receipt in open {
        let again = done_again(log, receipt);
        for name in receipt.packages() {
            match found(receipt, name, seen, &again) {
                Found::Left(left) => drop(all.insert(name, (left, receipt))),
                Found::Settled => drop(all.remove(name)),
                Found::Nothing => {}
            }
        }
    }
    all
}

/// What one operation says about one of its packages.
enum Found {
    Left(Left),
    /// Whatever was left of it before is not any more.
    Settled,
    Nothing,
}

fn found(receipt: &Receipt, name: &str, seen: &Seen, again: &BTreeSet<&str>) -> Found {
    if again.contains(name) {
        return Found::Settled;
    }
    let actions = &receipt.plan.proposal.actions;
    let plan = actions.iter().find(|action| action.name == name);
    let is_installed = seen.installed.contains(name);
    let removal = plan.filter(|action| action.effect == Effect::Remove);
    if let Some(ActionCause::ReplacedBy { name: new }) = removal.map(|action| &action.cause) {
        // pacman may have stopped in the middle of its files. Its successor takes it away, and
        // without one it has to be whole.
        return match is_installed && !seen.offered.contains(new.as_str()) {
            true => Found::Left(Left::Doubtful),
            false => Found::Settled,
        };
    }
    if is_installed {
        return Found::Left(Left::Doubtful);
    }
    let mut changes = receipt.outcome.iter().flat_map(|outcome| &outcome.changes);
    let change = changes.find(|change| {
        let own = change.after.as_ref().or(change.before.as_ref());
        own.is_some_and(|package| package.name == name)
    });
    let was_there = match change {
        Some(change) => change.after.is_some(),
        None => plan.is_some_and(|action| action.before_version_raw.is_some()),
    };
    // Somebody has removed it since the end of the operation.
    if was_there {
        return Found::Settled;
    }
    if removal.is_some() {
        return Found::Left(Left::Removed);
    }
    if let Some(before) = change.and_then(|change| change.before.as_ref()) {
        return Found::Left(Left::Missing(before.reason));
    }
    let Some(plan) = plan else {
        return Found::Nothing;
    };
    let wanted = Found::Left(Left::Missing(plan.reason));
    if [ActionCause::Requested, ActionCause::Repair].contains(&plan.cause) {
        return wanted;
    }
    // pacman removes the old package long before it comes to the new one. Any other new package
    // whose turn had not come belongs to one that has a place here.
    let replaced = ActionCause::ReplacedBy {
        name: name.to_owned(),
    };
    let old = actions.iter().filter(|action| action.cause == replaced);
    let mut old = old.map(|action| action.name.as_str());
    // One that was still there at the look was not lost: somebody has removed it since.
    let is_gone = |old: &str| {
        let changes = receipt.outcome.iter().flat_map(|outcome| &outcome.changes);
        let mut lost = changes.filter(|change| change.after.is_none());
        lost.any(|change| change.before.as_ref().is_some_and(|one| one.name == old))
    };
    let has_lost = |old: &str| match seen.installed.contains(old) {
        _ if again.contains(old) => false,
        true => seen.offered.contains(name),
        false => is_gone(old),
    };
    match old.any(has_lost) {
        true => wanted,
        false => Found::Nothing,
    }
}

/// The packages that the log has in complete transactions after the run of this operation. If the
/// log does not go back that far, what counts is later than the look at its outcome.
fn done_again<'l>(log: &'l str, receipt: &Receipt) -> BTreeSet<&'l str> {
    let mark = mark(receipt.operation_id.as_deref().unwrap_or_default());
    let is_later = |line: &Line| {
        let outcome = receipt.outcome.as_ref();
        let time = Timestamp::with_offset(line.time);
        time.zip(outcome)
            .is_some_and(|(time, outcome)| time > outcome.observed_at)
    };
    let later: Vec<_> = match lines(log).any(|line| line.is_start_of(&mark)) {
        true => lines(log)
            .skip_while(|line| !line.is_start_of(&mark))
            .skip(1)
            .skip_while(|line| !line.is_start())
            .collect(),
        false => lines(log).skip_while(|line| !is_later(line)).collect(),
    };
    let (mut done, mut now) = (BTreeSet::new(), Vec::new());
    for event in later.iter().filter_map(Line::event) {
        let words: Vec<_> = event.splitn(3, ' ').collect();
        match words[..] {
            ["transaction", "started"] => now.clear(),
            ["transaction", "completed"] => done.extend(now.drain(..)),
            [
                "installed" | "reinstalled" | "upgraded" | "downgraded" | "removed",
                name,
                version,
            ] if version.starts_with('(') => now.push(name),
            _ => {}
        }
    }
    done
}

/// The packages that an operation has installed for the first time, and whose `post_install`
/// nobody saw finish. pacman writes a package down right before that script, so whatever it wrote
/// after that is the sign.
fn first_installed<'r>(log: &str, receipt: &'r Receipt) -> Vec<&'r str> {
    let mark = mark(receipt.operation_id.as_deref().unwrap_or_default());
    let own = lines(log)
        .skip_while(|line| !line.is_start_of(&mark))
        .skip(1)
        .take_while(|line| !line.is_start());
    let (mut finished, mut last) = (BTreeSet::new(), None);
    for event in own.filter_map(|line| line.event()) {
        let words: Vec<_> = event.splitn(3, ' ').collect();
        match words[..] {
            ["transaction", "completed"] => finished.extend(last.take()),
            [
                "installed" | "reinstalled" | "upgraded" | "downgraded" | "removed",
                name,
                version,
            ] if version.starts_with('(') => finished.extend(last.replace(name)),
            _ => {}
        }
    }
    let changes = receipt.outcome.iter().flat_map(|outcome| &outcome.changes);
    let new = changes.filter(|change| change.before.is_none());
    let new = new.filter_map(|change| change.after.as_ref());
    new.map(|package| package.name.as_str())
        .filter(|name| !finished.contains(name))
        .collect()
}

/// Why some removals stay open, and what ends that. Asking for the repair while the packages are
/// installed needs nothing but them, even if the log does not go back that far any more.
fn stays_open(removed: &[&str]) -> String {
    let (was, it) = match removed.len() {
        1 => ("was", "it"),
        _ => ("were", "them"),
    };
    let removed = removed.join(", ");
    format!(
        "{removed} {was} removed, and nothing shows that the scripts and hooks of that have \
         finished. A repair can only install packages again. To run them, install {it} once more, \
         with Scud or with pacman, then ask for the repair, and remove {it} after that"
    )
}

/// The packages that pacman was asked for by name.
pub(crate) fn named(actions: &[Action]) -> Vec<&str> {
    let named = actions
        .iter()
        .filter(|action| action.cause == ActionCause::Repair);
    named.map(|action| action.name.as_str()).collect()
}

pub(crate) fn arguments(names: &[&str]) -> Vec<String> {
    let names = names.iter().copied();
    ["-Su", "--"]
        .into_iter()
        .chain(names)
        .map(str::to_owned)
        .collect()
}

impl PacmanBackend {
    pub(crate) fn plan_repair(
        &self,
        open: &[Receipt],
        progress: Progress,
    ) -> Result<Proposal, BackendFailure> {
        let database = self.database(progress)?;
        let (lists, lock) = (database.join("sync"), database.join("db.lck"));
        let is_left = lock.exists() && is_held(&lock) == Some(false);
        let installed = if is_left {
            // Nobody changes them.
            self.installed_packages(&database, progress)?
        } else {
            self.settled_inventory(&database, progress)?
        };
        let mut proposal = self.proposal(&installed, Some(&lists), progress)?;
        if is_left {
            let code = BlockerCode::LockLeftBehind;
            proposal.blockers.push(blocker(code, left_behind(&lock)));
            return Ok(proposal);
        }
        if open.is_empty() {
            proposal.nothing_to_do = true;
            return Ok(proposal);
        }
        // Without it, nothing shows that somebody has finished any of it.
        let log = self.log().unwrap_or_default();
        let offered = self.programs.pacman(["-Slq"])?.complete(progress)?;
        let seen = Seen {
            installed: installed.iter().map(|one| one.name.as_str()).collect(),
            offered: offered.lines().collect(),
        };
        let left = left(open, &seen, &log);
        let (removed, names): (Vec<_>, Vec<_>) = left
            .keys()
            .copied()
            .partition(|name| left[name].0 == Left::Removed);
        let (names, lost): (Vec<_>, Vec<_>) = names
            .into_iter()
            .partition(|name| seen.offered.contains(name));
        let mut blockers: Vec<_> = lost
            .iter()
            .map(|name| {
                let state = match left[name].0 {
                    Left::Missing(_) => format!("{name} is missing"),
                    _ => format!("nobody knows whether {name} is complete"),
                };
                let message = format!(
                    "{state}, and no repository has it. Install it again from its own source, for \
                     example with `pacman -U`, and ask for the repair once more"
                );
                blocker(BlockerCode::Incomplete, message)
            })
            .collect();
        if names.is_empty() {
            if blockers.is_empty() && !removed.is_empty() {
                blockers.push(blocker(BlockerCode::Incomplete, stays_open(&removed)));
            }
            proposal.nothing_to_do = blockers.is_empty();
            proposal.blockers = blockers;
            return Ok(proposal);
        }
        if !removed.is_empty() {
            let ids = removed.iter().map(|name| &left[name].1.operation_id);
            proposal.left_open = ids.flatten().cloned().collect();
            proposal.remarks.push(format!(
                "operation {} stays open: {}",
                proposal.left_open.join(", "),
                stays_open(&removed)
            ));
        }
        let was_to_go = |name: &&str| {
            let mut planned = left[name].1.plan.proposal.actions.iter();
            planned.any(|action| action.name == *name && action.effect == Effect::Remove)
        };
        let still: Vec<_> = names.iter().copied().filter(was_to_go).collect();
        if !still.is_empty() {
            proposal.remarks.push(format!(
                "installed again and not removed: {}. Remove it after the repair",
                still.join(", ")
            ));
        }
        let planned = open
            .iter()
            .flat_map(|receipt| &receipt.plan.proposal.actions);
        for gone in planned {
            let is_gone = !seen.installed.contains(gone.name.as_str());
            if let ActionCause::ReplacedBy { name: new } = &gone.cause
                && is_gone
                && names.contains(&new.as_str())
            {
                proposal.remarks.push(format!(
                    "the scripts and hooks of the removal of {}, in whose place {new} comes, are \
                     not run again",
                    gone.name
                ));
            }
        }
        let new = open
            .iter()
            .flat_map(|receipt| first_installed(&log, receipt));
        let new: BTreeSet<_> = new.filter(|name| names.contains(name)).collect();
        for package in installed
            .iter()
            .filter(|one| new.contains(one.name.as_str()))
        {
            let record = format!("local/{}-{}/install", package.name, package.version_raw);
            let script = fs::read_to_string(database.join(record)).unwrap_or_default();
            if script.contains("post_install") {
                proposal.remarks.push(format!(
                    "`post_install` of {0} may not have finished. pacman runs it only for a \
                     package that is not installed, and `post_upgrade` now. To run it, remove {0} \
                     after the repair and install it once more",
                    package.name
                ));
            }
        }
        let view = view(&database, &lists)?;
        let rehearsal = self.rehearse(view.path(), &arguments(&names), progress)?;
        let messages = rehearsal.transcript.messages().into_iter();
        let is_news = |message: &String| !message.ends_with(" is up to date -- reinstalling");
        proposal.remarks.extend(messages.filter(is_news));
        let selection: Vec<_> = ["-Sup", "--"].into_iter().chain(names.clone()).collect();
        self.select(
            &mut proposal,
            &installed,
            rehearsal,
            (view.path(), &selection),
            None,
            progress,
        )?;
        for action in &mut proposal.actions {
            if action.effect != Effect::Remove && names.contains(&action.name.as_str()) {
                action.cause = ActionCause::Repair;
                if let Some((Left::Missing(reason), _)) = left.get(action.name.as_str()) {
                    action.reason = *reason;
                }
            }
        }
        let foreign = self.foreign_files(&proposal.actions, progress)?;
        proposal.blockers.extend(blockers);
        proposal.blockers.extend(foreign);
        self.settled(&database, &proposal.inputs, Some(&lists), progress)?;
        Ok(proposal)
    }

    /// Files that no package owns, in the places of new ones. pacman looks for them too, but only
    /// after it was told to go on. What is not downloaded yet is left to it.
    fn foreign_files(
        &self,
        actions: &[Action],
        progress: Progress,
    ) -> Result<Vec<Blocker>, BackendFailure> {
        let mut found = Vec::new();
        for action in actions {
            let artifact = match &action.artifact {
                Some(artifact) if action.effect != Effect::Reinstall => artifact,
                _ => continue,
            };
            let Some(file) = self.cached(&artifact.file_name, progress)? else {
                continue;
            };
            let listed = |question: &str, name: &str| {
                self.programs
                    .pacman([question, "--", name])?
                    .complete(&mut |_| {})
            };
            // One that is damaged is downloaded again later.
            let Ok(new) = listed("-Qlpq", &file.to_string_lossy()) else {
                continue;
            };
            let own = match &action.before_version_raw {
                Some(_) => listed("-Qlq", &action.name)?,
                None => String::new(),
            };
            let own: BTreeSet<_> = own.lines().collect();
            let configuration = self.configuration_of(&file);
            let in_the_way: Vec<_> = new
                .lines()
                .filter(|path| !path.ends_with('/') && !own.contains(path))
                .filter(|path| !configuration.contains(*path))
                .filter(|path| fs::symlink_metadata(Path::new(path)).is_ok())
                .collect();
            if in_the_way.is_empty() {
                continue;
            }
            let question = ["-Qqo", "--"].into_iter().chain(in_the_way);
            let reply = self.programs.pacman(question)?;
            found.extend(reply.errors("error: No package owns ").into_iter().map(|path| {
                let message = format!(
                    "{path} belongs to no package, and {} would bring that file. Scud overwrites \
                     nothing: look at it, move it away, and ask for a new plan",
                    action.name
                );
                blocker(BlockerCode::Conflict, message)
            }));
        }
        Ok(found)
    }

    /// The files that a package marks as configuration. pacman keeps one that is there already, and
    /// puts its own beside it.
    fn configuration_of(&self, file: &Path) -> BTreeSet<String> {
        let mut command = self.programs.command("bsdtar");
        command.args(["-xOf"]).arg(file).arg(".PKGINFO");
        // Without an answer such a file is in the way, which is never wrong for long: the message
        // says what to do.
        let printed = command
            .stdin(Stdio::null())
            .output()
            .map_or(Vec::new(), |done| done.stdout);
        let printed = String::from_utf8_lossy(&printed);
        let paths = printed
            .lines()
            .filter_map(|line| line.strip_prefix("backup = "));
        paths.map(|path| format!("/{path}")).collect()
    }

    /// pacman calls every package wanted that it was asked for by name and that was not installed.
    /// This gives the others their reason back, and names those that it could not change.
    pub(crate) fn restore_reasons(
        &self,
        actions: &[Action],
        progress: Progress,
    ) -> Result<Vec<String>, BackendFailure> {
        let names: Vec<_> = actions
            .iter()
            .filter(|action| {
                action.cause == ActionCause::Repair
                    && action.effect == Effect::Install
                    && action.reason == InstallReason::Dependency
            })
            .map(|action| action.name.as_str())
            .collect();
        if names.is_empty() {
            return Ok(Vec::new());
        }
        let options = ["-D", "--asdeps", "--"].into_iter();
        let done = self.programs.pacman(options.chain(names.clone()))?;
        Ok(match done.complete(progress) {
            Ok(_) => Vec::new(),
            Err(_) => vec![format!("marking as dependencies: {}", names.join(", "))],
        })
    }

    /// What pacman itself misses of the packages that it has just installed again.
    pub(crate) fn missing_files(&self, actions: &[Action]) -> Result<Vec<String>, BackendFailure> {
        let names = actions.iter().filter(|action| action.artifact.is_some());
        let names = names.map(|action| action.name.as_str());
        let reply = self
            .programs
            .pacman(["-Qkq", "--"].into_iter().chain(names))?;
        let lines = reply.text.lines();
        Ok(lines
            .map(|line| format!("this file is missing: {line}"))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    #[test]
    fn a_script_of_a_new_package_has_finished_if_pacman_went_on() {
        let text = include_str!("../../synthetic/tests/results/install-receipt.json");
        let mut result: Value = serde_json::from_str(text).unwrap();
        let mut receipt = result["payload"]["receipt"].take();
        receipt["operationId"] = json!("7");
        let package = |name: &str| json!({ "name": name, "arch": "x86_64", "versionRaw": "1-1", "reason": "explicit" });
        receipt["outcome"]["changes"] = json!([
            { "before": null, "after": package("dep") },
            { "before": null, "after": package("app") },
            { "before": package("old"), "after": package("old") },
        ]);
        let receipt: Receipt = serde_json::from_value(receipt).unwrap();
        let line =
            |source: &str, text: &str| format!("[2026-12-22T14:07:00+0100] [{source}] {text}\n");
        let start = line("PACMAN", &format!("Running 'pacman -S {}'", mark("7")));
        let [dep, app] =
            ["dep", "app"].map(|name| line("ALPM", &format!("installed {name} (1-1)")));
        let said = line("ALPM-SCRIPTLET", "transaction completed");
        let end = line("ALPM", "transaction completed");
        let next = line("PACMAN", "Running 'pacman -S other'") + &end;
        for (log, expected) in [
            // The log does not go back that far.
            (next.clone(), &["dep", "app"][..]),
            ([&*start, &dep, &said, &next].concat(), &["dep", "app"]),
            ([&*start, &dep, &app, &said].concat(), &["app"]),
            ([&*start, &dep, &app, &end].concat(), &[]),
        ] {
            assert_eq!(first_installed(&log, &receipt), expected, "{log}");
        }
    }
}
