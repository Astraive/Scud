use std::{
    fs::{self, DirBuilder, File, TryLockError},
    io::ErrorKind,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

use rustix::rand::{GetRandomFlags, getrandom};
use scud_core::{
    BackendId, BaseImage, Checkpoint, CheckpointId, CheckpointRequester, Environment,
    EnvironmentError, EnvironmentId, EnvironmentName, EnvironmentState, Generation, GuestIdentity,
    InstalledPackage, Owner, Repository, RequestId, RootGeneration, Share, SourceId,
    StoredCheckpoint, TargetIdentity, Timestamp, Transition,
};
use serde::Deserialize;

use super::{Snapshot, snapshot::FORMAT};
use crate::store::{backup_path, replace};

const ID_PREFIX: &str = "env-";

/// The environments of one owner.
pub struct EnvironmentRegistry {
    directory: PathBuf,
    owner: Owner,
    written_by: String,
}

/// Everything that is fixed about a root before it is built.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewRoot {
    pub request_id: RequestId,
    pub created_at: Timestamp,
    pub distribution: SourceId,
    pub release: String,
    pub arch: String,
    pub image: BaseImage,
    pub restored_from: Option<CheckpointId>,
    pub repositories: Vec<Repository>,
    pub backend: BackendId,
    pub backend_version: String,
    pub shares: Vec<Share>,
}

/// Where a new root belongs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    /// It is the first generation of a new environment with this name.
    New(EnvironmentName),
    /// It is to replace the current generation of this environment.
    Successor(TargetIdentity),
}

/// The right to work on one environment, until it is dropped. A crash drops it too.
#[derive(Debug)]
pub struct RootLock {
    environment: EnvironmentId,
    generation: Generation,
    _file: File,
}

impl RootLock {
    pub fn environment(&self) -> &EnvironmentId {
        &self.environment
    }

    pub fn generation(&self) -> Generation {
        self.generation
    }
}

/// The use of one root, until it is dropped. A crash drops it too. Several users can share a root.
#[derive(Debug)]
pub struct Lease(File);

/// The proof that nobody uses a root through Scud. Whoever wants to use it waits until this is
/// dropped.
#[derive(Debug)]
pub struct Unused {
    _file: File,
}

impl Lease {
    /// Gives the use up. `None` when somebody else still has one.
    pub fn into_unused(self) -> Option<Unused> {
        self.0.unlock().ok()?;
        self.0.try_lock().ok()?;
        Some(Unused { _file: self.0 })
    }
}

pub enum Allocation {
    /// A root that nobody can use yet, and the right to build it.
    New(RootLock, Transition),
    /// The same request was made before.
    Existing(EnvironmentId, Generation),
}

/// Everything that building one root may leave behind in the runtime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Staging {
    pub environment: EnvironmentId,
    pub generation: Generation,
    pub state: EnvironmentState,
    pub root: String,
    /// The environment's data volumes, but only while it never had a usable root. Nobody can have
    /// put anything there.
    pub unused_volumes: Vec<String>,
}

impl EnvironmentRegistry {
    /// Creates nothing. `written_by` names the Scud version and revision in what it writes.
    pub fn new(directory: impl Into<PathBuf>, owner: Owner, written_by: impl Into<String>) -> Self {
        Self {
            directory: directory.into(),
            owner,
            written_by: written_by.into(),
        }
    }

