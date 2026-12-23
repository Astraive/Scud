use rustix::rand::{GetRandomFlags, getrandom};
use scud_core::{
    ContainerCycle, EnvironmentError, EnvironmentId, EnvironmentState, EnvironmentView, IdMapping,
    RequestId, Retirement, SourceId, TargetIdentity, Timestamp, Transition,
};
use scud_store::{Allocation, EnvironmentRegistry, NewRoot, Place, RootLock, Snapshot};

use crate::{ApprovedImage, ApprovedImages, Container, Result, Runtime, guest};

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
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Built {
    pub environment: EnvironmentView,
    /// Empty when an earlier command had already carried out the same request.
    pub transitions: Vec<Transition>,
}

impl Environments<'_> {
    /// Builds a root and makes it the current one of its environment.
    ///
    /// The image has to be approved before anything else is asked, also when it already lies in
    /// the runtime's storage. Whatever fails, nobody ever sees an unfinished root, and what was
    /// built of it is removed.
    pub fn build(&self, order: &Order, progress: &mut dyn FnMut(&str)) -> Result<Built> {
        let approved = self
            .images
            .select(&order.distribution, &order.release, &order.arch)?;
        self.settle(progress)?;
        let report = self.runtime.probe();
        let Some(version) = report.version.clone().filter(|_| report.is_ready()) else {
            return Err(EnvironmentError::RuntimeNotReady(Box::new(report)));
        };
        let root = NewRoot {
            request_id: order.request_id.clone(),
            created_at: (self.now)(),
            distribution: approved.distribution.clone(),
            release: approved.release.clone(),
            arch: approved.arch.clone(),
            image: approved.image.clone(),
            repositories: approved.repositories.clone(),
            backend: self.runtime.backend(),
            backend_version: version,
        };
        let (lock, allocated) = match self.registry.allocate(&order.place, root)? {
            Allocation::New(lock, transition) => (lock, transition),
            Allocation::Existing(id, _) => return self.earlier(&id, &order.request_id),
        };
        match self.fill(&lock, &approved, progress) {
            Ok(promoted) => Ok(Built {
                environment: self.view(lock.environment())?,
                transitions: vec![allocated, promoted],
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
        progress: &mut dyn FnMut(&str),
    ) -> Result<Transition> {
        let view = self.view(lock.environment())?;
        let environment = &view.environment;
        let root = environment
            .generation(lock.generation())
            .ok_or_else(|| EnvironmentError::Unknown(environment.environment_id.to_string()))?;
        self.runtime.acquire(&approved.image, progress)?;
        progress("Building the root");
        self.runtime.create(&Container {
            name: &root.root,
            owner: environment.environment_id.as_str(),
            image: &approved.image,
            home: environment.data_volumes.first().map(String::as_str),
        })?;
        self.runtime.start(&root.root)?;
        progress("Looking at it from inside");
        let (guest, inventory) = guest::observe(self.runtime, &root.root, approved)?;
        self.runtime.stop(&root.root)?;
        self.registry.promote(lock, guest, inventory)
    }

    /// Removes everything that belongs only to a root under construction and records the failure.
    fn discard(&self, lock: &RootLock, reason: &str) -> Result<Transition> {
        let staging = self.registry.staging(lock)?;
        let owner = staging.environment.as_str();
        self.runtime.remove(&staging.root, owner)?;
        for volume in &staging.unused_volumes {
            self.runtime.remove_volume(volume, owner)?;
        }
        self.registry.fail(lock, reason)
    }

    /// Cleans up after commands that were killed. It never touches a root that somebody works on.
    pub fn settle(&self, progress: &mut dyn FnMut(&str)) -> Result<Vec<Transition>> {
        self.registry
            .interrupted()?
            .into_iter()
            .map(|(lock, state)| {
                let id = lock.environment();
                if state == EnvironmentState::Provisioning {
                    progress(&format!("Removing the unfinished root of {id}"));
                    self.discard(&lock, "the command that built it was interrupted")
                } else {
                    progress(&format!("{id} was interrupted while it was changed"));
                    self.registry.advance(&lock, EnvironmentState::NeedsRepair)
                }
            })
            .collect()
    }

    /// The result of an earlier command with the same request. If that one still runs, this waits.
    fn earlier(&self, id: &EnvironmentId, request: &RequestId) -> Result<Built> {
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
            }),
        }
    }

    /// Removes every root of an environment. Its persistent data stays, and so does its record.
    pub fn remove(
        &self,
        target: &TargetIdentity,
        progress: &mut dyn FnMut(&str),
    ) -> Result<(EnvironmentView, Vec<Transition>, Retirement)> {
        self.settle(progress)?;
        let lock = self.registry.claim(target)?;
        let id = lock.environment();
        for root in &self.registry.read()?.retirement(id)?.roots {
            // Somebody may have started it with the runtime itself.
            if self.runtime.state(root)? == "running" {
                return Err(EnvironmentError::NotReady {
                    environment: id.clone(),
                    state: EnvironmentState::Running,
                });
            }
        }
        let started = self.registry.begin_removal(&lock)?;
        let retirement = self.registry.read()?.retirement(id)?;
        for root in &retirement.roots {
            progress(&format!("Removing {root}"));
            self.runtime.remove(root, id.as_str())?;
        }
        let finished = self.registry.finish_removal(&lock)?;
        Ok((self.view(id)?, vec![started, finished], retirement))
    }

    fn view(&self, id: &EnvironmentId) -> Result<EnvironmentView> {
        let snapshot: Snapshot = self.registry.read()?;
        scud_store::resolve(&[snapshot], id.as_str(), None)
    }
}

/// Creates a container from an approved image, looks at it, removes it again and reports what the
/// runtime said at every step. Whatever happens, it tries to leave nothing behind.
pub fn prove(
    runtime: &dyn Runtime,
    approved: &ApprovedImage,
    progress: &mut dyn FnMut(&str),
) -> Result<ContainerCycle> {
    let mut bytes = [0; 8];
    getrandom(&mut bytes, GetRandomFlags::empty())
        .map_err(|error| EnvironmentError::Runtime(error.to_string()))?;
    let digits: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    let name = format!("scud-cycle-{digits}");
    runtime.acquire(&approved.image, progress)?;
    let cycle = (|| {
        let container_id = runtime.create(&Container {
            name: &name,
            owner: &name,
            image: &approved.image,
            home: None,
        })?;
        let mut states = vec![runtime.state(&name)?];
        runtime.start(&name)?;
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
    let removed = runtime.remove(&name, &name);
    let mut cycle = cycle?;
    removed?;
    cycle.states.push(runtime.state(&name)?);
    match cycle.states.last().map(String::as_str) {
        Some("absent") => Ok(cycle),
        _ => Err(EnvironmentError::Runtime(format!("{name} is still there"))),
    }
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
