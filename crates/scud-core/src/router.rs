use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
};

use crate::{
    Action, AuthorizedPlan, Backend, BackendFailure, Blocker, BlockerCode, Capability, Cause,
    ChangeRequest, CheckpointId, Completion, Component, Effect, EffectiveSettings, Ending,
    EntryPoints, EnvironmentId, EnvironmentRecord, Error, Evidence, Examination, HostComponent,
    InstalledPackage, Layer, Lookup, NoRecovery, Operation, PackageCandidate, PackageChange,
    PackageDetail, PackageIndex, PackageRequest, PackageSelector, Plan, Policy, Receipt, Recovery,
    SourceId, StateCode, Target, TargetIdentity, Timestamp,
};

/// Chooses the one target of a request and dispatches to the backend that owns it.
///
/// Policy, target and capability are all settled first. A refused request never reaches a
/// backend operation.
pub struct Router<'a> {
    backends: &'a [&'a dyn Backend],
    settings: &'a EffectiveSettings,
}

/// What a backend returned, and the target it speaks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer<T> {
    pub target: TargetIdentity,
    pub value: T,
}

type Progress<'p> = &'p mut dyn FnMut(&str);

/// One environment and the backend that reported it.
#[derive(Clone)]
struct Bound<'a> {
    backend: &'a dyn Backend,
    record: EnvironmentRecord,
}