    pub fn read(&self) -> Result<Snapshot, EnvironmentError> {
        #[derive(Deserialize)]
        struct Version {
            format: u32,
        }
        let path = self.path();
        let unusable =
            |reason: String| EnvironmentError::Record(format!("{}: {reason}", path.display()));
        let contents = match fs::read(&path) {
            Ok(contents) => contents,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                return Ok(Snapshot::empty(self.owner));
            }
            Err(error) => return Err(unusable(error.to_string())),
        };
        let version: Version =
            serde_json::from_slice(&contents).map_err(|error| unusable(error.to_string()))?;
        if version.format == 0 || version.format > FORMAT {
            return Err(unusable(format!(
                "it has format {}; this Scud knows up to {FORMAT}",
                version.format
            )));
        }
        let snapshot: Snapshot =
            serde_json::from_slice(&contents).map_err(|error| unusable(error.to_string()))?;
        if snapshot.owner != self.owner {
            return Err(unusable("it belongs to another owner".to_owned()));
        }
        snapshot.check()?;
        Ok(snapshot)
    }

    /// Records a root that is about to be built, before anything of it exists, so that whatever
    /// happens next can be cleaned up. A request that was made before allocates nothing.
    pub fn allocate(&self, place: &Place, root: NewRoot) -> Result<Allocation, EnvironmentError> {
        let digits = random_digits()?;
        let id = match place {
            Place::New(name) => {
                if name.as_str().starts_with(ID_PREFIX) || name.as_str() == "native" {
                    return Err(EnvironmentError::ReservedName(name.clone()));
                }
                format!("{ID_PREFIX}{digits}")
                    .parse()
                    .expect("an ID of allowed characters")
            }
            Place::Successor(target) => target.environment_id.clone(),
        };
        if let Some(existing) = previous(&self.read()?, place, &root)? {
            return Ok(existing);
        }
        let file = self.lock_file(&id)?;
        take(&file, &id)?;
        let mut existing = None;
        let made = self.write(|registry| {
            // Another process may have carried out the same request since.
            existing = previous(registry, place, &root)?;
            if existing.is_some() {
                return Ok(None);
            }
            // So may one that shares something else.
            let taken = registry.shares();
            for share in &root.shares {
                let apart = share.apart(taken.iter());
                apart.map_err(|problem| EnvironmentError::ShareRefused(vec![problem]))?;
            }
            let generation = match place {
                Place::New(name) => {
                    if let Some(taken) = registry.names.get(name) {
                        // Only a root that never was usable gives its name up by itself.
                        if registry.environment(taken)?.state() != EnvironmentState::Failed {
                            return Err(EnvironmentError::NameTaken {
                                name: name.clone(),
                                environment: taken.clone(),
                            });
                        }
                    }
                    registry.names.insert(name.clone(), id.clone());
                    registry.environments.push(Environment {
                        environment_id: id.clone(),
                        owner: self.owner,
                        current: None,
                        data_volumes: vec![format!("scud-{digits}-home")],
                        generations: Vec::new(),
                        checkpoints: Vec::new(),
                    });
                    Generation(1)
                }
                Place::Successor(target) => {
                    let view = registry.current(target)?;
                    if !view.state.may_become(EnvironmentState::Superseded) {
                        return Err(EnvironmentError::NotReady {
                            environment: id.clone(),
                            state: view.state,
                        });
                    }
                    Generation(view.environment.generations.len() as u64 + 1)
                }
            };
            let own = id.as_str().trim_start_matches(ID_PREFIX);
            let name = format!("scud-{own}-g{}", generation.0);
            entry(registry, &id)?.generations.push(RootGeneration {
                generation,
                state: EnvironmentState::Provisioning,
                request_id: root.request_id.clone(),
                created_at: root.created_at.clone(),
                distribution: root.distribution.clone(),
                release: root.release.clone(),
                arch: root.arch.clone(),
                image: root.image.clone(),
                restored_from: root.restored_from.clone(),
                repositories: root.repositories.clone(),
                backend: root.backend.clone(),
                backend_version: root.backend_version.clone(),
                root: name,
                guest: None,
                shares: root.shares.clone(),
                starting_inventory: None,
                failure: None,
            });
            Ok(Some((id.clone(), generation)))
        })?;
        match (made, existing) {
            (Some(transition), _) => Ok(Allocation::New(
                RootLock {
                    environment: id,
                    generation: transition.generation,
                    _file: file,
                },
                transition,
            )),
            (None, Some(existing)) => Ok(existing),
            (None, None) => unreachable!("a request is carried out or was before"),
        }
    }

    /// Makes a root that was looked at from inside the current one. Its name, the guest's identity
    /// and the packages it starts with become visible in one step.
    pub fn promote(
        &self,
        lock: &RootLock,
        guest: GuestIdentity,
        mut inventory: Vec<InstalledPackage>,
    ) -> Result<Transition, EnvironmentError> {
        inventory.sort();
        self.change(lock, |environment, generation| {
            if let Some(before) = environment.current {
                step(environment, before, EnvironmentState::Superseded)?;
            }
            step(environment, generation, EnvironmentState::Ready)?;
            environment.current = Some(generation);
            let root = root(environment, generation)?;
            root.guest = Some(guest);
            root.starting_inventory = Some(inventory);
            Ok(())
        })
    }

    /// What has to be removed when the root under construction is given up.
    pub fn staging(&self, lock: &RootLock) -> Result<Staging, EnvironmentError> {
        let snapshot = self.read()?;
        let environment = snapshot.environment(&lock.environment)?;
        let never_usable = environment.generations.iter().all(|root| {
            matches!(
                root.state,
                EnvironmentState::Provisioning | EnvironmentState::Failed
            )
        });
        let root = environment
            .generation(lock.generation)
            .ok_or_else(|| EnvironmentError::Unknown(lock.environment.to_string()))?;
        Ok(Staging {
            environment: lock.environment.clone(),
            generation: lock.generation,
            state: root.state,
            root: root.root.clone(),
            unused_volumes: match never_usable {
                true => environment.data_volumes.clone(),
                false => Vec::new(),
            },
        })
    }

    /// Records that building a root failed, after everything in [`staging`](Self::staging) was
    /// removed. The current generation, if there is one, stays what it was.
    pub fn fail(&self, lock: &RootLock, reason: &str) -> Result<Transition, EnvironmentError> {
        let unused = self.staging(lock)?.unused_volumes;
        self.change(lock, |environment, generation| {
            step(environment, generation, EnvironmentState::Failed)?;
            environment
                .data_volumes
                .retain(|volume| !unused.contains(volume));
            root(environment, generation)?.failure = Some(reason.to_owned());
            Ok(())
        })
    }

    /// Takes the right to work on the environment that `target` names.
    pub fn claim(&self, target: &TargetIdentity) -> Result<RootLock, EnvironmentError> {
        self.read()?.current(target)?;
        let file = self.lock_file(&target.environment_id)?;
        take(&file, &target.environment_id)?;
        // It may have changed before the lock was free.
        let view = self.read()?.current(target)?;
        Ok(RootLock {
            environment: target.environment_id.clone(),
            generation: view.environment.root().generation,
            _file: file,
        })
    }

    /// Starts to use a root. It waits while somebody stops or removes the root, so look at the
    /// record again afterwards.
    pub fn lease(&self, root: &str) -> Result<Lease, EnvironmentError> {
        let file = self.open(&format!("{root}.lease"))?;
        file.lock_shared().map_err(|error| self.unusable(&error))?;
        Ok(Lease(file))
    }

    /// The right to look whether a root runs and to start it, until the file is dropped. The next
    /// one waits, and then finds a root whose start was finished and checked.
    pub fn starting(&self, root: &str) -> Result<File, EnvironmentError> {
        let file = self.open(&format!("{root}.start"))?;
        file.lock().map_err(|error| self.unusable(&error))?;
        Ok(file)
    }

    /// `None` when somebody uses the root through Scud.
    pub fn unused(&self, root: &str) -> Result<Option<Unused>, EnvironmentError> {
        let file = self.open(&format!("{root}.lease"))?;
        match try_lock(&file) {
            Ok(()) => Ok(Some(Unused { _file: file })),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(error)) => Err(self.unusable(&error)),
        }
    }

    /// Moves the claimed root to another state. Becoming ready for the first time and being
    /// replaced are not possible this way, only through [`promote`](Self::promote).
    pub fn advance(
        &self,
        lock: &RootLock,
        next: EnvironmentState,
    ) -> Result<Transition, EnvironmentError> {
        self.change(lock, |environment, generation| {
            let from = root(environment, generation)?.state;
            let to_ready_unseen =
                from == EnvironmentState::Provisioning && next == EnvironmentState::Ready;
            if to_ready_unseen || next == EnvironmentState::Superseded {
                return Err(EnvironmentError::IllegalTransition { from, to: next });
            }
            step(environment, generation, next)
        })
    }

    /// Starts removing every root of the claimed environment. No target leads to it from then on.
    pub fn begin_removal(&self, lock: &RootLock) -> Result<Transition, EnvironmentError> {
        self.change(lock, |environment, _| {
            environment.current = None;
            for root in &mut environment.generations {
                match root.state {
                    // An interrupted removal starts again here.
                    EnvironmentState::Failed
                    | EnvironmentState::Removed
                    | EnvironmentState::Removing => {}
                    from if from.may_become(EnvironmentState::Removing) => {
                        root.state = EnvironmentState::Removing;
                    }
                    state => {
                        return Err(EnvironmentError::NotReady {
                            environment: environment.environment_id.clone(),
                            state,
                        });
                    }
                }
            }
            Ok(())
        })
    }

    /// Records a checkpoint of the claimed root before anything of it exists, so that an
    /// interrupted one can be found and removed.
    pub fn begin_checkpoint(
        &self,
        lock: &RootLock,
        requested_by: CheckpointRequester,
        taken_at: Timestamp,
        mut inventory: Vec<InstalledPackage>,
    ) -> Result<(Checkpoint, Transition), EnvironmentError> {
        inventory.sort();
        let id = format!("cp-{}", random_digits()?);
        let checkpoint = Checkpoint {
            image: format!("localhost/scud-checkpoint:{id}"),
            id: id.parse().expect("an ID of allowed characters"),
            generation: lock.generation,
            taken_at,
            requested_by,
            inventory,
            stored: None,
        };
        let transition = self.change(lock, |environment, _| {
            environment.checkpoints.push(checkpoint.clone());
            Ok(())
        })?;
        Ok((checkpoint, transition))
    }

    /// Records that a checkpoint is complete and on the disk. From now on somebody can go back to
    /// it.
    pub fn finish_checkpoint(
        &self,
        lock: &RootLock,
        id: &CheckpointId,
        stored: StoredCheckpoint,
    ) -> Result<Transition, EnvironmentError> {
        self.change(lock, |environment, _| {
            let mut checkpoints = environment.checkpoints.iter_mut();
            let own = checkpoints.find(|one| one.id == *id);
            own.ok_or_else(|| EnvironmentError::CheckpointGone(id.clone()))?
                .stored = Some(stored);
            Ok(())
        })
    }

    /// Forgets a checkpoint after everything of it was removed.
    pub fn drop_checkpoint(
        &self,
        lock: &RootLock,
        id: &CheckpointId,
    ) -> Result<Transition, EnvironmentError> {
        self.change(lock, |environment, _| {
            environment.checkpoints.retain(|one| one.id != *id);
            Ok(())
        })
    }

    /// Checkpoints that some process was making when it ended. Whoever gets them has to remove
    /// them.
    pub fn unfinished_checkpoints(&self) -> Result<Vec<(RootLock, Checkpoint)>, EnvironmentError> {
        self.abandoned(|environment| {
            let unfinished = environment.checkpoints.iter();
            unfinished
                .filter(|one| one.stored.is_none())
                .map(|one| (one.generation, one.clone()))
                .collect()
        })
    }

    /// Records that every root is gone and frees the name. The record and the persistent data
    /// that it names stay.
    pub fn finish_removal(&self, lock: &RootLock) -> Result<Transition, EnvironmentError> {
        self.write(|registry| {
            let environment = entry(registry, &lock.environment)?;
            environment.checkpoints.clear();
            for root in &mut environment.generations {
                if root.state != EnvironmentState::Failed {
                    root.state = after(root.state, EnvironmentState::Removed)?;
                }
            }
            registry.names.retain(|_, id| *id != lock.environment);
            Ok(Some((lock.environment.clone(), lock.generation)))
        })
        .map(changed)
    }

    /// Gives an environment another name. Its ID and generations stay what they were.
    pub fn rename(
        &self,
        target: &TargetIdentity,
        name: &EnvironmentName,
    ) -> Result<Transition, EnvironmentError> {
        if name.as_str().starts_with(ID_PREFIX) || name.as_str() == "native" {
            return Err(EnvironmentError::ReservedName(name.clone()));
        }
        self.write(|registry| {
            let view = registry.current(target)?;
            let id = view.environment.environment_id.clone();
            if view.state == EnvironmentState::Removed {
                return Err(EnvironmentError::NotReady {
                    environment: id,
                    state: view.state,
                });
            }
            if let Some(taken) = registry.names.get(name).filter(|taken| **taken != id) {
                return Err(EnvironmentError::NameTaken {
                    name: name.clone(),
                    environment: taken.clone(),
                });
            }
            registry.names.retain(|_, named| *named != id);
            registry.names.insert(name.clone(), id.clone());
            Ok(Some((id, view.environment.root().generation)))
        })
        .map(changed)
    }

    /// Roots that some process was building or changing when it ended. Whoever gets them has to
    /// settle them.
    pub fn interrupted(&self) -> Result<Vec<(RootLock, EnvironmentState)>, EnvironmentError> {
        self.abandoned(|environment| {
            let roots = environment.generations.iter();
            roots
                .filter(|root| {
                    matches!(
                        root.state,
                        EnvironmentState::Provisioning | EnvironmentState::Updating
                    )
                })
                .map(|root| (root.generation, root.state))
                .collect()
        })
    }

    /// What `find` finds in environments that no process works on, with the right to do so.
    fn abandoned<T: PartialEq>(
        &self,
        find: impl Fn(&Environment) -> Vec<(Generation, T)>,
    ) -> Result<Vec<(RootLock, T)>, EnvironmentError> {
        let all = |snapshot: Snapshot| -> Vec<_> {
            let environments = snapshot.environments.iter();
            environments
                .flat_map(|one| {
                    let found = find(one).into_iter();
                    found.map(|(generation, found)| (one.environment_id.clone(), generation, found))
                })
                .collect()
        };
        let mut found = Vec::new();
        for abandoned in all(self.read()?) {
            let file = self.lock_file(&abandoned.0)?;
            match file.try_lock() {
                Ok(()) => {}
                // Its process is alive.
                Err(TryLockError::WouldBlock) => continue,
                Err(TryLockError::Error(error)) => return Err(self.unusable(&error)),
            }
            if all(self.read()?).contains(&abandoned) {
                let (environment, generation, what) = abandoned;
                let lock = RootLock {
                    environment,
                    generation,
                    _file: file,
                };
                found.push((lock, what));
            }
        }
        Ok(found)
    }

    /// Waits until nobody works on the environment.
    pub fn wait(&self, id: &EnvironmentId) -> Result<(), EnvironmentError> {
        self.lock_file(id)?
            .lock_shared()
            .map_err(|error| self.unusable(&error))
    }

    fn change(
        &self,
        lock: &RootLock,
        change: impl FnOnce(&mut Environment, Generation) -> Result<(), EnvironmentError>,
    ) -> Result<Transition, EnvironmentError> {
        self.write(|registry| {
            change(entry(registry, &lock.environment)?, lock.generation)?;
            Ok(Some((lock.environment.clone(), lock.generation)))
        })
        .map(changed)
    }

    /// Applies one change to the latest contents and puts them in place in one step. `None` from
    /// `change` writes nothing.
    fn write(
        &self,
        change: impl FnOnce(
            &mut Snapshot,
        ) -> Result<Option<(EnvironmentId, Generation)>, EnvironmentError>,
    ) -> Result<Option<Transition>, EnvironmentError> {
        let lock = self.open("registry.lock")?;
        lock.lock().map_err(|error| self.unusable(&error))?;
        let before = self.read()?;
        let mut after = before.clone();
        let Some((id, generation)) = change(&mut after)? else {
            return Ok(None);
        };
        let path = self.path();
        if before.format != FORMAT {
            // Copying this back undoes the upgrade.
            fs::read(&path)
                .and_then(|old| replace(&backup_path(&path, before.format), &old))
                .map_err(|error| self.unusable(&error))?;
            after.format = FORMAT;
        }
        after.revision += 1;
        after.written_by.clone_from(&self.written_by);
        after.check()?;
        let contents = serde_json::to_vec(&after)
            .map_err(|error| EnvironmentError::Record(error.to_string()))?;
        replace(&path, &contents).map_err(|error| self.unusable(&error))?;
        let old = before.environment(&id).ok();
        let new = after.environment(&id)?;
        Ok(Some(Transition {
            environment_id: id.clone(),
            owner: self.owner,
            generation,
            state_before: old.and_then(|e| e.generation(generation)).map(|r| r.state),
            state_after: new
                .generation(generation)
                .ok_or_else(|| EnvironmentError::Unknown(id.to_string()))?
                .state,
            name_before: before.name_of(&id).cloned(),
            name_after: after.name_of(&id).cloned(),
            current_before: old.and_then(|environment| environment.current),
            current_after: new.current,
            registry_revision_before: before.revision,
            registry_revision_after: after.revision,
        }))
    }

    fn path(&self) -> PathBuf {
        self.directory.join("registry.json")
    }

    fn lock_file(&self, id: &EnvironmentId) -> Result<File, EnvironmentError> {
        self.open(&format!("{id}.lock"))
    }

    fn open(&self, name: &str) -> Result<File, EnvironmentError> {
        let mut builder = DirBuilder::new();
        builder.recursive(true).mode(0o700);
        builder
            .create(&self.directory)
            .and_then(|()| File::create(self.directory.join(name)))
            .map_err(|error| self.unusable(&error))
    }

    fn unusable(&self, error: &std::io::Error) -> EnvironmentError {
        let directory: &Path = &self.directory;
        EnvironmentError::Record(format!("{}: {error}", directory.display()))
    }
}

