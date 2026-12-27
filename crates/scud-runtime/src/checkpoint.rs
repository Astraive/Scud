//! Checkpoints of a root: what the runtime stores of it before its packages change.
//!
//! A checkpoint is taken while nobody uses the root, and only of a root that Scud would accept
//! again as it is. The record knows about it before anything of it exists and calls it finished
//! only when it is on the disk, so whatever an interruption leaves is found and removed.

use std::{
    thread,
    time::{Duration, Instant},
};

use scud_core::{
    Checkpoint, CheckpointId, CheckpointRequester, Digest, EnvironmentError, EnvironmentId,
    InstalledPackage, Recovery, RootGeneration, StoredCheckpoint, TargetIdentity, Timestamp,
    Transition,
};
use scud_store::{EnvironmentRegistry, RootLock, Unused};

use crate::{ApprovedImage, Leftover, Result, Runtime, guest};

/// How long another Scud may take that only has a short look at the root or at its record.
const PATIENCE: Duration = Duration::from_secs(5);

/// A checkpoint that is complete and recorded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Taken {
    pub checkpoint: Checkpoint,
    /// The directories of the root that are not in it.
    pub excluded: Vec<String>,
    pub transitions: Vec<Transition>,
    /// What earlier commands left behind and is still there, and why.
    pub leftovers: Vec<Leftover>,
}

/// The checkpoints of one user in one runtime.
pub struct Checkpoints<'a> {
    pub registry: &'a EnvironmentRegistry,
    pub runtime: &'a dyn Runtime,
}

