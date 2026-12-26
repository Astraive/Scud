use rustix::rand::{GetRandomFlags, getrandom};
use scud_core::{
    Checkpoint, CheckpointId, ContainerCycle, EnvironmentError, EnvironmentId, EnvironmentState,
    EnvironmentView, IdMapping, ObservedRoot, RequestId, Retirement, RootGeneration, RootState,
    Share, SourceId, TargetIdentity, Timestamp, Transition,
};
use scud_store::{Allocation, EnvironmentRegistry, NewRoot, Place, RootLock, Snapshot};

use crate::{
    ApprovedImage, ApprovedImages, Checkpoints, Container, Result, RootImage, Runtime,
    checkpoint::expected_of, guest,
};

/// The environments of one user in one runtime.
pub struct Environments<'a> {
    pub registry: &'a EnvironmentRegistry,
    pub runtime: &'a dyn Runtime,
    pub images: &'a ApprovedImages,
    pub now: &'a dyn Fn() -> Timestamp,
}

/// A root that somebody asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Order {
    pub request_id: RequestId,
    pub place: Place,
    pub distribution: SourceId,
    pub release: String,
    pub arch: String,
    pub shares: Vec<Share>,
    /// Starts from this checkpoint of the environment instead of the approved image.
    pub restore: Option<CheckpointId>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Built {
    pub environment: EnvironmentView,
    /// Empty when an earlier command had already carried out the same request.
    pub transitions: Vec<Transition>,
    /// What an earlier command left behind in other environments and is still there, and why.
    pub leftovers: Vec<Leftover>,
}

/// An unfinished root or checkpoint that could not be removed. The next command tries again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Leftover {
    pub environment: EnvironmentId,
    pub reason: String,
}

/// What an environment lost when it was removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Removed {
    pub environment: EnvironmentView,
    pub transitions: Vec<Transition>,
    pub retirement: Retirement,
    pub leftovers: Vec<Leftover>,
}

