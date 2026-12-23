//! Reads and changes the packages of the environments that Scud created, each through its own APT
//! and dpkg. Nothing here ever runs the host's package manager, and a root that does not answer
//! is an error, never a reason to look elsewhere.
//!
//! `docs/decisions/scud-root-005.md` says how a change is planned and applied.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

use scud_core::{
    AuthorizedPlan, Backend, BackendFailure, BackendId, Capability, Completion, Ending,
    EntryPoints, EnvironmentRecord, EnvironmentState, EnvironmentView, Evidence, InstalledPackage,
    Lookup, PackageCandidate, PackageChange, PackageDetail, PackageIndex, PackageRequest, Plan,
    Proposal, RootGeneration, SourceId, Target, TargetIdentity, Userland, UserlandRepository,
};
use scud_runtime::{Runtime, Session};
use scud_store::EnvironmentRegistry;

mod change;
mod entries;
mod index;
mod query;
mod root;
mod solve;

use index::Index;
use root::{Progress, Root, failure};

type Result<T> = std::result::Result<T, BackendFailure>;

/// The distributions whose images Scud approves and that use APT.
const DISTRIBUTIONS: [&str; 1] = ["ubuntu"];

pub struct AptBackend<'a> {
    id: BackendId,
    runtime: &'a dyn Runtime,
    registry: EnvironmentRegistry,
    /// The root that was used last keeps running until this backend is dropped, because one
    /// command asks it many things.
    session: RefCell<Option<Rc<Session<'a>>>>,
    /// The releases behind one state of the package lists.
    index: RefCell<Option<(String, Index)>>,
}

