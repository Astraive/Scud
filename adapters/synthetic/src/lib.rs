//! A deterministic backend for contract tests.
//!
//! It answers from a JSON fixture and records every operation dispatched to it. It reads no
//! package database, and the `scud` binary does not include it.

use std::{
    cell::{Cell, RefCell},
    cmp::Ordering,
    collections::BTreeSet,
    fmt,
    path::PathBuf,
};

use scud_core::{
    AuthorizedPlan, Backend, BackendFailure, BackendId, Capability, Completion, Digest, Ending,
    EnvironmentRecord, Evidence, Examination, InstalledPackage, Lookup, NativeLock,
    PackageCandidate, PackageChange, PackageDetail, PackageIndex, PackageRequest, Plan, Proposal,
    Relation, SourceId, StateCode, Target, TargetIdentity, VersionConstraint,
};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Fixture {
    backend: BackendId,
    /// Makes the whole backend answer with this native state.
    failure: Option<String>,
    environments: Vec<Environment>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Environment {
    #[serde(flatten)]
    record: EnvironmentRecord,
    capabilities: BTreeSet<Capability>,
    /// Makes the capability probe in this environment answer with this native state.
    probe_failure: Option<String>,
    #[serde(default)]
    progress: Vec<String>,
    #[serde(default)]
    candidates: Vec<PackageDetail>,
    #[serde(default)]
    installed: Vec<InstalledPackage>,
    /// Makes every lookup in this environment answer with this native state.
    failure: Option<String>,
    #[serde(default)]
    indexes: Vec<PackageIndex>,
    /// The answer to every preparation. The digest of the installed packages is filled in.
    proposal: Option<Proposal>,
    #[serde(default)]
    evidence: Vec<Evidence>,
    /// The native state that an apply reports: `changed` means success.
    apply: Option<String>,
    /// What the native log says about the end of an interrupted operation. Nothing by default.
    ending: Option<Ending>,
    /// The configuration files that a successful apply reports.
    #[serde(default)]
    new_configuration: Vec<String>,
    /// What is installed once an apply has started, whatever it reports.
    installed_after: Option<Vec<InstalledPackage>>,
    /// Makes every lookup answer with this native state once an apply has started.
    failure_after: Option<String>,
    /// What can be seen from outside. Nothing by default.
    #[serde(default)]
    examination: Outside,
}

/// The parts of an [`Examination`].
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Outside {
    lock: Option<PathBuf>,
    #[serde(default)]
    processes: Vec<u32>,
    #[serde(default)]
    places: Vec<PathBuf>,
}

/// One dispatched operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    pub operation: Capability,
    pub target: TargetIdentity,
    pub result: CallResult,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallResult {
    /// The lookup worked and returned this many records. Zero means no match.
    Found(usize),
    /// The backend stated what a change would do, or proved something about its files.
    Answered,
    Applied,
    Failed(BackendFailure),
}

pub struct SyntheticBackend {
    fixture: Fixture,
    calls: RefCell<Vec<Call>>,
    started: Cell<bool>,
}

/// A read-only fixture received a mutation. Shows the whole trace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnexpectedMutation {
    pub trace: Vec<Call>,
}

impl fmt::Display for UnexpectedMutation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "a read-only fixture was asked to change something:")?;
        for (index, call) in self.trace.iter().enumerate() {
            write!(
                f,
                "\n  {}. {:?} in {} -> {:?}",
                index + 1,
                call.operation,
                call.target.environment_id,
                call.result
            )?;
        }
        Ok(())
    }
}

impl std::error::Error for UnexpectedMutation {}

impl SyntheticBackend {
    pub fn from_json(fixture: &str) -> serde_json::Result<Self> {
        Ok(Self {
            fixture: serde_json::from_str(fixture)?,
            calls: RefCell::default(),
            started: Cell::new(false),
        })
    }

    /// Every operation dispatched so far, in order. Listing environments is not an operation: it
    /// has no target and returns only what the fixture declares.
    pub fn calls(&self) -> Vec<Call> {
        self.calls.borrow().clone()
    }

    /// Fails when anything was asked to change, even if that request was refused.
    pub fn check_read_only(&self) -> Result<(), UnexpectedMutation> {
        let trace = self.calls();
        if trace.iter().any(|call| call.operation == Capability::Apply) {
            return Err(UnexpectedMutation { trace });
        }
        Ok(())
    }

