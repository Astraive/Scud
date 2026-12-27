//! Reads and changes the packages of the Fedora environments that Scud created, each through its
//! own DNF 5 and RPM. Nothing here ever runs the host's package manager, and a root that does not
//! answer is an error, never a reason to look elsewhere.
//!
//! `docs/decisions/scud-rpm-001.md` says how a change is planned and applied.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
};

use scud_core::{
    AuthorizedPlan, Backend, BackendFailure, BackendId, Capability, ChangeRequest, CheckpointId,
    Completion, Digest, Ending, EntryPoints, EnvironmentRecord, Evidence, InstalledPackage, Lookup,
    PackageCandidate, PackageChange, PackageDetail, PackageIndex, PackageRequest, Plan, PlanId,
    Proposal, Recovery, Target, TargetIdentity, Timestamp,
};
use scud_runtime::{PackageManager, Roots, Runtime};
use scud_store::EnvironmentRegistry;

mod change;
mod entries;
mod query;
mod repair;
mod root;
mod solve;

use root::{Progress, Root};

type Result<T> = std::result::Result<T, BackendFailure>;

/// A transaction in the root whose files were checked.
struct Staged {
    plan: PlanId,
    /// The digest of the names and digests of all its files.
    files: Digest,
}

pub struct DnfBackend<'a> {
    id: BackendId,
    roots: Roots<'a>,
    /// Where DNF stores a transaction, in the root. Another Scud at the same time has another one.
    directory: String,
    staged: RefCell<Option<Staged>>,
}

impl<'a> DnfBackend<'a> {
    /// The environments of one owner, in the runtime that holds them.
    pub fn new(runtime: &'a dyn Runtime, registry: EnvironmentRegistry) -> Self {
        Self {
            id: "dnf".parse().expect("a valid identifier"),
            roots: Roots::new(runtime, registry, PackageManager::Dnf),
            directory: format!("/var/cache/scud/{}", std::process::id()),
            staged: RefCell::default(),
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

    fn lookup(
        &self,
        target: &Target,
        request: &PackageRequest,
        only_name: bool,
        progress: Progress,
    ) -> Result<Lookup<PackageDetail>> {
        let root = self.open(target.identity(), true, progress)?;
        let used = approved(&root, progress)?;
        let indexes = root.indexes(&used, progress)?;
        root.lookup(request, only_name, &indexes, progress)
    }
}

/// The IDs of the repositories that the root uses. If one of them is not approved, nothing is read
/// from any.
fn approved(root: &Root, progress: Progress) -> Result<Vec<String>> {
    let (used, problems) = root.repositories(progress)?;
    for problem in &problems {
        progress(problem);
    }
    match problems.is_empty() {
        true => Ok(used.into_iter().flat_map(|one| one.suites).collect()),
        false => Err(BackendFailure::VerificationFailed),
    }
}

impl Backend for DnfBackend<'_> {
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

    fn inventory(&self, target: &Target, progress: Progress) -> Result<Vec<InstalledPackage>> {
        root::installed(&*self.open(target.identity(), true, progress)?, progress)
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
        let used = approved(&root, progress)?;
        progress("Getting the package lists of the environment");
        root.refresh(progress)?;
        let indexes = root.indexes(&used, progress)?;
        let problems: Vec<_> = indexes
            .iter()
            .filter_map(|one| one.problem.as_ref())
            .collect();
        for problem in &problems {
            progress(problem);
        }
        let source = &root.record.distribution;
        match problems.is_empty() {
            true => Ok(indexes
                .iter()
                .map(|index| index.described(source))
                .collect()),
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
            .settle(progress, root::installed, change::has_ended)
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
