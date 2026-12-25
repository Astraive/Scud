//! Finishes what an operation left behind, in one transaction of pacman.
//!
//! `pacman -Su` with names installs these packages again and updates everything else that is older
//! than pacman's own lists. So the repair of an update that was cut off is never a partial one, and
//! every script and hook runs again. The lists stay the ones that the update came from.

use std::{collections::BTreeSet, fs, path::Path};

use scud_core::{
    Action, ActionCause, BackendFailure, Blocker, BlockerCode, Effect, Proposal, Receipt,
};

use crate::{
    PacmanBackend,
    change::{blocker, view},
    command::Progress,
    is_held, left_behind,
};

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
        let changed: BTreeSet<_> = open.iter().flat_map(Receipt::packages).collect();
        let offered = self.programs.pacman(["-Slq"])?.complete(progress)?;
        let offered: BTreeSet<_> = offered.lines().collect();
        let names = installed.iter().map(|package| package.name.as_str());
        let (names, lost): (Vec<_>, Vec<_>) = names
            .filter(|name| changed.contains(name))
            .partition(|name| offered.contains(name));
        if !lost.is_empty() {
            proposal.remarks.push(format!(
                "not installed again, because no repository has them: {}",
                lost.join(", ")
            ));
        }
        let view = view(&database, &lists)?;
        let rehearsal = self.rehearse(view.path(), &arguments(&names), progress)?;
        if rehearsal.transcript.has_nothing_to_do() {
            proposal.nothing_to_do = lost.is_empty();
            proposal.blockers.extend(lost.iter().map(|name| {
                let message = format!(
                    "nobody knows whether {name} is complete, and no repository has it. Install \
                     it again from its own source, for example with `pacman -U`"
                );
                blocker(BlockerCode::Incomplete, message)
            }));
            return Ok(proposal);
        }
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
            }
        }
        let foreign = self.foreign_files(&proposal.actions, progress)?;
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
            let in_the_way: Vec<_> = new
                .lines()
                .filter(|path| !path.ends_with('/') && !own.contains(path))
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
