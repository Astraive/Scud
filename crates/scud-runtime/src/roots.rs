//! What every package adapter needs of the roots that Scud created: finding one, starting it,
//! asking its programs, and recording that its packages change.

use std::{cell::RefCell, collections::BTreeSet, rc::Rc};

use scud_core::{
    BackendFailure, ChangeRequest, CheckpointId, CheckpointRequester, Component, Digest,
    EnvironmentError, EnvironmentRecord, EnvironmentState, EnvironmentView, InstalledPackage, Plan,
    Recovery, RootGeneration, StateCode, TargetIdentity, Timestamp, Userland, UserlandRepository,
};
use scud_store::EnvironmentRegistry;

use crate::{Checkpoints, Finished, PackageManager, Program, Runtime, Session};

pub type Progress<'p> = &'p mut dyn FnMut(&str);
pub(crate) type Result<T> = std::result::Result<T, BackendFailure>;

/// The exit code of Scud's own scripts for "somebody else is changing this".
const BUSY: i32 = 75;

/// How a root that a change left unfinished gets whole again.
const REPAIR: &str =
    "`scud repair --env <environment>` shows how its package manager would finish that.";

pub fn unknown(code: &str) -> BackendFailure {
    BackendFailure::Unknown(StateCode::new(code))
}

pub fn malformed() -> BackendFailure {
    unknown("unexpected-output")
}

/// What an error about the root means for a package command. Its text goes to the user.
fn failure(error: &EnvironmentError, progress: Progress) -> BackendFailure {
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

/// The environments of one owner whose packages one native package manager keeps.
pub struct Roots<'a> {
    runtime: &'a dyn Runtime,
    registry: EnvironmentRegistry,
    manager: PackageManager,
    /// The root that was used last keeps running until this is dropped, because one command asks
    /// it many things.
    session: RefCell<Option<Rc<Session<'a>>>>,
}

/// A change that the native package manager was told to make.
pub struct Changed<'a> {
    pub root: Root<'a>,
    pub done: Finished,
    pub before: Vec<InstalledPackage>,
    pub after: Vec<InstalledPackage>,
}

impl<'a> Roots<'a> {
    pub fn new(
        runtime: &'a dyn Runtime,
        registry: EnvironmentRegistry,
        manager: PackageManager,
    ) -> Self {
        Self {
            runtime,
            registry,
            manager,
            session: RefCell::default(),
        }
    }

    /// The record knows a root by the runtime that holds it, not by its package manager.
    fn of_runtime(&self, target: &TargetIdentity) -> TargetIdentity {
        TargetIdentity {
            backend: self.runtime.backend(),
            ..target.clone()
        }
    }

    fn views(&self, progress: Progress) -> Result<Vec<EnvironmentView>> {
        let snapshot = self.registry.read();
        let views = snapshot.map_err(|error| failure(&error, progress))?.views();
        Ok(views
            .into_iter()
            .filter(|view| self.has_packages(view))
            .collect())
    }

    /// An environment that was removed or never finished has no packages to speak of.
    fn has_packages(&self, view: &EnvironmentView) -> bool {
        let unfinished = [EnvironmentState::Updating, EnvironmentState::NeedsRepair];
        let distribution = &view.environment.root().distribution;
        view.environment.current.is_some()
            && (view.state.is_usable() || unfinished.contains(&view.state))
            && PackageManager::of(distribution) == Some(self.manager)
    }

    pub fn environments(&self) -> Result<Vec<EnvironmentRecord>> {
        let views = self.views(&mut |_| {})?;
        Ok(views
            .into_iter()
            .map(|view| {
                let identity = view.identity();
                EnvironmentRecord {
                    environment_id: identity.environment_id,
                    name: identity.name,
                    owner: identity.owner,
                    generation: identity.generation,
                    sources: BTreeSet::from([view.environment.root().distribution.clone()]),
                    userland: Some(userland(view.environment.root())),
                    state: Some(view.state),
                    shares: view.environment.root().shares.clone(),
                }
            })
            .collect())
    }

    /// Whether asking the environment something would first have to start its root.
    pub fn is_idle(&self, target: &TargetIdentity) -> bool {
        let state = || {
            let view = self.registry.read()?.current(&self.of_runtime(target))?;
            self.runtime.state(&view.environment.root().root)
        };
        state().as_deref() != Ok("running")
    }

