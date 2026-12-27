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
    Action, ActionCause, BackendFailure, Blocker, BlockerCode, ChangeRequest, Effect,
    InstallReason, InstalledPackage, Proposal, Receipt,
};

use crate::{
    PacmanBackend,
    change::{blocker, mark, view},
    command::Progress,
    is_held, left_behind,
};

/// What is left of some operations.
#[derive(Debug, Default, PartialEq, Eq)]
struct Left<'r> {
    /// Installed, and nobody knows whether it is whole.
    doubtful: BTreeSet<&'r str>,
    /// Not installed, although it was before or was asked for, with the reason that it had or was
    /// to get.
    missing: BTreeMap<&'r str, InstallReason>,
    /// Removed as planned, without a sign that the scripts and hooks of that have finished.
    removed: BTreeSet<&'r str>,
}

impl<'r> Left<'r> {
    /// `is_done_again` says whether a later transaction was about the package and came to its end.
    fn add(
        &mut self,
        receipt: &'r Receipt,
        installed: &[InstalledPackage],
        is_done_again: impl Fn(&str) -> bool,
    ) {
        let planned = &receipt.plan.proposal.actions;
        for name in receipt.packages() {
            if is_done_again(name) {
                continue;
            }
            let plan = planned.iter().find(|action| action.name == name);
            let is_installed = installed.iter().any(|one| one.name == name);
            match plan.filter(|action| action.effect == Effect::Remove) {
                // Its successor takes it away, and is a part of the plan itself.
                Some(gone) if gone.cause != ActionCause::Requested => {}
                Some(_) if !is_installed => drop(self.removed.insert(name)),
                _ if is_installed => drop(self.doubtful.insert(name)),
                _ => {
                    let changes = receipt.outcome.iter().flat_map(|one| &one.changes);
                    let mut before = changes.filter_map(|change| change.before.as_ref());
                    let before = before.find(|one| one.name == name).map(|one| one.reason);
                    let wanted = plan.filter(|action| {
                        [ActionCause::Requested, ActionCause::Repair].contains(&action.cause)
                    });
                    // A dependency whose turn had not come belongs to one of the others.
                    if let Some(reason) = before.or(wanted.map(|action| action.reason)) {
                        self.missing.insert(name, reason);
                    }
                }
            }
        }
    }
}

/// The packages that the log has in complete transactions after the run of this operation.
fn done_again<'l>(log: &'l str, mark: &str) -> BTreeSet<&'l str> {
    let starts = |line: &&str| line.contains(" [PACMAN] Running '");
    let later = log
        .lines()
        .skip_while(|line| !(starts(line) && line.contains(mark)))
        .skip(1)
        .skip_while(|line| !starts(line));
    let (mut done, mut now) = (BTreeSet::new(), Vec::new());
    for line in later {
        let Some((_, event)) = line.split_once(" [ALPM] ") else {
            continue;
        };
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
        let mut left = Left::default();
        for receipt in open {
            let id = receipt.operation_id.as_deref().unwrap_or_default();
            let again = done_again(&log, &mark(id));
            left.add(receipt, &installed, |name| again.contains(name));
        }
        let offered = self.programs.pacman(["-Slq"])?.complete(progress)?;
        let offered: BTreeSet<_> = offered.lines().collect();
        let names = left.doubtful.iter().chain(left.missing.keys()).copied();
        let (names, lost): (Vec<_>, Vec<_>) = names.partition(|name| offered.contains(name));
        let mut blockers: Vec<_> = lost
            .iter()
            .map(|name| {
                let state = match left.missing.contains_key(name) {
                    true => format!("{name} is missing"),
                    false => format!("nobody knows whether {name} is complete"),
                };
                let message = format!(
                    "{state}, and no repository has it. Install it again from its own source, for \
                     example with `pacman -U`, and ask for the repair once more"
                );
                blocker(BlockerCode::Incomplete, message)
            })
            .collect();
        let removed = left.removed.iter().copied().collect::<Vec<_>>().join(", ");
        if names.is_empty() {
            if blockers.is_empty() && !removed.is_empty() {
                let message = format!(
                    "{removed} was removed, and nothing shows that the scripts and hooks of that \
                     have finished. A repair can only install packages again. To run them, install \
                     and remove it once more, with Scud or with pacman, and ask for the repair then"
                );
                blockers.push(blocker(BlockerCode::Incomplete, message));
            }
            proposal.nothing_to_do = blockers.is_empty();
            proposal.blockers = blockers;
            return Ok(proposal);
        }
        for receipt in open
            .iter()
            .filter(|receipt| receipt.plan.change == ChangeRequest::Remove)
        {
            let is_left = |name: &&str| left.doubtful.contains(name);
            let still: Vec<_> = receipt.packages().into_iter().filter(is_left).collect();
            if !still.is_empty() {
                proposal.remarks.push(format!(
                    "installed again and not removed: {}. Remove it after the repair",
                    still.join(", ")
                ));
            }
            if !removed.is_empty() {
                proposal.remarks.push(format!(
                    "the scripts and hooks of the removal of {removed} are not run again"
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
                if let Some(reason) = left.missing.get(action.name.as_str()) {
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