    fn environment(&self, target: &Target) -> &Environment {
        let bound = &target.identity().environment_id;
        self.fixture
            .environments
            .iter()
            .find(|environment| environment.record.environment_id == *bound)
            .expect("a target is only ever bound to a declared environment")
    }

    fn lookup<T>(
        &self,
        operation: Capability,
        target: &Target,
        progress: &mut dyn FnMut(&str),
        read: impl FnOnce(&Environment) -> Vec<T>,
    ) -> Result<Vec<T>, BackendFailure> {
        let environment = self.environment(target);
        environment
            .progress
            .iter()
            .for_each(|message| progress(message));
        let failure_now = if self.started.get() {
            environment.failure_after.as_ref()
        } else {
            environment.failure.as_ref()
        };
        let records = match failure_now {
            Some(state) => Err(failure(state)),
            None => Ok(read(environment)),
        };
        self.record(
            operation,
            target,
            match &records {
                Ok(records) => CallResult::Found(records.len()),
                Err(failure) => CallResult::Failed(failure.clone()),
            },
        );
        records
    }

    fn installed<'e>(&self, environment: &'e Environment) -> &'e [InstalledPackage] {
        match &environment.installed_after {
            Some(after) if self.started.get() => after,
            _ => &environment.installed,
        }
    }

    fn record(&self, operation: Capability, target: &Target, result: CallResult) {
        self.calls.borrow_mut().push(Call {
            operation,
            target: target.identity().clone(),
            result,
        });
    }
}

/// Translates the fixture's native states the way a real adapter translates native errors.
fn failure(state: &str) -> BackendFailure {
    match state {
        "unavailable" => BackendFailure::Unavailable,
        "busy" => BackendFailure::Busy,
        "permission-denied" => BackendFailure::PermissionDenied,
        "verification-failed" => BackendFailure::VerificationFailed,
        "partial" => BackendFailure::Partial,
        _ => BackendFailure::Unknown(StateCode::new(state)),
    }
}

impl Backend for SyntheticBackend {
    fn id(&self) -> &BackendId {
        &self.fixture.backend
    }

    fn environments(&self) -> Result<Vec<EnvironmentRecord>, BackendFailure> {
        match &self.fixture.failure {
            Some(state) => Err(failure(state)),
            None => Ok(self
                .fixture
                .environments
                .iter()
                .map(|e| e.record.clone())
                .collect()),
        }
    }

    fn capabilities(&self, target: &Target) -> Result<BTreeSet<Capability>, BackendFailure> {
        let environment = self.environment(target);
        match &environment.probe_failure {
            Some(state) => Err(failure(state)),
            None => Ok(environment.capabilities.clone()),
        }
    }

    fn inventory(
        &self,
        target: &Target,
        progress: &mut dyn FnMut(&str),
    ) -> Result<Vec<InstalledPackage>, BackendFailure> {
        self.lookup(Capability::Inventory, target, progress, |environment| {
            self.installed(environment).to_owned()
        })
    }

    fn installed_from(
        &self,
        target: &Target,
        source: &SourceId,
        _progress: &mut dyn FnMut(&str),
    ) -> Result<BTreeSet<String>, BackendFailure> {
        let candidates = self.environment(target).candidates.iter();
        Ok(candidates
            .filter(|found| found.candidate.source_id == *source)
            .map(|found| found.candidate.name.clone())
            .collect())
    }

    fn search(
        &self,
        target: &Target,
        request: &PackageRequest,
        progress: &mut dyn FnMut(&str),
    ) -> Result<Lookup<PackageCandidate>, BackendFailure> {
        let found = self.lookup(Capability::Search, target, progress, |environment| {
            candidates(environment, request, |name| {
                name.contains(request.name.as_str())
            })
            .map(|detail| detail.candidate.clone())
            .collect()
        })?;
        let indexes = self.environment(target).indexes.clone();
        Ok(Lookup { found, indexes })
    }

    fn info(
        &self,
        target: &Target,
        request: &PackageRequest,
        progress: &mut dyn FnMut(&str),
    ) -> Result<Lookup<PackageDetail>, BackendFailure> {
        let found = self.lookup(Capability::Info, target, progress, |environment| {
            candidates(environment, request, |name| name == request.name.as_str())
                .cloned()
                .collect()
        })?;
        let indexes = self.environment(target).indexes.clone();
        Ok(Lookup { found, indexes })
    }