    /// Starts the root of an environment. An `unfinished` one can only be looked at.
    pub fn open(
        &self,
        target: &TargetIdentity,
        unfinished: bool,
        progress: Progress,
    ) -> Result<Root<'a>> {
        let target = self.of_runtime(target);
        let open = || {
            let registry = &self.registry;
            let current = || match unfinished {
                true => registry.read()?.current(&target),
                false => registry.read()?.usable(&target),
            };
            let name = current()?.environment.root().root.clone();
            let mut kept = self.session.borrow_mut();
            let session = match kept.as_ref().filter(|session| session.root() == name) {
                Some(session) => session.clone(),
                None => {
                    let open = match unfinished {
                        true => Session::open_unfinished,
                        false => Session::open,
                    };
                    let session = Rc::new(open(registry, self.runtime, &target)?);
                    *kept = Some(session.clone());
                    session
                }
            };
            Ok(Root::new(session, self.runtime, &current()?))
        };
        open().map_err(|error| failure(&error, progress))
    }

    /// Lets go of the root that was used last. It stops if nobody else uses it.
    pub fn leave(&self) {
        self.session.take();
    }

    fn checkpoints(&self) -> Checkpoints<'_> {
        Checkpoints {
            registry: &self.registry,
            runtime: self.runtime,
        }
    }

    /// What a checkpoint of the environment would take and leave out.
    pub fn recovery(&self, target: &TargetIdentity, progress: Progress) -> Result<Recovery> {
        let found = self.checkpoints().preview(&self.of_runtime(target));
        found.map_err(|error| failure(&error, progress))
    }

    /// Stores the environment before an update, if it still has the packages of the plan.
    pub fn checkpoint(
        &self,
        target: &TargetIdentity,
        plan: &Plan,
        taken_at: Timestamp,
        progress: Progress,
    ) -> Result<Recovery> {
        // Nobody may use the root, and that includes this command.
        self.session.replace(None);
        let taken = self.checkpoints().take(
            &self.of_runtime(target),
            CheckpointRequester::Update,
            Some(&plan.proposal.inputs.installed),
            taken_at,
            progress,
        );
        let taken = taken.map_err(|error| match error {
            EnvironmentError::PackagesChanged(_) => {
                BackendFailure::Stale(vec![Component::Installed])
            }
            EnvironmentError::Busy(_)
            | EnvironmentError::StaleGeneration { .. }
            | EnvironmentError::NotReady { .. }
            | EnvironmentError::RootMissing(_) => failure(&error, progress),
            EnvironmentError::CheckpointRefused { reason, .. } => {
                BackendFailure::NoCheckpoint(reason)
            }
            error => BackendFailure::NoCheckpoint(error.to_string()),
        })?;
        for leftover in taken.leftovers {
            progress(&format!(
                "an unfinished checkpoint of {} could not be removed yet: {}",
                leftover.environment, leftover.reason
            ));
        }
        let checkpoint = taken.checkpoint;
        Ok(Recovery::Checkpoint {
            id: Some(checkpoint.id),
            excluded: taken.excluded,
            bytes: checkpoint.stored.map_or(0, |stored| stored.bytes),
            problems: Vec::new(),
        })
    }

    /// Keeps the checkpoint of an update that was made in place of the older ones, and removes that
    /// of any other. The answer says which could not be removed, and why.
    pub fn settle_checkpoint(
        &self,
        target: &TargetIdentity,
        id: &CheckpointId,
        used: bool,
    ) -> Result<Vec<String>> {
        let target = self.of_runtime(target);
        let left = match used {
            true => self.checkpoints().keep_newest(&target, id),
            false => {
                let removed = self.checkpoints().remove(&target, id);
                Ok(removed
                    .err()
                    .map(|error| (id.clone(), error))
                    .into_iter()
                    .collect())
            }
        };
        let left = left.map_err(|_| unknown("environment-record-unusable"))?;
        Ok(left
            .iter()
            .map(|(id, error)| format!("{id}: {error}"))
            .collect())
    }

    /// Lets `run` change the packages of a root, if they still are those of the plan. The record
    /// says that they change from before the start until the root itself was asked how it ended.
    ///
    /// `has_ended` says whether the package manager's last transaction ran to its end, well or
    /// not. Not every one leaves a sign of that in its installed packages.
    pub fn change(
        &self,
        target: &TargetIdentity,
        plan: &Plan,
        progress: Progress,
        inventory: impl Fn(&Root, Progress) -> Result<Vec<InstalledPackage>>,
        has_ended: impl Fn(&Root, Progress) -> Result<bool>,
        run: impl FnOnce(&Root, &[InstalledPackage], Progress) -> Result<Finished>,
    ) -> Result<Changed<'a>> {
        // No other Scud changes, replaces or removes the root until this is dropped.
        let claimed = self.registry.claim(&self.of_runtime(target));
        let lock = claimed.map_err(|error| failure(&error, progress))?;
        // Only a repair may change what an earlier change left unfinished.
        let root = self.open(target, plan.change == ChangeRequest::Repair, progress)?;
        let before = inventory(&root, progress)?;
        if Digest::of_inventory(&before) != plan.proposal.inputs.installed {
            return Err(BackendFailure::Stale(vec![Component::Installed]));
        }
        let advance = |state| {
            let moved = self.registry.advance(&lock, state);
            moved.map_err(|_| unknown("environment-record-unusable"))
        };
        advance(EnvironmentState::Updating)?;
        progress("Changing the packages of the environment");
        let done = run(&root, &before, progress)?;
        // From here on the root itself decides whether it is whole. While the package manager
        // still works, which happens when only the connection to it ended, the record keeps saying
        // `updating`.
        // `Busy` would promise that nothing was changed.
        let not_seen = |_| unknown("result-not-seen");
        let after = inventory(&root, progress).map_err(not_seen)?;
        let has_ended = has_ended(&root, progress).map_err(not_seen)?;
        advance(match has_ended && is_complete(&after) {
            true => EnvironmentState::Ready,
            false => EnvironmentState::NeedsRepair,
        })?;
        Ok(Changed {
            root,
            done,
            before,
            after,
        })
    }

    /// Looks again at the roots that were being changed when their Scud ended, or that were left
    /// incomplete.
    pub fn settle(
        &self,
        progress: Progress,
        inventory: impl Fn(&Root, Progress) -> Result<Vec<InstalledPackage>>,
        has_ended: impl Fn(&Root, Progress) -> Result<bool>,
    ) -> Result<()> {
        let checkpoints = self.checkpoints().settle(progress);
        for leftover in checkpoints.map_err(|error| failure(&error, progress))? {
            progress(&leftover.reason);
        }
        let mut unfinished = Vec::new();
        for view in self.views(progress)? {
            let is_unfinished =
                [EnvironmentState::Updating, EnvironmentState::NeedsRepair].contains(&view.state);
            if is_unfinished {
                match self.registry.claim(&view.identity()) {
                    Ok(lock) => unfinished.push(lock),
                    // Whoever holds it finishes it.
                    Err(EnvironmentError::Busy(_)) if view.state == EnvironmentState::Updating => {}
                    Err(error) => progress(&error.to_string()),
                }
            }
        }
        for lock in unfinished {
            let views = self.views(progress)?;
            let mut views = views.iter();
            let view = views.find(|view| view.environment.environment_id == *lock.environment());
            let Some(view) = view else { continue };
            let root = self.open(&view.identity(), true, progress)?;
            let name = view.name.as_ref().map_or_else(
                || view.environment.environment_id.to_string(),
                ToString::to_string,
            );
            let packages = inventory(&root, progress)?;
            let next = if !has_ended(&root, progress)? {
                progress(&format!(
                    "{name} had a change of its packages that stopped in the middle. {REPAIR}"
                ));
                EnvironmentState::NeedsRepair
            } else if is_complete(&packages) {
                progress(&format!("{name} is complete and can be used again."));
                EnvironmentState::Ready
            } else {
                progress(&format!(
                    "{name} has packages that are only partly installed. {REPAIR}"
                ));
                EnvironmentState::NeedsRepair
            };
            if view.state != next {
                let moved = self.registry.advance(&lock, next);
                moved.map_err(|error| failure(&error, progress))?;
            }
        }
        Ok(())
    }
}