impl<'a> Router<'a> {
    pub fn new(backends: &'a [&'a dyn Backend], settings: &'a EffectiveSettings) -> Self {
        Self { backends, settings }
    }

    /// The environment that an operation without a package would use. It asks the backends which
    /// environments they have and dispatches nothing.
    pub fn target(&self, operation: Operation) -> Result<TargetIdentity, Error> {
        let bound = self
            .bind(None)
            .map_err(|cause| Error::new(cause, Some(operation)))?;
        Ok(Target::bind(bound.backend.id(), &bound.record)
            .identity()
            .clone())
    }

    /// The environment that a request for a package is about.
    pub fn target_of(
        &self,
        selector: &PackageSelector,
        operation: Operation,
    ) -> Result<TargetIdentity, Error> {
        let bound = self.route(selector);
        let (bound, _) = bound.map_err(|cause| Error::new(cause, Some(operation)))?;
        Ok(Target::bind(bound.backend.id(), &bound.record)
            .identity()
            .clone())
    }

    pub fn inventory(&self, progress: Progress) -> Result<Answer<Vec<InstalledPackage>>, Error> {
        let bound = self
            .bind(None)
            .map_err(|cause| Error::new(cause, Some(Operation::Inventory)))?;
        bound.dispatch(Operation::Inventory, Capability::Inventory, |target| {
            let mut packages = bound.backend.inventory(target, progress)?;
            packages.sort();
            Ok(packages)
        })
    }

    /// Every environment that answers.
    pub fn environments(&self) -> Vec<EnvironmentRecord> {
        let known = self.backends.iter();
        known
            .flat_map(|backend| backend.environments().unwrap_or_default())
            .collect()
    }

    /// The sources that environments bring themselves, with the backend that manages them.
    pub fn native_sources(&self) -> BTreeMap<SourceId, String> {
        let known = self.backends.iter().flat_map(|backend| {
            let records = backend.environments().unwrap_or_default();
            let sources = records.into_iter().flat_map(|record| record.sources);
            sources.map(|source| (source, backend.id().to_string()))
        });
        known.collect()
    }

    /// An environment by its ID, as its backend reports it now. There is none only if every
    /// backend answered.
    pub fn identify(&self, environment: &EnvironmentId) -> Result<Option<TargetIdentity>, Cause> {
        if let Some(bound) = self.bound(environment) {
            let target = Target::bind(bound.backend.id(), &bound.record);
            return Ok(Some(target.identity().clone()));
        }
        for backend in self.backends {
            backend.environments().map_err(|failure| Cause::Backend {
                backend: backend.id().clone(),
                failure,
            })?;
        }
        Ok(None)
    }

    /// Whether asking this environment would start it. Nobody waits for that who only looks
    /// something up.
    pub fn is_idle(&self, environment: &EnvironmentId) -> bool {
        self.bound(environment).is_none_or(|bound| {
            bound
                .backend
                .is_idle(&Target::bind(bound.backend.id(), &bound.record))
        })
    }

    fn bound(&self, environment: &EnvironmentId) -> Option<Bound<'a>> {
        self.backends.iter().find_map(|&backend| {
            let records = backend.environments().ok()?;
            let mut records = records.into_iter();
            let record = records.find(|record| record.environment_id == *environment)?;
            Some(Bound { backend, record })
        })
    }

    /// What one environment has installed, for a request that is not about it alone. With a
    /// `source`, only the packages that came from it.
    pub fn installed_in(
        &self,
        environment: &EnvironmentId,
        source: Option<&SourceId>,
        operation: Operation,
        progress: Progress,
    ) -> Result<Vec<InstalledPackage>, Error> {
        let bound = self.bound(environment).ok_or_else(|| {
            let cause = Cause::UnknownEnvironment(environment.clone());
            Error::new(cause, Some(operation))
        })?;
        let answer = bound.dispatch(operation, Capability::Inventory, |target| {
            let mut packages = bound.backend.inventory(target, progress)?;
            if let Some(source) = source {
                let names = bound.backend.installed_from(target, source, progress)?;
                packages.retain(|package| names.contains(&package.name));
            }
            packages.sort();
            Ok(packages)
        })?;
        Ok(answer.value)
    }

    /// The one installed package that a request names, in the environment that it is about. The
    /// package may be missing.
    pub fn installed(
        &self,
        selector: &PackageSelector,
        operation: Operation,
        progress: Progress,
    ) -> Result<Answer<Option<InstalledPackage>>, Error> {
        let refused = |cause| Error::new(cause, Some(operation));
        let (bound, _) = self.route(selector).map_err(refused)?;
        if selector.repository.is_some() || selector.version.is_some() {
            let message = "name the installed package alone, without a repository or version";
            return Err(refused(Cause::Arguments(message.to_owned())));
        }
        bound.dispatch(operation, Capability::Inventory, |target| {
            let packages = bound.backend.inventory(target, progress)?;
            let mut packages = packages.into_iter();
            Ok(packages.find(|package| package.name == selector.name.as_str()))
        })
    }

    /// Which installed packages need each other in one environment.
    pub fn dependents(
        &self,
        target: &TargetIdentity,
        operation: Operation,
        progress: Progress,
    ) -> Result<BTreeMap<String, Vec<String>>, Error> {
        self.ask(
            target,
            operation,
            Capability::Dependents,
            |bound, target| bound.backend.dependents(target, progress),
        )
    }

    pub fn inventory_of(
        &self,
        target: &TargetIdentity,
        operation: Operation,
        progress: Progress,
    ) -> Result<Vec<InstalledPackage>, Error> {
        self.ask(target, operation, Capability::Inventory, |bound, target| {
            bound.backend.inventory(target, progress)
        })
    }

    pub fn entry_points(
        &self,
        target: &TargetIdentity,
        package: &InstalledPackage,
        operation: Operation,
        progress: Progress,
    ) -> Result<EntryPoints, Error> {
        self.ask(
            target,
            operation,
            Capability::EntryPoints,
            |bound, target| bound.backend.entry_points(target, package, progress),
        )
    }

    pub fn read_entry(
        &self,
        target: &TargetIdentity,
        path: &str,
        limit: u32,
        operation: Operation,
        progress: Progress,
    ) -> Result<Vec<u8>, Error> {
        self.ask(
            target,
            operation,
            Capability::EntryPoints,
            |bound, target| bound.backend.read_entry(target, path, limit, progress),
        )
    }

    /// Asks an environment that is already known, if it still is the same.
    fn ask<T>(
        &self,
        target: &TargetIdentity,
        operation: Operation,
        capability: Capability,
        call: impl FnOnce(&Bound, &Target) -> Result<T, BackendFailure>,
    ) -> Result<T, Error> {
        let bound = self.bind_identity(target, operation)?;
        let answer = bound.dispatch(operation, capability, |target| call(&bound, target))?;
        Ok(answer.value)
    }

    pub fn search(
        &self,
        selector: &PackageSelector,
        progress: Progress,
    ) -> Result<Answer<Lookup<PackageCandidate>>, Error> {
        let (bound, request) = self
            .route(selector)
            .map_err(|cause| Error::new(cause, Some(Operation::Search)))?;
        bound.dispatch(Operation::Search, Capability::Search, |target| {
            let mut lookup = bound.backend.search(target, &request, progress)?;
            check_sources(lookup.found.iter(), &request)?;
            lookup.found.sort();
            // A package that a list has twice is one candidate.
            lookup.found.dedup();
            Ok(lookup)
        })
    }

    /// Every candidate with exactly the name of the selector.
    pub fn info(
        &self,
        selector: &PackageSelector,
        progress: Progress,
    ) -> Result<Answer<Lookup<PackageDetail>>, Error> {
        let (bound, request) = self
            .route(selector)
            .map_err(|cause| Error::new(cause, Some(Operation::Info)))?;
        bound.dispatch(Operation::Info, Capability::Info, |target| {
            let mut lookup = bound.backend.info(target, &request, progress)?;
            check_sources(lookup.found.iter().map(|found| &found.candidate), &request)?;
            lookup.found.sort();
            lookup.found.dedup();
            Ok(lookup)
        })
    }

    /// Fetches package lists for a later update. No native list or package changes.
    pub fn refresh(&self, progress: Progress) -> Result<Answer<Vec<PackageIndex>>, Error> {
        let (bound, _) = self
            .whole_environment()
            .map_err(|cause| Error::new(cause, Some(Operation::Refresh)))?;
        bound.dispatch(Operation::Refresh, Capability::Refresh, |target| {
            bound.backend.refresh(target, progress)
        })
    }

    /// Asks the native solver what a change would do. Nothing changes. An update has no
    /// `selector`, and every other change needs one.
    ///
    /// Of several repositories with the requested name, the first one counts: their order is the
    /// native package manager's own preference.
    pub fn prepare(
        &self,
        change: ChangeRequest,
        selector: Option<&PackageSelector>,
        progress: Progress,
    ) -> Result<Plan, Error> {
        let operation = change.into();
        let refused = |cause| Error::new(cause, Some(operation));
        let arguments = |message: &str| refused(Cause::Arguments(message.to_owned()));
        let (bound, sources, package) = match (change, selector) {
            (ChangeRequest::Update, None) => {
                let (bound, sources) = self.whole_environment().map_err(refused)?;
                (bound, sources, PackageChange::Update)
            }
            (ChangeRequest::Update, Some(_)) => {
                return Err(arguments("an update is always about every package"));
            }
            (ChangeRequest::Repair, _) => {
                return Err(arguments(
                    "a repair is about operations and not about a package",
                ));
            }
            (_, None) => return Err(arguments("name a package")),
            (ChangeRequest::Remove, Some(selector)) => {
                let (bound, request) = self.route(selector).map_err(refused)?;
                if selector.repository.is_some() || selector.version.is_some() {
                    return Err(arguments(
                        "name the installed package alone, without a repository or version",
                    ));
                }
                (bound, request.sources, PackageChange::Remove(request.name))
            }
            (ChangeRequest::Install, Some(selector)) => {
                let (bound, request) = self.route(selector).map_err(refused)?;
                // Decided by the name alone, before any root is started or any solver is asked.
                if bound.is_guest()
                    && let Some(component) = HostComponent::of(request.name.as_str())
                {
                    let package = request.name.to_string();
                    let target = Target::bind(bound.backend.id(), &bound.record);
                    return Err(Error {
                        target: Some(Box::new(target.identity().clone())),
                        ..refused(Cause::HostOnly { package, component })
                    });
                }
                let Answer { target, value } =
                    bound.dispatch(operation, Capability::Info, |target| {
                        let lookup = bound.backend.info(target, &request, progress)?;
                        let found = lookup.found.iter().map(|found| &found.candidate);
                        check_sources(found, &request)?;
                        Ok(lookup.found.into_iter().next())
                    })?;
                let found = value.ok_or_else(|| Error {
                    target: Some(Box::new(target)),
                    ..Error::new(Cause::PackageNotFound(selector.clone()), Some(operation))
                })?;
                let package = PackageChange::Install(found.candidate);
                (bound, request.sources, package)
            }
        };
        let package_name = selector.map(PackageSelector::to_string);
        Self::propose(&bound, change, package_name, sources, &package, progress)
    }

    /// Asks the native package manager how to finish these operations, which are all of the one
    /// environment that the settings choose.
    pub fn prepare_repair(&self, open: Vec<Receipt>, progress: Progress) -> Result<Plan, Error> {
        let change = ChangeRequest::Repair;
        let chosen = self.whole_environment();
        let (bound, sources) = chosen.map_err(|cause| Error::new(cause, Some(change.into())))?;
        let package = PackageChange::Repair(open);
        Self::propose(&bound, change, None, sources, &package, progress)
    }

    fn propose(
        bound: &Bound,
        change: ChangeRequest,
        package_name: Option<String>,
        sources: BTreeSet<SourceId>,
        package: &PackageChange,
        progress: Progress,
    ) -> Result<Plan, Error> {
        let operation = change.into();
        let Answer { target, value } =
            bound.dispatch(operation, Capability::Prepare, |target| {
                let mut proposal = bound.backend.prepare(target, package, progress)?;
                if bound.is_guest() {
                    proposal.blockers.extend(host_only(&proposal.actions));
                    if change == ChangeRequest::Repair && !proposal.blockers.is_empty() {
                        proposal.remarks.push(OTHER_WAYS.to_owned());
                    }
                }
                // No effect at all has to be something that the backend states.
                let explained = if proposal.actions.is_empty() {
                    // A repair can be about the package manager's own record.
                    let is_said = change == ChangeRequest::Repair && !proposal.remarks.is_empty();
                    let is_blocked = !proposal.blockers.is_empty();
                    proposal.nothing_to_do || proposal.synchronizes || is_blocked || is_said
                } else {
                    !proposal.nothing_to_do
                };
                if !explained {
                    return Err(BackendFailure::Unknown(StateCode::new(
                        "unexplained-proposal",
                    )));
                }
                Ok(proposal)
            })?;
        Ok(Plan::new(
            change,
            package_name,
            target,
            Policy::new(sources),
            value,
        ))
    }

    /// Fetches the files of a plan and has the native package manager check them.
    pub fn verify(&self, plan: &Plan, progress: Progress) -> Result<Vec<Evidence>, Error> {
        let bound = self.bind_plan(plan)?;
        bound
            .dispatch(plan.change.into(), Capability::Verify, |target| {
                bound.backend.verify(target, plan, progress)
            })
            .map(|answer| answer.value)
    }

    /// The installed packages in the environment of a plan.
    pub fn observe(&self, plan: &Plan, progress: Progress) -> Result<Vec<InstalledPackage>, Error> {
        let bound = self.bind_plan(plan)?;
        bound
            .dispatch(plan.change.into(), Capability::Inventory, |target| {
                bound.backend.inventory(target, progress)
            })
            .map(|answer| answer.value)
    }

    /// What the native log says about the end of an operation.
    pub fn ending(&self, plan: &Plan, operation_id: &str) -> Result<Ending, Error> {
        let bound = self.bind_plan(plan)?;
        bound
            .dispatch(plan.change.into(), Capability::Reconcile, |target| {
                bound.backend.ending(target, operation_id)
            })
            .map(|answer| answer.value)
    }

    /// What can be seen of an environment without starting it.
    pub fn examine(
        &self,
        target: &TargetIdentity,
        operation: Operation,
    ) -> Result<Examination, Error> {
        let bound = self.bind_identity(target, operation)?;
        let id = bound.backend.id();
        let examined = bound.backend.examine(&Target::bind(id, &bound.record));
        examined.map_err(|failure| {
            let backend = id.clone();
            Error::new(Cause::Backend { backend, failure }, Some(operation))
        })
    }

    /// Makes environments usable again that a change left in the middle and that are complete.
    pub fn settle(&self, progress: Progress) -> Result<(), Error> {
        for backend in self.backends {
            backend.settle(progress).map_err(|failure| {
                let backend = backend.id().clone();
                Error::new(
                    Cause::Backend { backend, failure },
                    Some(Operation::Reconcile),
                )
            })?;
        }
        Ok(())
    }

    /// Whether a change could be taken back, and what that would cost. Nothing is stored.
    /// `without` says why no checkpoint is wanted, where there could be one.
    pub fn recovery(
        &self,
        plan: &Plan,
        without: Option<NoRecovery>,
        progress: Progress,
    ) -> Result<Recovery, Error> {
        self.way_back(plan, without, |bound, target| {
            bound.backend.recovery(target, progress)
        })
    }

    /// Stores the environment of a plan as it is, before the plan is applied.
    pub fn checkpoint(
        &self,
        plan: &Plan,
        without: Option<NoRecovery>,
        taken_at: &Timestamp,
        progress: Progress,
    ) -> Result<Recovery, Error> {
        self.way_back(plan, without, |bound, target| {
            let taken_at = taken_at.clone();
            bound.backend.checkpoint(target, plan, taken_at, progress)
        })
    }

    /// Says whether the change that a checkpoint was taken for was made. The answer has the
    /// checkpoints that nobody needs and that could not be removed.
    pub fn settle_checkpoint(
        &self,
        plan: &Plan,
        id: &CheckpointId,
        used: bool,
    ) -> Result<Vec<String>, Error> {
        let bound = self.bind_plan(plan)?;
        bound
            .dispatch(plan.change.into(), Capability::Recovery, |target| {
                bound.backend.settle_checkpoint(target, id, used)
            })
            .map(|answer| answer.value)
    }

    fn way_back(
        &self,
        plan: &Plan,
        without: Option<NoRecovery>,
        ask: impl FnOnce(&Bound, &Target) -> Result<Recovery, BackendFailure>,
    ) -> Result<Recovery, Error> {
        let bound = self.bind_plan(plan)?;
        let answer = bound.dispatch(
            plan.change.into(),
            Capability::Recovery,
            |target| match without {
                Some(reason) => Ok(Recovery::None { reason }),
                None => ask(&bound, target),
            },
        );
        match answer {
            Ok(answer) => Ok(answer.value),
            Err(error) if matches!(*error.cause, Cause::MissingCapability { .. }) => {
                Ok(Recovery::None {
                    reason: match bound.is_guest() {
                        true => NoRecovery::Unsupported,
                        false => NoRecovery::NativeHost,
                    },
                })
            }
            Err(error) => Err(error),
        }
    }

    /// The only way to a mutation.
    pub fn apply(
        &self,
        authorized: &AuthorizedPlan,
        operation_id: &str,
        progress: Progress,
    ) -> Result<Completion, Error> {
        let plan = authorized.plan();
        let bound = self.bind_plan(plan)?;
        bound
            .dispatch(plan.change.into(), Capability::Apply, |target| {
                bound
                    .backend
                    .apply(target, authorized, operation_id, progress)
            })
            .map(|answer| answer.value)
    }

    /// The environment that a plan names, if its backend still reports it unchanged.
    fn bind_plan(&self, plan: &Plan) -> Result<Bound<'a>, Error> {
        self.bind_identity(&plan.target, plan.change.into())
    }

    fn bind_identity(
        &self,
        target: &TargetIdentity,
        operation: Operation,
    ) -> Result<Bound<'a>, Error> {
        let fail = |cause| Error::new(cause, Some(operation));
        for &backend in self.backends {
            if *backend.id() != target.backend {
                continue;
            }
            let records = backend.environments().map_err(|failure| {
                fail(Cause::Backend {
                    backend: backend.id().clone(),
                    failure,
                })
            })?;
            for record in records {
                let bound = Bound { backend, record };
                if *Target::bind(backend.id(), &bound.record).identity() == *target {
                    return Ok(bound);
                }
            }
        }
        Err(fail(Cause::StalePlan(vec![Component::Proposal])))
    }

    /// The environment that a request without a package is about, if all its sources are
    /// permitted. Without one of them, an update would be a partial one.
    fn whole_environment(&self) -> Result<(Bound<'a>, BTreeSet<SourceId>), Cause> {
        let bound = self.bind(None)?;
        let sources = bound.record.sources.clone();
        for source in &sources {
            if let Some(origin) = self.settings.exclusion(source) {
                return Err(Cause::SourceRefused {
                    refused: source.clone(),
                    excluded_by: origin.clone(),
                });
            }
        }
        Ok((bound, sources))
    }

    fn route(&self, selector: &PackageSelector) -> Result<(Bound<'a>, PackageRequest), Cause> {
        if let Some(source) = &selector.source
            && let Some(origin) = self.settings.exclusion(source)
        {
            return Err(Cause::SourceRefused {
                refused: source.clone(),
                excluded_by: origin.clone(),
            });
        }
        let bound = self.bind(selector.source.as_ref())?;
        let mut sources = bound.record.sources.clone();
        sources.retain(|source| {
            selector
                .source
                .as_ref()
                .is_none_or(|requested| requested == source)
                && self.settings.exclusion(source).is_none()
        });
        if sources.is_empty() {
            return Err(Cause::NoPermittedSource(bound.record.environment_id));
        }
        let request = PackageRequest {
            repository: selector.repository.clone(),
            name: selector.name.clone(),
            version: selector.version.clone(),
            sources,
        };
        Ok((bound, request))
    }

    /// Finds the environment that the settings name or, without one, the only one that fits.
    fn bind(&self, source: Option<&SourceId>) -> Result<Bound<'a>, Cause> {
        let (mut known, mut unanswered) = (Vec::new(), None);
        for &backend in self.backends {
            match backend.environments() {
                Ok(records) => {
                    known.extend(records.into_iter().map(|record| Bound { backend, record }))
                }
                Err(failure) => {
                    unanswered.get_or_insert(Cause::Backend {
                        backend: backend.id().clone(),
                        failure,
                    });
                }
            }
        }
        let serves =
            |bound: &Bound| source.is_none_or(|source| bound.record.sources.contains(source));
        let scope = &self.settings.scope;

        if let Some(named) = &self.settings.environment {
            let mut matches = known
                .iter()
                .filter(|bound| bound.record.environment_id == named.value);
            let found = matches.next();
            if let Some(duplicate) = matches.next() {
                return Err(Cause::Backend {
                    backend: duplicate.backend.id().clone(),
                    failure: BackendFailure::Unknown(StateCode::new("duplicate-environment-id")),
                });
            }
            let Some(found) = found else {
                // A backend that did not answer may own it, so its absence is not established.
                return Err(unanswered.unwrap_or(Cause::UnknownEnvironment(named.value.clone())));
            };
            // Environment and scope can disagree. The one from the stronger layer counts.
            let in_scope = found.record.owner.scope() == scope.value;
            let strength = named.origin.layer.cmp(&scope.origin.layer);
            if !in_scope && strength == Ordering::Equal {
                return Err(Cause::ScopeConflict {
                    environment: named.value.clone(),
                    scope: scope.value,
                    scoped_by: scope.origin.clone(),
                });
            }
            if in_scope || strength == Ordering::Greater {
                return match source {
                    Some(source) if !serves(found) => Err(Cause::SourceConflict {
                        requested: source.clone(),
                        environment: named.value.clone(),
                    }),
                    _ => Ok(found.clone()),
                };
            }
        }

        // The only match among the backends that answered may not be the only match there is.
        if let Some(cause) = unanswered {
            return Err(cause);
        }
        known.retain(serves);
        let in_scope = |bound: &Bound| bound.record.owner.scope() == scope.value;
        // Nobody chose the default scope, so it does not outweigh a source that somebody named.
        let is_chosen = scope.origin.layer != Layer::Default;
        if source.is_none() || is_chosen || known.iter().any(in_scope) {
            known.retain(in_scope);
        }
        match known.len() {
            0 => Err(Cause::NoEnvironment(scope.value)),
            1 => Ok(known.remove(0)),
            _ => Err(Cause::AmbiguousEnvironment(
                known
                    .into_iter()
                    .map(|bound| bound.record.environment_id)
                    .collect(),
            )),
        }
    }
}