/// The earlier use of a request ID. Using it for something else is an error.
fn previous(
    registry: &Snapshot,
    place: &Place,
    new: &NewRoot,
) -> Result<Option<Allocation>, EnvironmentError> {
    let mut roots = registry.environments.iter().flat_map(|environment| {
        let roots = environment.generations.iter();
        roots.map(move |root| (environment, root))
    });
    let Some((environment, root)) = roots.find(|(_, root)| root.request_id == new.request_id)
    else {
        return Ok(None);
    };
    let id = &environment.environment_id;
    let same_place = match place {
        Place::New(name) => {
            root.generation == Generation(1) && registry.names.get(name) == Some(id)
        }
        Place::Successor(target) => {
            root.generation != Generation(1) && target.environment_id == *id
        }
    };
    let same_root = (&root.distribution, &root.release, &root.arch)
        == (&new.distribution, &new.release, &new.arch)
        && root.restored_from == new.restored_from;
    if same_place && same_root {
        Ok(Some(Allocation::Existing(id.clone(), root.generation)))
    } else {
        Err(EnvironmentError::RequestConflict {
            request: new.request_id.clone(),
        })
    }
}

fn changed(transition: Option<Transition>) -> Transition {
    transition.expect("this change always writes")
}

/// Tries for a moment. While another program is started, it has the open files of its parent until
/// it runs, and so also a lock that its parent has given back in the meantime.
fn try_lock(file: &File) -> Result<(), TryLockError> {
    let started = Instant::now();
    loop {
        match file.try_lock() {
            Err(TryLockError::WouldBlock) if started.elapsed() < Duration::from_millis(100) => {
                thread::sleep(Duration::from_millis(5));
            }
            done => return done,
        }
    }
}