impl<'a> AptBackend<'a> {
    /// The environments of one owner, in the runtime that holds them.
    pub fn new(runtime: &'a dyn Runtime, registry: EnvironmentRegistry) -> Self {
        Self {
            id: "apt".parse().expect("a valid identifier"),
            runtime,
            registry,
            session: RefCell::default(),
            index: RefCell::default(),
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
        Ok(views.into_iter().filter(has_packages).collect())
    }

    /// Starts the root of an environment. An `unfinished` one can only be looked at.
    fn open(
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

    /// The signed releases behind the root's package lists, and what about its repositories is
    /// not approved.
    fn index(&self, root: &Root, progress: Progress) -> Result<(Index, Vec<String>)> {
        let run = |command: &[&str]| self.runtime.run(&root.record.root, command);
        let examined = scud_runtime::repositories(run, &root.record.repositories);
        let (used, problems) = examined.map_err(|error| failure(&error, progress))?;
        if !problems.is_empty() {
            // Nothing is read from a repository that nobody approved.
            return Ok((Index::default(), problems));
        }
        let state = root.record.root.clone() + &root.fingerprint(progress)?;
        if let Some((known, index)) = &*self.index.borrow()
            && *known == state
        {
            return Ok((index.clone(), index.unapproved.clone()));
        }
        let index = Index::read(root, &used, progress)?;
        *self.index.borrow_mut() = Some((state, index.clone()));
        let problems = index.unapproved.clone();
        Ok((index, problems))
    }

    fn lookup(
        &self,
        target: &Target,
        request: &PackageRequest,
        only_name: bool,
        progress: Progress,
    ) -> Result<Lookup<PackageDetail>> {
        let root = self.open(target.identity(), true, progress)?;
        let (index, problems) = self.index(&root, progress)?;
        if !problems.is_empty() {
            for problem in problems {
                progress(&problem);
            }
            return Err(BackendFailure::VerificationFailed);
        }
        root.lookup(request, only_name, &index, progress)
    }
}

/// An environment that was removed or never finished has no packages to speak of.
fn has_packages(view: &EnvironmentView) -> bool {
    let unfinished = [EnvironmentState::Updating, EnvironmentState::NeedsRepair];
    let distribution = view.environment.root().distribution.as_str();
    view.environment.current.is_some()
        && (view.state.is_usable() || unfinished.contains(&view.state))
        && DISTRIBUTIONS.contains(&distribution)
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

impl Backend for AptBackend<'_> {
    fn id(&self) -> &BackendId {
        &self.id
    }

    fn environments(&self) -> Result<Vec<EnvironmentRecord>> {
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
                }
            })
            .collect())
    }

    fn capabilities(&self, _target: &Target) -> Result<BTreeSet<Capability>> {
        Ok(BTreeSet::from([
            Capability::Inventory,
            Capability::Search,
            Capability::Info,
            Capability::Refresh,
            Capability::Prepare,
            Capability::Verify,
            Capability::Apply,
            Capability::Reconcile,
            Capability::Dependents,
            Capability::EntryPoints,
        ]))
    }

    fn is_idle(&self, target: &Target) -> bool {
        let root = || {
            let target = self.of_runtime(target.identity());
            let view = self.registry.read()?.current(&target)?;
            self.runtime.state(&view.environment.root().root)
        };
        root().as_deref() != Ok("running")
    }

    fn installed_from(
        &self,
        target: &Target,
        source: &SourceId,
        progress: Progress,
    ) -> Result<BTreeSet<String>> {
        let root = self.open(target.identity(), true, progress)?;
        if *source != root.record.distribution {
            return Err(BackendFailure::Unsupported);
        }
        let (index, problems) = self.index(&root, progress)?;
        if !problems.is_empty() || !index.missing.is_empty() {
            // Without all of its lists nobody knows where a package came from.
            return Err(BackendFailure::Unavailable);
        }
        let installed = root.inventory(progress)?;
        let names: Vec<_> = installed.into_iter().map(|package| package.name).collect();
        root.offered(&names, progress)
    }

    fn inventory(&self, target: &Target, progress: Progress) -> Result<Vec<InstalledPackage>> {
        self.open(target.identity(), true, progress)?
            .inventory(progress)
    }

    fn dependents(
        &self,
        target: &Target,
        progress: Progress,
    ) -> Result<BTreeMap<String, Vec<String>>> {
        self.open(target.identity(), true, progress)?
            .dependents(progress)
    }

    fn entry_points(
        &self,
        target: &Target,
        package: &InstalledPackage,
        progress: Progress,
    ) -> Result<EntryPoints> {
        self.open(target.identity(), false, progress)?
            .entries(package, progress)
    }

    fn read_entry(
        &self,
        target: &Target,
        path: &str,
        limit: u32,
        progress: Progress,
    ) -> Result<Vec<u8>> {
        self.open(target.identity(), false, progress)?
            .read(path, limit, progress)
    }

    fn search(
        &self,
        target: &Target,
        request: &PackageRequest,
        progress: Progress,
    ) -> Result<Lookup<PackageCandidate>> {
        let lookup = self.lookup(target, request, false, progress)?;
        let found = lookup.found.into_iter().map(|detail| detail.candidate);
        Ok(Lookup {
            found: found.collect(),
            indexes: lookup.indexes,
        })
    }

    fn info(
        &self,
        target: &Target,
        request: &PackageRequest,
        progress: Progress,
    ) -> Result<Lookup<PackageDetail>> {
        self.lookup(target, request, true, progress)
    }

    fn refresh(&self, target: &Target, progress: Progress) -> Result<Vec<PackageIndex>> {
        let root = self.open(target.identity(), false, progress)?;
        progress("Getting the package lists of the environment");
        root.refresh(progress)?;
        let (index, problems) = self.index(&root, progress)?;
        for problem in problems.iter().chain(&index.problems) {
            progress(problem);
        }
        match problems.is_empty() && index.problems.is_empty() {
            true => Ok(index.described(&root.record.distribution)),
            false => Err(BackendFailure::VerificationFailed),
        }
    }

    fn prepare(
        &self,
        target: &Target,
        change: &PackageChange,
        progress: Progress,
    ) -> Result<Proposal> {
        let root = self.open(target.identity(), true, progress)?;
        self.propose(&root, change, progress)
    }

    fn verify(&self, target: &Target, plan: &Plan, progress: Progress) -> Result<Vec<Evidence>> {
        let root = self.open(target.identity(), false, progress)?;
        self.stage(&root, plan, progress)
    }

    fn ending(&self, target: &Target, operation_id: &str) -> Result<Ending> {
        let mut quiet = |_: &str| {};
        let root = self.open(target.identity(), true, &mut quiet)?;
        self.logged_ending(&root, operation_id, &mut quiet)
    }

    fn settle(&self, progress: Progress) -> Result<()> {
        self.repaired(progress)
    }

    fn apply(
        &self,
        target: &Target,
        plan: &AuthorizedPlan,
        operation_id: &str,
        progress: Progress,
    ) -> Result<Completion> {
        self.commit(target.identity(), plan, operation_id, progress)
    }
}