impl From<ChangeRequest> for Operation {
    fn from(change: ChangeRequest) -> Self {
        match change {
            ChangeRequest::Install => Self::Install,
            ChangeRequest::Remove => Self::Remove,
            ChangeRequest::Update => Self::Update,
            ChangeRequest::Repair => Self::Repair,
        }
    }
}

/// The request limits the sources. A backend that ignores the limit is not trusted.
fn check_sources<'c>(
    mut found: impl Iterator<Item = &'c PackageCandidate>,
    request: &PackageRequest,
) -> Result<(), BackendFailure> {
    if found.all(|candidate| request.sources.contains(&candidate.source_id)) {
        Ok(())
    } else {
        Err(BackendFailure::Unknown(StateCode::new(
            "unrequested-source",
        )))
    }
}

impl Bound<'_> {
    /// Whether it is a root on the kernel of a host whose packages another backend has.
    fn is_guest(&self) -> bool {
        self.record.userland.is_some()
    }

    fn dispatch<T>(
        &self,
        operation: Operation,
        capability: Capability,
        call: impl FnOnce(&Target) -> Result<T, BackendFailure>,
    ) -> Result<Answer<T>, Error> {
        let target = Target::bind(self.backend.id(), &self.record);
        let result = self
            .backend
            .capabilities(&target)
            .and_then(|supported| {
                if supported.contains(&capability) {
                    call(&target)
                } else {
                    Err(BackendFailure::Unsupported)
                }
            })
            .map_err(|failure| match failure {
                BackendFailure::Unsupported => Cause::MissingCapability {
                    backend: self.backend.id().clone(),
                    capability,
                },
                BackendFailure::Stale(components) => Cause::StalePlan(components),
                failure => Cause::Backend {
                    backend: self.backend.id().clone(),
                    failure,
                },
            });
        let identity = target.identity().clone();
        match result {
            Ok(value) => Ok(Answer {
                target: identity,
                value,
            }),
            Err(cause) => Err(Error {
                cause: Box::new(cause),
                operation: Some(operation),
                target: Some(Box::new(identity)),
            }),
        }
    }
}

/// What is left when the package manager of a root cannot finish its own work.
const OTHER_WAYS: &str = "other ways are `scud rollback` with the ID of the operation, if it has a \
    checkpoint, and `scud env rebuild`. Both keep /home";

/// New packages that others need and that make no sense in an environment.
fn host_only(actions: &[Action]) -> Vec<Blocker> {
    let new = actions.iter().filter(|one| one.effect == Effect::Install);
    new.filter_map(|action| {
        let component = HostComponent::of(&action.name)?;
        Some(Blocker {
            code: BlockerCode::HostOnly,
            message: format!("it needs {}, which is {component}", action.name),
        })
    })
    .collect()
}