impl Environments<'_> {
    /// Builds a root and makes it the current one of its environment.
    ///
    /// The image has to be approved before anything else is asked, also when it already lies in
    /// the runtime's storage. Whatever fails, nobody ever sees an unfinished root, and what was
    /// built of it is removed.
    pub fn build(&self, order: &Order, progress: &mut dyn FnMut(&str)) -> Result<Built> {
        // Also what a checkpoint has inside is only used as long as its release is approved.
        let mut approved = self
            .images
            .select(&order.distribution, &order.release, &order.arch)?;
        let own = match &order.place {
            Place::New(name) => {
                let views = self.registry.read()?.views();
                let mut views = views.into_iter();
                views
                    .find(|view| view.name.as_ref() == Some(name))
                    .map(|view| view.environment.environment_id)
            }
            Place::Successor(target) => Some(target.environment_id.clone()),
        };
        let leftovers = self.settle(own.as_ref(), progress)?;
        let report = self.runtime.probe();
        let Some(version) = report.version.clone().filter(|_| report.is_ready()) else {
            return Err(EnvironmentError::RuntimeNotReady(Box::new(report)));
        };
        let checkpoint = match (&order.restore, &order.place) {
            (Some(checkpoint), Place::Successor(target)) => {
                let checkpoint = self.restorable(&target.environment_id, checkpoint)?;
                approved = checkpoint.0;
                Some(checkpoint.1)
            }
            _ => None,
        };
        let root = NewRoot {
            request_id: order.request_id.clone(),
            created_at: (self.now)(),
            distribution: approved.distribution.clone(),
            release: approved.release.clone(),
            arch: approved.arch.clone(),
            image: approved.image.clone(),
            restored_from: order.restore.clone(),
            repositories: approved.repositories.clone(),
            backend: self.runtime.backend(),
            backend_version: version,
            shares: order.shares.clone(),
        };
        let (lock, allocated) = match self.registry.allocate(&order.place, root)? {
            Allocation::New(lock, transition) => (lock, transition),
            Allocation::Existing(id, _) => {
                return self.earlier(&id, &order.request_id, leftovers);
            }
        };
        match self.fill(&lock, &approved, checkpoint.as_ref(), progress) {
            Ok(promoted) => Ok(Built {
                environment: self.view(lock.environment())?,
                transitions: vec![allocated, promoted],
                leftovers,
            }),
            Err(error) => {
                progress("Building the root failed. Removing what there is of it.");
                // If that fails too, the next command tries again: the record still says that
                // the root is under construction.
                self.discard(&lock, &error.to_string())?;
                Err(error)
            }
        }
    }

    fn fill(
        &self,
        lock: &RootLock,
        approved: &ApprovedImage,
        checkpoint: Option<&Checkpoint>,
        progress: &mut dyn FnMut(&str),
    ) -> Result<Transition> {
        let view = self.view(lock.environment())?;
        let environment = &view.environment;
        let root = environment
            .generation(lock.generation())
            .ok_or_else(|| EnvironmentError::Unknown(environment.environment_id.to_string()))?;
        let stored = checkpoint.and_then(|checkpoint| checkpoint.stored.as_ref());
        let image = match stored {
            Some(stored) => RootImage::Checkpoint(&stored.digest),
            None => {
                self.runtime.acquire(&approved.image, progress)?;
                RootImage::Approved(&approved.image)
            }
        };
        progress("Building the root");
        self.runtime.create(&Container {
            name: &root.root,
            owner: environment.environment_id.as_str(),
            image,
            home: environment.data_volumes.first().map(String::as_str),
            shares: &root.shares,
        })?;
        self.runtime.start(&root.root, &root.shares)?;
        progress("Looking at it from inside");
        let (guest, mut inventory) = guest::observe(self.runtime, &root.root, approved)?;
        self.runtime.stop(&root.root)?;
        inventory.sort();
        if checkpoint.is_some_and(|checkpoint| checkpoint.inventory != inventory) {
            let problem = "its packages are not the ones that the checkpoint was recorded with";
            return Err(EnvironmentError::GuestMismatch(vec![problem.to_owned()]));
        }
        self.registry.promote(lock, guest, inventory)
    }

    /// A checkpoint that somebody can go back to, and what has to be found in the new root.
    pub fn restorable(
        &self,
        environment: &EnvironmentId,
        id: &CheckpointId,
    ) -> Result<(ApprovedImage, Checkpoint)> {
        let view = self.view(environment)?;
        let checkpoint = view.environment.checkpoint(id);
        let checkpoint = checkpoint.ok_or_else(|| EnvironmentError::CheckpointGone(id.clone()))?;
        let Some(stored) = &checkpoint.stored else {
            return Err(EnvironmentError::CheckpointUnfinished(id.clone()));
        };
        if !self.runtime.holds(&stored.digest, environment.as_str())? {
            return Err(EnvironmentError::CheckpointMissing(id.clone()));
        }
        let root = view.environment.generation(checkpoint.generation);
        let root = root.ok_or_else(|| EnvironmentError::Unknown(environment.to_string()))?;
        Ok((expected_of(root), checkpoint.clone()))
    }

    /// Removes everything that belongs only to a root under construction and records the failure.
    /// A root that the record already calls ready is somebody's: writing the record can fail after
    /// the new one is in place.
    fn discard(&self, lock: &RootLock, reason: &str) -> Result<()> {
        let staging = self.registry.staging(lock)?;
        if staging.state != EnvironmentState::Provisioning {
            return Ok(());
        }
        let owner = staging.environment.as_str();
        self.runtime.discard(&staging.root, owner)?;
        for volume in &staging.unused_volumes {
            self.runtime.remove_volume(volume, owner)?;
        }
        self.registry.fail(lock, reason).map(drop)
    }

    /// Cleans up after commands that were killed. It never touches a root that somebody works on.
    /// What cannot be cleaned up only stops a command that is about the same environment.
    fn settle(
        &self,
        own: Option<&EnvironmentId>,
        progress: &mut dyn FnMut(&str),
    ) -> Result<Vec<Leftover>> {
        let checkpoints = Checkpoints {
            registry: self.registry,
            runtime: self.runtime,
        };
        let mut leftovers = checkpoints.settle(progress)?;
        for (lock, state) in self.registry.interrupted()? {
            let id = lock.environment();
            let settled = if state == EnvironmentState::Provisioning {
                progress(&format!("Removing the unfinished root of {id}"));
                self.discard(&lock, "the command that built it was interrupted")
            } else {
                progress(&format!("{id} was interrupted while it was changed"));
                let advanced = self.registry.advance(&lock, EnvironmentState::NeedsRepair);
                advanced.map(drop)
            };
            match settled {
                Err(error) if own != Some(id) => leftovers.push(Leftover {
                    environment: id.clone(),
                    reason: error.to_string(),
                }),
                settled => settled?,
            }
        }
        Ok(leftovers)
    }

    /// The result of an earlier command with the same request. If that one still runs, this waits.
    pub fn earlier(
        &self,
        id: &EnvironmentId,
        request: &RequestId,
        leftovers: Vec<Leftover>,
    ) -> Result<Built> {
        self.registry.wait(id)?;
        let view = self.view(id)?;
        let mut roots = view.environment.generations.iter();
        let root = roots.find(|root| root.request_id == *request);
        match root.map(|root| (root.state, &root.failure)) {
            Some((EnvironmentState::Provisioning, _)) => Err(EnvironmentError::Busy(id.clone())),
            Some((EnvironmentState::Failed, failure)) => Err(EnvironmentError::RequestFailed {
                request: request.clone(),
                failure: failure.clone().unwrap_or_default(),
            }),
            _ => Ok(Built {
                environment: view,
                transitions: Vec::new(),
                leftovers,
            }),
        }
    }

    /// Removes every root of an environment. Its persistent data stays, and so does its record.
    pub fn remove(
        &self,
        target: &TargetIdentity,
        progress: &mut dyn FnMut(&str),
    ) -> Result<Removed> {
        let leftovers = self.settle(Some(&target.environment_id), progress)?;
        let lock = self.registry.claim(target)?;
        let id = lock.environment();
        // Somebody may have started one with the runtime itself.
        let in_use = |root: &str| -> Result<bool> {
            let state = self.runtime.state(root)?;
            Ok(!["absent", "created", "stopped", "exited"].contains(&state.as_str()))
        };
        let refused = || EnvironmentError::NotReady {
            environment: id.clone(),
            state: EnvironmentState::Running,
        };
        // Nobody can start to use a root through Scud until all of them are gone.
        let mut unused = Vec::new();
        for root in &self.registry.read()?.retirement(id)?.roots {
            unused.push(self.registry.unused(root)?.ok_or_else(refused)?);
            if in_use(root)? {
                return Err(refused());
            }
        }
        let started = self.registry.begin_removal(&lock)?;
        let retirement = self.registry.read()?.retirement(id)?;
        for root in &retirement.roots {
            progress(&format!("Removing {root}"));
            if let Err(error) = self.runtime.remove(root, id.as_str()) {
                // It was started since. The removal can be finished once it is stopped.
                return Err(match in_use(root) {
                    Ok(true) => refused(),
                    _ => error,
                });
            }
        }
        // The newest first: a later one can have been taken of a root that an older one was made to.
        let snapshot = self.registry.read()?;
        for checkpoint in snapshot.environment(id)?.checkpoints.iter().rev() {
            progress(&format!("Removing the checkpoint {}", checkpoint.id));
            self.runtime.remove_image(&checkpoint.image, id.as_str())?;
        }
        let finished = self.registry.finish_removal(&lock)?;
        Ok(Removed {
            environment: self.view(id)?,
            transitions: vec![started, finished],
            retirement,
            leftovers,
        })
    }

    /// What the runtime says about these roots. It starts none, and a runtime that does not answer
    /// only makes their state unknown.
    pub fn observe<'r>(
        &self,
        roots: impl IntoIterator<Item = (&'r EnvironmentId, &'r RootGeneration)>,
    ) -> Vec<ObservedRoot> {
        roots
            .into_iter()
            .map(|(id, root)| {
                let state = match self.runtime.state(&root.root).as_deref() {
                    Ok("absent") => RootState::Missing,
                    Ok("created" | "stopped" | "exited") => RootState::Stopped,
                    Ok("running") => RootState::Running,
                    Ok("paused") => RootState::Paused,
                    _ => RootState::Unknown,
                };
                ObservedRoot {
                    environment_id: id.clone(),
                    generation: root.generation,
                    root: root.root.clone(),
                    state,
                    processes: match state {
                        RootState::Missing | RootState::Stopped => Some(Vec::new()),
                        RootState::Running => self.runtime.processes(&root.root).ok(),
                        RootState::Paused | RootState::Unknown => None,
                    },
                }
            })
            .collect()
    }

    fn view(&self, id: &EnvironmentId) -> Result<EnvironmentView> {
        let snapshot: Snapshot = self.registry.read()?;
        scud_store::resolve(&[snapshot], id.as_str(), None)
    }
}