fn take(file: &File, id: &EnvironmentId) -> Result<(), EnvironmentError> {
    try_lock(file).map_err(|error| match error {
        TryLockError::WouldBlock => EnvironmentError::Busy(id.clone()),
        TryLockError::Error(error) => EnvironmentError::Record(error.to_string()),
    })
}

fn entry<'r>(
    registry: &'r mut Snapshot,
    id: &EnvironmentId,
) -> Result<&'r mut Environment, EnvironmentError> {
    registry
        .environments
        .iter_mut()
        .find(|environment| environment.environment_id == *id)
        .ok_or_else(|| EnvironmentError::Unknown(id.to_string()))
}

fn root(
    environment: &mut Environment,
    generation: Generation,
) -> Result<&mut RootGeneration, EnvironmentError> {
    let id = environment.environment_id.to_string();
    environment
        .generations
        .iter_mut()
        .find(|root| root.generation == generation)
        .ok_or(EnvironmentError::Unknown(id))
}

fn step(
    environment: &mut Environment,
    generation: Generation,
    next: EnvironmentState,
) -> Result<(), EnvironmentError> {
    let root = root(environment, generation)?;
    root.state = after(root.state, next)?;
    Ok(())
}

fn after(
    from: EnvironmentState,
    to: EnvironmentState,
) -> Result<EnvironmentState, EnvironmentError> {
    if from.may_become(to) {
        Ok(to)
    } else {
        Err(EnvironmentError::IllegalTransition { from, to })
    }
}

/// 128 random bits, so that an ID is never given out twice, whoever asks and wherever.
fn random_digits() -> Result<String, EnvironmentError> {
    let mut bytes = [0; 16];
    let filled = getrandom(&mut bytes, GetRandomFlags::empty())
        .map_err(|error| EnvironmentError::Record(error.to_string()))?;
    if filled != bytes.len() {
        return Err(EnvironmentError::Record("no random numbers".to_owned()));
    }
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}