    fn refresh(
        &self,
        target: &Target,
        progress: &mut dyn FnMut(&str),
    ) -> Result<Vec<PackageIndex>, BackendFailure> {
        self.lookup(Capability::Refresh, target, progress, |environment| {
            environment.indexes.clone()
        })
    }

    fn prepare(
        &self,
        target: &Target,
        _change: &PackageChange,
        _progress: &mut dyn FnMut(&str),
    ) -> Result<Proposal, BackendFailure> {
        self.record(Capability::Prepare, target, CallResult::Answered);
        let environment = self.environment(target);
        let mut proposal = environment
            .proposal
            .clone()
            .ok_or(BackendFailure::Unsupported)?;
        proposal.inputs.installed = Digest::of_inventory(self.installed(environment));
        Ok(proposal)
    }

    fn verify(
        &self,
        target: &Target,
        _plan: &Plan,
        _progress: &mut dyn FnMut(&str),
    ) -> Result<Vec<Evidence>, BackendFailure> {
        self.record(Capability::Verify, target, CallResult::Answered);
        Ok(self.environment(target).evidence.clone())
    }

    fn ending(&self, target: &Target, _operation_id: &str) -> Result<Ending, BackendFailure> {
        self.record(Capability::Reconcile, target, CallResult::Answered);
        let ending = self.environment(target).ending.clone();
        Ok(ending.unwrap_or(Ending::Missing))
    }

    fn examine(&self, target: &Target) -> Result<Examination, BackendFailure> {
        let environment = self.environment(target);
        if let Some(state) = &environment.failure {
            return Err(failure(state));
        }
        let outside = &environment.examination;
        Ok(Examination {
            lock: outside.lock.as_ref().map(|path| NativeLock {
                path: path.clone(),
                processes: outside.processes.clone(),
                predates_boot: false,
            }),
            places: outside.places.clone(),
        })
    }

    fn apply(
        &self,
        target: &Target,
        _plan: &AuthorizedPlan,
        _operation_id: &str,
        _progress: &mut dyn FnMut(&str),
    ) -> Result<Completion, BackendFailure> {
        self.started.set(true);
        let outcome = match self.environment(target).apply.as_deref() {
            Some("changed") => Ok(Completion {
                succeeded: true,
                messages: Vec::new(),
                failed_steps: Vec::new(),
                new_configuration: self.environment(target).new_configuration.clone(),
            }),
            Some(state) => Err(failure(state)),
            None => Err(BackendFailure::Unsupported),
        };
        self.record(
            Capability::Apply,
            target,
            match &outcome {
                Ok(_) => CallResult::Applied,
                Err(failure) => CallResult::Failed(failure.clone()),
            },
        );
        outcome
    }
}

fn candidates<'f>(
    environment: &'f Environment,
    request: &'f PackageRequest,
    named: impl Fn(&str) -> bool + 'f,
) -> impl Iterator<Item = &'f PackageDetail> {
    environment
        .candidates
        .iter()
        .filter(move |PackageDetail { candidate, .. }| {
            named(&candidate.name)
                && request.sources.contains(&candidate.source_id)
                && request
                    .repository
                    .as_ref()
                    .is_none_or(|wanted| wanted.as_str() == candidate.repository)
                && request
                    .version
                    .as_ref()
                    .is_none_or(|constraint| satisfies(&candidate.version_raw, constraint))
        })
}

/// Orders fixture versions by their numbers. Real adapters call their native comparator.
fn satisfies(version: &str, constraint: &VersionConstraint) -> bool {
    let numbers = |text: &str| -> Vec<u64> {
        text.split(|c: char| !c.is_ascii_digit())
            .filter_map(|part| part.parse().ok())
            .collect()
    };
    let order = numbers(version).cmp(&numbers(&constraint.version));
    match constraint.relation {
        Relation::Equal => version == constraint.version,
        Relation::AtLeast => order != Ordering::Less,
        Relation::AtMost => order != Ordering::Greater,
        Relation::Newer => order == Ordering::Greater,
        Relation::Older => order == Ordering::Less,
    }
}