/// The owner of the containers that only prove something.
const CYCLE: &str = "cycle";

/// Creates a container from an approved image, looks at it, removes it again and reports what the
/// runtime said at every step. Whatever happens, it tries to leave nothing behind, and it removes
/// what an earlier one left that was killed.
pub fn prove(
    runtime: &dyn Runtime,
    approved: &ApprovedImage,
    progress: &mut dyn FnMut(&str),
) -> Result<ContainerCycle> {
    let name = format!("scud-cycle-{}", random_digits()?);
    for old in runtime.abandoned(CYCLE)? {
        progress(&format!("Removing {old}, which an earlier check left"));
        runtime.discard(&old, CYCLE)?;
    }
    runtime.acquire(&approved.image, progress)?;
    let cycle = (|| {
        let container_id = runtime.create(&Container {
            name: &name,
            owner: CYCLE,
            image: RootImage::Approved(&approved.image),
            home: None,
            shares: &[],
        })?;
        let mut states = vec![runtime.state(&name)?];
        runtime.start(&name, &[])?;
        states.push(runtime.state(&name)?);
        let count = |file| {
            let text = runtime.run(&name, &["/usr/bin/cat", file])?;
            mapped_ids(&text).ok_or_else(|| EnvironmentError::Runtime(format!("{file}: {text}")))
        };
        let mapping = IdMapping {
            uids: count("/proc/self/uid_map")?,
            gids: count("/proc/self/gid_map")?,
        };
        runtime.stop(&name)?;
        states.push(runtime.state(&name)?);
        Ok(ContainerCycle {
            distribution: approved.distribution.clone(),
            release: approved.release.clone(),
            manifest_digest: approved.image.manifest_digest.clone(),
            container: name.clone(),
            container_id,
            mapping,
            states,
        })
    })();
    let removed = runtime.discard(&name, CYCLE);
    let mut cycle = cycle?;
    removed?;
    cycle.states.push(runtime.state(&name)?);
    match cycle.states.last().map(String::as_str) {
        Some("absent") => Ok(cycle),
        _ => Err(EnvironmentError::Runtime(format!("{name} is still there"))),
    }
}

/// Sixteen digits that nobody else has.
pub(crate) fn random_digits() -> Result<String> {
    let mut bytes = [0; 8];
    getrandom(&mut bytes, GetRandomFlags::empty())
        .map_err(|error| EnvironmentError::Runtime(error.to_string()))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// How many IDs a `uid_map` or `gid_map` covers.
pub fn mapped_ids(map: &str) -> Option<u64> {
    let sizes: Option<Vec<u64>> = map
        .lines()
        .map(|line| line.split_whitespace().nth(2)?.parse().ok())
        .collect();
    sizes
        .filter(|sizes| !sizes.is_empty())
        .map(|sizes| sizes.iter().sum())
}