impl Checkpoints<'_> {
    /// What a checkpoint of the current root would take, and what stands in its way right now.
    pub fn preview(&self, target: &TargetIdentity) -> Result<Recovery> {
        let view = self.registry.read()?.usable(target)?;
        let root = view.environment.root();
        let cost = self.runtime.measure(&root.root)?;
        let mut problems = cost.problems;
        if self.runtime.state(&root.root)? == "running" {
            problems.extend(in_use(&self.runtime.processes(&root.root)?));
        }
        Ok(Recovery::Checkpoint {
            id: None,
            excluded: excluded(root),
            bytes: cost.bytes,
            problems,
        })
    }

    /// Takes one of the current root, if it still has the packages of `expected`.
    pub fn take(
        &self,
        target: &TargetIdentity,
        requested_by: CheckpointRequester,
        expected: Option<&Digest>,
        taken_at: Timestamp,
        progress: &mut dyn FnMut(&str),
    ) -> Result<Taken> {
        let leftovers = self.settle(progress)?;
        // Nobody else changes, replaces or removes the root until this is dropped.
        let lock = self.registry.claim(target)?;
        let id = lock.environment();
        let view = self.registry.read()?.usable(target)?;
        let root = view.environment.root();
        let _unused = self.unused(root, id)?;
        let (inventory, bytes) = self.look(root, id, progress)?;
        if expected.is_some_and(|expected| *expected != Digest::of_inventory(&inventory)) {
            return Err(EnvironmentError::PackagesChanged(id.clone()));
        }
        progress(&format!(
            "Taking a checkpoint of {} MiB of {}",
            mib(bytes),
            root.root
        ));
        let started = Instant::now();
        let registry = self.registry;
        let (checkpoint, begun) =
            registry.begin_checkpoint(&lock, requested_by, taken_at, inventory)?;
        let finished = self
            .runtime
            .store(&root.root, id.as_str(), &checkpoint.image)
            .and_then(|digest| {
                let stored = StoredCheckpoint { digest, bytes };
                registry.finish_checkpoint(&lock, &checkpoint.id, stored)
            });
        match finished {
            Ok(finished) => {
                progress(&format!(
                    "{} is stored, after {:.1} seconds",
                    checkpoint.id,
                    started.elapsed().as_secs_f64()
                ));
                let view = registry.read()?.current(target)?;
                let checkpoint = view.environment.checkpoint(&checkpoint.id).cloned();
                let checkpoint = checkpoint.expect("it was just recorded under this lock");
                Ok(Taken {
                    checkpoint,
                    excluded: excluded(root),
                    transitions: vec![begun, finished],
                    leftovers,
                })
            }
            Err(error) => {
                // The next command tries again: the record still says that the checkpoint is not
                // finished.
                if let Err(left) = self.discard(&lock, &checkpoint) {
                    progress(&format!("{} is still there: {left}", checkpoint.id));
                }
                Err(error)
            }
        }
    }

    /// Waits until nobody uses the root through Scud.
    fn unused(&self, root: &RootGeneration, id: &EnvironmentId) -> Result<Unused> {
        let started = Instant::now();
        loop {
            if let Some(unused) = self.registry.unused(&root.root)? {
                return Ok(unused);
            }
            if started.elapsed() > PATIENCE {
                let programs = self.runtime.processes(&root.root).unwrap_or_default();
                let used = in_use(&programs).unwrap_or_else(|| "it is in use".to_owned());
                return Err(refused(id, used));
            }
            thread::sleep(Duration::from_millis(50));
        }
    }

    /// Looks at the root in the way that a restored one is looked at, and stops it.
    fn look(
        &self,
        root: &RootGeneration,
        id: &EnvironmentId,
        progress: &mut dyn FnMut(&str),
    ) -> Result<(Vec<InstalledPackage>, u64)> {
        let name = &root.root;
        match self.runtime.state(name)?.as_str() {
            "absent" => return Err(EnvironmentError::RootMissing(id.clone())),
            // An earlier command could not stop it, or somebody started it with the runtime.
            "running" => self.is_idle(name, id)?,
            "created" | "stopped" | "exited" => {}
            state => return Err(refused(id, format!("its root is {state}"))),
        }
        let cost = self.runtime.measure(name)?;
        if !cost.problems.is_empty() {
            return Err(refused(id, cost.problems.join("; ")));
        }
        if self.runtime.state(name)? != "running" {
            self.runtime.start(name, &root.shares)?;
        }
        progress("Looking at the root before the checkpoint");
        let seen = guest::observe(self.runtime, name, &expected_of(root));
        // Whoever came in with the runtime itself keeps the root.
        self.is_idle(name, id)?;
        self.runtime.stop(name)?;
        let (_, inventory) = seen.map_err(|error| match error {
            EnvironmentError::GuestMismatch(problems) => refused(
                id,
                format!(
                    "it could not be used again as it is: {}",
                    problems.join("; ")
                ),
            ),
            error => error,
        })?;
        Ok((inventory, cost.bytes))
    }

    fn is_idle(&self, root: &str, id: &EnvironmentId) -> Result<()> {
        match in_use(&self.runtime.processes(root)?) {
            None => Ok(()),
            Some(used) => Err(refused(id, used)),
        }
    }

    /// Removes one checkpoint. A root that was made from it needs it.
    pub fn remove(&self, target: &TargetIdentity, id: &CheckpointId) -> Result<Transition> {
        let started = Instant::now();
        let lock = loop {
            match self.registry.claim(target) {
                Err(EnvironmentError::Busy(_)) if started.elapsed() < PATIENCE => {
                    thread::sleep(Duration::from_millis(50));
                }
                claimed => break claimed?,
            }
        };
        let view = self.registry.read()?.current(target)?;
        let checkpoint = view.environment.checkpoint(id);
        let checkpoint = checkpoint.ok_or_else(|| EnvironmentError::CheckpointGone(id.clone()))?;
        for root in &view.environment.generations {
            let is_made_from_it = root.state.has_root() && root.restored_from.as_ref() == Some(id);
            // One that the runtime has lost needs nothing any more.
            if is_made_from_it && self.runtime.state(&root.root)? != "absent" {
                return Err(EnvironmentError::CheckpointInUse {
                    id: id.clone(),
                    generation: root.generation,
                });
            }
        }
        self.discard(&lock, checkpoint)
    }

    /// Removes the older checkpoints that updates took by themselves. Those that a root still
    /// needs stay. The answer has the ones that could not be removed, and why.
    pub fn keep_newest(
        &self,
        target: &TargetIdentity,
        newest: &CheckpointId,
    ) -> Result<Vec<(CheckpointId, EnvironmentError)>> {
        let view = self.registry.read()?.current(target)?;
        let checkpoints = view.environment.checkpoints.iter();
        let older = checkpoints
            .filter(|one| one.requested_by == CheckpointRequester::Update && one.id != *newest);
        let mut left = Vec::new();
        for checkpoint in older {
            match self.remove(target, &checkpoint.id) {
                Ok(_) | Err(EnvironmentError::CheckpointInUse { .. }) => {}
                Err(error) => left.push((checkpoint.id.clone(), error)),
            }
        }
        Ok(left)
    }

    /// Removes what is left of checkpoints whose command was killed. The environments themselves
    /// were not changed by them.
    pub fn settle(&self, progress: &mut dyn FnMut(&str)) -> Result<Vec<Leftover>> {
        let mut leftovers = Vec::new();
        for (lock, checkpoint) in self.registry.unfinished_checkpoints()? {
            let id = lock.environment();
            progress(&format!("Removing the unfinished checkpoint of {id}"));
            if let Err(error) = self.discard(&lock, &checkpoint) {
                leftovers.push(Leftover {
                    environment: id.clone(),
                    reason: error.to_string(),
                });
            }
        }
        Ok(leftovers)
    }

    fn discard(&self, lock: &RootLock, checkpoint: &Checkpoint) -> Result<Transition> {
        let id = lock.environment();
        if checkpoint.stored.is_none() {
            // The runtime can go on with it after its Scud was killed. It answers this only when
            // it is done with the root.
            let snapshot = self.registry.read()?;
            let root = snapshot
                .environment(id)?
                .generation(checkpoint.generation)
                .ok_or_else(|| EnvironmentError::Unknown(id.to_string()))?;
            self.runtime.state(&root.root)?;
        }
        self.runtime.remove_image(&checkpoint.image, id.as_str())?;
        self.registry.drop_checkpoint(lock, &checkpoint.id)
    }
}

/// The directories of a root that no checkpoint has.
fn excluded(root: &RootGeneration) -> Vec<String> {
    let shared = root.shares.iter().map(|share| share.target.clone());
    ["/home".to_owned()].into_iter().chain(shared).collect()
}

/// What has to be found in a root that is made again from what is there now. That is what its own
/// record says, not what an image would be approved with today.
pub(crate) fn expected_of(root: &RootGeneration) -> ApprovedImage {
    let guest = root.guest.as_ref();
    ApprovedImage {
        distribution: root.distribution.clone(),
        release: root.release.clone(),
        arch: root.arch.clone(),
        image: root.image.clone(),
        package_arch: guest.map_or_else(|| root.arch.clone(), |guest| guest.package_arch.clone()),
        download_bytes: None,
        repositories: root.repositories.clone(),
    }
}

/// Why a root with these programs cannot be stored.
fn in_use(programs: &[String]) -> Option<String> {
    (!programs.is_empty()).then(|| {
        format!(
            "programs run in it, which have to end first: {}",
            programs.join(", ")
        )
    })
}

fn refused(environment: &EnvironmentId, reason: String) -> EnvironmentError {
    EnvironmentError::CheckpointRefused {
        environment: environment.clone(),
        reason,
    }
}

/// Rounded up, so that something is never nothing.
fn mib(bytes: u64) -> u64 {
    bytes.div_ceil(1 << 20)
}
