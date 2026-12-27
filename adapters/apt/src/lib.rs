//! Reads and changes the packages of the environments that Scud created, each through its own APT
//! and dpkg. Nothing here ever runs the host's package manager, and a root that does not answer
//! is an error, never a reason to look elsewhere.
//!
//! `docs/decisions/scud-root-005.md` says how a change is planned and applied.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
};

use scud_core::{
    AuthorizedPlan, Backend, BackendFailure, BackendId, Capability, ChangeRequest, CheckpointId,
    Completion, Ending, EntryPoints, EnvironmentRecord, Evidence, InstalledPackage, Lookup,
    PackageCandidate, PackageChange, PackageDetail, PackageIndex, PackageRequest, Plan, Proposal,
    Recovery, SourceId, Target, TargetIdentity, Timestamp,
};
use scud_runtime::{PackageManager, Roots, Runtime};
use scud_store::EnvironmentRegistry;

mod change;
mod entries;
mod index;
mod query;
mod repair;
mod root;
mod solve;

use index::Index;
use root::{Progress, Root};

type Result<T> = std::result::Result<T, BackendFailure>;

pub struct AptBackend<'a> {
    id: BackendId,
    roots: Roots<'a>,
    /// The releases behind one state of the package lists.
    index: RefCell<Option<(String, Index)>>,
}

impl<'a> AptBackend<'a> {
    /// The environments of one owner, in the runtime that holds them.
    pub fn new(runtime: &'a dyn Runtime, registry: EnvironmentRegistry) -> Self {
        Self {
            id: "apt".parse().expect("a valid identifier"),
            roots: Roots::new(runtime, registry, PackageManager::Apt),
            index: RefCell::default(),
        }
    }

    /// Starts the root of an environment. An `unfinished` one can only be looked at.
    fn open(
        &self,
        target: &TargetIdentity,
        unfinished: bool,
        progress: Progress,
    ) -> Result<Root<'a>> {
        self.roots.open(target, unfinished, progress).map(Root)
    }

    /// The signed releases behind the root's package lists, and what about its repositories is
    /// not approved.
    fn index(&self, root: &Root, progress: Progress) -> Result<(Index, Vec<String>)> {
        let (used, problems) = root.repositories(progress)?;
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

impl Backend for AptBackend<'_> {
    fn id(&self) -> &BackendId {
        &self.id
    }

    fn environments(&self) -> Result<Vec<EnvironmentRecord>> {
        self.roots.environments()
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
            Capability::Recovery,
            Capability::Dependents,
            Capability::EntryPoints,
        ]))
    }

    fn is_idle(&self, target: &Target) -> bool {
        self.roots.is_idle(target.identity())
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
        let is_repair = plan.change == ChangeRequest::Repair;
        let root = self.open(target.identity(), is_repair, progress)?;
        self.stage(&root, plan, progress)
    }

    fn ending(&self, target: &Target, operation_id: &str) -> Result<Ending> {
        let mut quiet = |_: &str| {};
        let root = self.open(target.identity(), true, &mut quiet)?;
        self.logged_ending(&root, operation_id, &mut quiet)
    }

    fn leave(&self) {
        self.roots.leave();
    }

    fn recovery(&self, target: &Target, progress: Progress) -> Result<Recovery> {
        self.roots.recovery(target.identity(), progress)
    }

    fn checkpoint(
        &self,
        target: &Target,
        plan: &Plan,
        taken_at: Timestamp,
        progress: Progress,
    ) -> Result<Recovery> {
        let roots = &self.roots;
        roots.checkpoint(target.identity(), plan, taken_at, progress)
    }

    fn settle_checkpoint(
        &self,
        target: &Target,
        id: &CheckpointId,
        used: bool,
    ) -> Result<Vec<String>> {
        self.roots.settle_checkpoint(target.identity(), id, used)
    }

    fn settle(&self, progress: Progress) -> Result<()> {
        self.roots
            .settle(progress, root::installed, root::has_ended)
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