/// What the record says about the root. Nobody has to start it for that.
fn userland(root: &RootGeneration) -> Userland {
    let guest = root.guest.as_ref();
    let keyring = |path: &str| {
        let mut known = guest?.keyrings.iter();
        let found = known.find(|keyring| keyring.path == path)?;
        found.sha256.clone().try_into().ok()
    };
    Userland {
        distribution: root.distribution.to_string(),
        release: root.release.clone(),
        arch: guest.map_or_else(|| root.arch.clone(), |guest| guest.package_arch.clone()),
        repositories: root
            .repositories
            .iter()
            .map(|repository| UserlandRepository {
                suites: repository.suites.clone(),
                components: repository.components.clone(),
                keyring_sha256: keyring(&repository.signed_by),
            })
            .collect(),
    }
}

fn is_complete(packages: &[InstalledPackage]) -> bool {
    packages.iter().all(|package| package.incomplete.is_none())
}

/// A started root, as long as somebody uses it.
pub struct Root<'a> {
    session: Rc<Session<'a>>,
    runtime: &'a dyn Runtime,
    pub record: RootGeneration,
    pub state: EnvironmentState,
}

impl<'a> Root<'a> {
    fn new(session: Rc<Session<'a>>, runtime: &'a dyn Runtime, view: &EnvironmentView) -> Self {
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

    /// What about its repositories and the options of its package manager is not approved.
    pub fn repositories(
        &self,
        progress: Progress,
    ) -> Result<(Vec<scud_core::Repository>, Vec<String>)> {
        let run = |command: &[&str]| self.runtime.run(self.session.root(), command);
        let examined = crate::guest::repositories(&run, &self.record);
        examined.map_err(|error| failure(&error, progress))
    }
}
