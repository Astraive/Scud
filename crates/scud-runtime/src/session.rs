use scud_core::{
    EnvironmentError, EnvironmentId, EnvironmentState, RootGeneration, TargetIdentity,
};
use scud_store::{EnvironmentRegistry, Lease};

use crate::{Result, Runtime};

/// The use of one started root. The last user stops it again.
///
/// Two things keep a root running: a [`Lease`] of every Scud process that uses it, and the
/// programs inside, which go on when their Scud is killed. Whoever comes last looks at both.
pub struct Session<'a> {
    runtime: &'a dyn Runtime,
    root: String,
    lease: Option<Lease>,
}

impl<'a> Session<'a> {
    /// Starts the current root of the environment that `target` names, unless it runs already.
    pub fn open(
        registry: &EnvironmentRegistry,
        runtime: &'a dyn Runtime,
        target: &TargetIdentity,
    ) -> Result<Self> {
        Self::open_if(registry, runtime, target, EnvironmentState::is_usable)
    }

    /// Like [`open`](Self::open), also when a change of the root was not finished. For whoever
    /// wants to find out what became of it.
    pub fn open_unfinished(
        registry: &EnvironmentRegistry,
        runtime: &'a dyn Runtime,
        target: &TargetIdentity,
    ) -> Result<Self> {
        Self::open_if(registry, runtime, target, |state| {
            let unfinished = [EnvironmentState::Updating, EnvironmentState::NeedsRepair];
            state.is_usable() || unfinished.contains(&state)
        })
    }

    fn open_if(
        registry: &EnvironmentRegistry,
        runtime: &'a dyn Runtime,
        target: &TargetIdentity,
        accepts: impl Fn(EnvironmentState) -> bool,
    ) -> Result<Self> {
        let root = || {
            let view = registry.read()?.current(target)?;
            match accepts(view.state) {
                true => Ok(view.environment.root().clone()),
                false => Err(EnvironmentError::NotReady {
                    environment: target.environment_id.clone(),
                    state: view.state,
                }),
            }
        };
        let found = root()?;
        let lease = registry.lease(&found.root)?;
        // While this waited for the lease, the root may have been removed or replaced.
        if root()?.root != found.root {
            return Err(EnvironmentError::Busy(target.environment_id.clone()));
        }
        // Podman refuses to start a root that somebody else has just started, and one that runs may
        // still be in the check of what it can reach.
        let _starting = registry.starting(&found.root)?;
        Self::start(runtime, found, lease, &target.environment_id)
    }

    fn start(
        runtime: &'a dyn Runtime,
        found: RootGeneration,
        lease: Lease,
        id: &EnvironmentId,
    ) -> Result<Self> {
        match runtime.state(&found.root)?.as_str() {
            "running" => {}
            "absent" => return Err(EnvironmentError::RootMissing(id.clone())),
            "created" | "stopped" | "exited" => runtime.start(&found.root, &found.shares)?,
            _ => {
                return Err(EnvironmentError::NotReady {
                    environment: id.clone(),
                    state: EnvironmentState::Running,
                });
            }
        }
        Ok(Self {
            runtime,
            root: found.root,
            lease: Some(lease),
        })
    }

    pub fn root(&self) -> &str {
        &self.root
    }
}

impl Drop for Session<'_> {
    fn drop(&mut self) {
        let Some(_unused) = self.lease.take().and_then(Lease::into_unused) else {
            return;
        };
        // A program that somebody left behind on purpose keeps the root running. So does one that
        // Scud cannot see. If stopping fails, the next user tries again.
        if self.runtime.processes(&self.root) == Ok(Vec::new()) {
            let _ = self.runtime.stop(&self.root);
        }
    }
}
