//! `scud why` and `scud release`: who asked for a package, and what else keeps it.

use std::collections::BTreeSet;

use scud_core::{
    Blocker, BlockerCode, Cause, ChangeRequest, Dependent, Envelope, EnvironmentId, Error, Export,
    ExportError, InstalledPackage, Intent, KeptData, Operation, OutcomeState, PackageSelector,
    Payload, Plan, Receipt, Release, Removal, Requester, Retention, Router, TargetIdentity,
    Timestamp,
};
use scud_store::StoreError;

use crate::{
    Context,
    change::{Records, records_of},
    exports,
};

type Progress<'p> = &'p mut dyn FnMut(&str);

fn unusable(error: &StoreError) -> Cause {
    Cause::Journal(error.to_string())
}

/// Every request for a package of this environment.
fn of_package(
    records: &Records,
    environment: &EnvironmentId,
    name: &str,
) -> Result<Vec<Intent>, Cause> {
    let mut all = records.intents.read().map_err(|error| unusable(&error))?;
    all.retain(|intent| intent.is_about(environment, name));
    Ok(all)
}

/// Why a removal for one requester has to wait: somebody else wants the package too.
pub fn blockers(
    plan: &Plan,
    selector: &PackageSelector,
    requester: &Requester,
    context: &Context,
) -> Result<Vec<Blocker>, Cause> {
    let records = records_of(&plan.target, context);
    let environment = &plan.target.environment_id;
    let others = of_package(&records, environment, selector.name.as_str())?;
    let others = others
        .into_iter()
        .filter(|intent| intent.requester != *requester);
    Ok(others
        .map(|intent| Blocker {
            code: BlockerCode::StillRequested,
            message: format!(
                "{} asked for {}; `scud release {} --for {} --env {environment}` takes that back",
                intent.requester, intent.name, intent.name, intent.requester
            ),
        })
        .collect())
}

/// What a removal means besides the packages that go away.
pub fn removal(plan: &Plan, context: &Context) -> Result<Option<Box<Removal>>, Cause> {
    if plan.change != ChangeRequest::Remove {
        return Ok(None);
    }
    let records = records_of(&plan.target, context);
    let environment = &plan.target.environment_id;
    let (mut intents, mut leading) = (Vec::new(), Vec::new());
    let known = exports::all(context)?;
    let mut kept_data = Vec::new();
    for action in &plan.proposal.actions {
        intents.extend(of_package(&records, environment, &action.name)?);
        leading.extend(
            known
                .iter()
                .filter(|export| is_provider(export, environment, &action.name))
                .cloned(),
        );
    }
    let leftovers = plan.proposal.leftovers.as_ref();
    let files = leftovers.and_then(|leftovers| leftovers.kept_configuration.as_ref());
    let package = plan.proposal.actions.first().map(|action| &action.name);
    kept_data.extend(files.into_iter().flatten().map(|path| KeptData {
        path: path.clone(),
        owner: package.cloned(),
        may_be_purged: true,
    }));
    // The programs of a root keep their data there, and nothing says which file is whose.
    if plan.target.owner.scope() == scud_core::Scope::User {
        kept_data.push(KeptData {
            path: "/home".to_owned(),
            owner: None,
            may_be_purged: false,
        });
    }
    Ok(Some(Box::new(Removal {
        intents,
        exports: leading,
        kept_data,
    })))
}

fn is_provider(export: &Export, environment: &EnvironmentId, name: &str) -> bool {
    export.provider.environment_id == *environment && export.provider.package == name
}

/// Brings the requests up to date once the outcome of an operation is known. An outcome that is
/// not a success drops nothing.
pub fn settle(
    receipt: &Receipt,
    installed: &[InstalledPackage],
    context: &Context,
) -> Result<(), StoreError> {
    let Some(outcome) = &receipt.outcome else {
        return Ok(());
    };
    let is_done = matches!(
        outcome.state,
        OutcomeState::Succeeded | OutcomeState::Unchanged
    );
    let records = records_of(&receipt.plan.target, context);
    if !is_done || !records.is_writable {
        return Ok(());
    }
    let environment = &receipt.plan.target.environment_id;
    match (
        receipt.plan.change,
        &receipt.requester,
        &receipt.plan.package,
    ) {
        (ChangeRequest::Install, Some(requester), Some(requested)) => {
            let Ok(selector) = requested.parse::<PackageSelector>() else {
                return Ok(());
            };
            let mut found = installed.iter();
            let Some(instance) = found.find(|one| one.name == selector.name.as_str()) else {
                return Ok(());
            };
            let intent = Intent {
                requester: requester.clone(),
                environment_id: environment.clone(),
                name: instance.name.clone(),
                requested: requested.clone(),
                requested_at: outcome.observed_at.clone(),
                instance: instance.clone(),
                missing_since: None,
            };
            records.intents.edit(|all| {
                match all.iter_mut().find(|known| known.is_same(&intent)) {
                    // Asking again is still one request, about what was asked for last.
                    Some(known) => {
                        *known = Intent {
                            requested_at: known.requested_at.clone(),
                            ..intent
                        }
                    }
                    None => all.push(intent),
                }
                Ok(())
            })
        }
        (ChangeRequest::Remove, ..) => {
            let gone: BTreeSet<_> = outcome
                .changes
                .iter()
                .filter(|change| change.after.is_none())
                .filter_map(|change| Some(&change.before.as_ref()?.name))
                .collect();
            records.intents.edit(|all| {
                all.retain(|intent| {
                    intent.environment_id != *environment || !gone.contains(&intent.name)
                });
                Ok(())
            })
        }
        _ => Ok(()),
    }
}

/// Compares the requests of an environment with what is installed. A package that is gone leaves
/// its requests open, and nothing is installed again for them.
pub fn observe(
    target: &TargetIdentity,
    installed: &[InstalledPackage],
    now: &Timestamp,
    context: &Context,
) -> Result<Vec<Intent>, StoreError> {
    let records = records_of(target, context);
    let look = |intent: &mut Intent| match installed.iter().find(|one| one.name == intent.name) {
        Some(instance) => {
            intent.instance = instance.clone();
            intent.missing_since = None;
        }
        None => {
            intent.missing_since.get_or_insert_with(|| now.clone());
        }
    };
    let own = |all: &mut Vec<Intent>| {
        let own = |intent: &&mut Intent| intent.environment_id == target.environment_id;
        all.iter_mut().filter(own).for_each(look);
        let own = |intent: &&Intent| intent.environment_id == target.environment_id;
        Ok(all.iter().filter(own).cloned().collect())
    };
    let mut all = records.intents.read()?;
    if records.is_writable && !all.is_empty() {
        records.intents.edit(own)
    } else {
        own(&mut all)
    }
}

/// Everything that keeps a package.
fn retention(
    target: &TargetIdentity,
    package: InstalledPackage,
    operation: Operation,
    router: &Router,
    context: &Context,
    progress: Progress,
) -> Result<Retention, Error> {
    let failed = |cause: Cause| Error::new(cause, Some(operation));
    let records = records_of(target, context);
    let environment = &target.environment_id;
    let name = package.name.clone();
    let intents = of_package(&records, environment, &name).map_err(failed)?;
    let entries = records.journal.entries();
    let entries = entries.map_err(|error| failed(unusable(&error)))?;
    let mut installed_by = None;
    for entry in entries {
        let receipt = entry.receipt;
        if receipt.plan.target.environment_id != *environment {
            continue;
        }
        for change in receipt.outcome.iter().flat_map(|outcome| &outcome.changes) {
            match (&change.before, &change.after) {
                (None, Some(after)) if after.name == name => {
                    installed_by.clone_from(&receipt.operation_id);
                }
                (Some(before), None) if before.name == name => installed_by = None,
                _ => {}
            }
        }
    }
    let known = exports::all(context).map_err(failed)?;
    // A backend that cannot say it leaves the question open, and the answer shows that.
    let required_by = match router.dependents(target, operation, progress) {
        Ok(graph) => {
            let installed = router.inventory_of(target, operation, progress)?;
            let all = records.intents.read();
            let all = all.map_err(|error| failed(unusable(&error)))?;
            Some(chain(&name, &graph, &installed, &all, environment))
        }
        Err(error) => {
            progress(&error.to_string());
            None
        }
    };
    Ok(Retention {
        environment_id: environment.clone(),
        package,
        intents,
        installed_by,
        required_by,
        exports: known
            .into_iter()
            .filter(|export| is_provider(export, environment, &name))
            .collect(),
        reasons: Vec::new(),
    }
    .judge())
}

/// Everything that needs a package, nearest first and each once.
fn chain(
    name: &str,
    graph: &std::collections::BTreeMap<String, Vec<String>>,
    installed: &[InstalledPackage],
    intents: &[Intent],
    environment: &EnvironmentId,
) -> Vec<Dependent> {
    let mut found: Vec<Dependent> = Vec::new();
    let mut seen = BTreeSet::from([name.to_owned()]);
    let mut next = vec![name.to_owned()];
    while !next.is_empty() {
        let mut after = Vec::new();
        for needs in next {
            for dependent in graph.get(&needs).into_iter().flatten() {
                if !seen.insert(dependent.clone()) {
                    continue;
                }
                let mut own = installed.iter();
                let own = own.find(|package| package.name == *dependent);
                found.push(Dependent {
                    name: dependent.clone(),
                    reason: own.map_or(scud_core::InstallReason::Unknown, |own| own.reason),
                    needs: needs.clone(),
                    requesters: intents
                        .iter()
                        .filter(|intent| intent.is_about(environment, dependent))
                        .map(|intent| intent.requester.clone())
                        .collect(),
                });
                after.push(dependent.clone());
            }
        }
        next = after;
    }
    found
}

/// Explains why a package stays. It changes nothing.
pub fn why(
    selector: &PackageSelector,
    router: &Router,
    context: &Context,
    progress: Progress,
) -> Result<Envelope, Error> {
    let operation = Operation::Why;
    let answer = router.installed(selector, operation, progress)?;
    let target = answer.target;
    let Some(package) = answer.value else {
        return Err(missing(selector, target, operation));
    };
    let retention = retention(&target, package, operation, router, context, progress)?;
    let payload = Payload::Retention {
        retention: Box::new(retention),
    };
    Ok(Envelope::success(operation, Some(target), payload))
}

pub fn missing(selector: &PackageSelector, target: TargetIdentity, operation: Operation) -> Error {
    let cause = ExportError::NotInstalled {
        package: selector.name.to_string(),
        environment: target.environment_id.clone(),
    };
    Error {
        target: Some(Box::new(target)),
        ..Error::new(cause, Some(operation))
    }
}

/// Takes one request back. The package stays, whoever is left: removing it is a change of its own
/// with a plan and an approval.
pub fn release(
    selector: &PackageSelector,
    requester: &Requester,
    dry_run: bool,
    router: &Router,
    context: &Context,
    progress: Progress,
) -> Result<Envelope, Error> {
    let operation = Operation::Release;
    let answer = router.installed(selector, operation, progress)?;
    let target = answer.target;
    let failed = |cause: Cause| Error {
        target: Some(Box::new(target.clone())),
        ..Error::new(cause, Some(operation))
    };
    let records = records_of(&target, context);
    if !dry_run && !records.is_writable {
        return Err(failed(Cause::RootRequired));
    }
    let environment = &target.environment_id;
    let name = selector.name.as_str();
    let all = of_package(&records, environment, name).map_err(failed)?;
    let mut own = all
        .into_iter()
        .filter(|intent| intent.requester == *requester);
    let released = own.next().ok_or_else(|| {
        failed(Cause::NoSuchIntent {
            requester: requester.clone(),
            package: selector.name.clone(),
            environment: environment.clone(),
        })
    })?;
    if !dry_run {
        let dropped = records.intents.edit(|all| {
            all.retain(|intent| !intent.is_same(&released));
            Ok::<_, StoreError>(())
        });
        dropped.map_err(|error| failed(unusable(&error)))?;
    }
    let retention = match answer.value {
        Some(package) => {
            let mut kept = retention(&target, package, operation, router, context, progress)?;
            kept.intents.retain(|intent| !intent.is_same(&released));
            Some(kept.judge())
        }
        None => None,
    };
    let release = Box::new(Release {
        applied: !dry_run,
        released,
        retention,
    });
    let payload = Payload::Release { release };
    Ok(Envelope::success(operation, Some(target), payload))
}

/// The text for people.
pub fn retention_lines(retention: &Retention) -> Vec<String> {
    let environment = &retention.environment_id;
    let package = &retention.package;
    let mut lines = vec![format!(
        "{} {} in {environment}, for its package manager {}",
        package.name, package.version_raw, package.reason
    )];
    for intent in &retention.intents {
        lines.push(format!(
            "  {} asked for `{}` at {}",
            intent.requester, intent.requested, intent.requested_at
        ));
    }
    lines.push(match &retention.installed_by {
        Some(operation) => format!("  installed by operation {operation}"),
        None => "  installed outside Scud, so Scud does not give it up".to_owned(),
    });
    match &retention.required_by {
        None => lines.push("  what needs it is unknown".to_owned()),
        Some(dependents) => lines.extend(dependents.iter().map(|dependent| {
            let requesters: Vec<_> = dependent
                .requesters
                .iter()
                .map(ToString::to_string)
                .collect();
            let asked = match requesters.is_empty() {
                true => String::new(),
                false => format!(", asked for by {}", requesters.join(", ")),
            };
            format!(
                "  {} needs {} ({}{asked})",
                dependent.name, dependent.needs, dependent.reason
            )
        })),
    }
    for export in &retention.exports {
        lines.push(format!("  the {} {} starts it", export.kind, export.name));
    }
    if retention.reasons.is_empty() {
        lines.push(format!(
            "Nobody needs it any more. `scud remove {} --env {environment}` shows what its removal \
             would do.",
            package.name
        ));
    }
    lines
}

pub fn release_lines(release: &Release) -> Vec<String> {
    let what = match release.applied {
        true => "Took back",
        false => "Would take back",
    };
    let released = &release.released;
    let mut lines = vec![format!(
        "{what} the request of {} for {} in {}. No package was changed.",
        released.requester, released.name, released.environment_id
    )];
    match &release.retention {
        Some(retention) => lines.extend(retention_lines(retention)),
        None => lines.push("The package is not installed any more.".to_owned()),
    }
    lines
}

pub fn removal_lines(removal: &Removal) -> Vec<String> {
    let mut lines = Vec::new();
    lines.extend(removal.intents.iter().map(|intent| {
        format!(
            "Ends the request of {} for {}",
            intent.requester, intent.name
        )
    }));
    lines.extend(
        removal
            .exports
            .iter()
            .map(|export| format!("Removes the {} {}", export.kind, export.name)),
    );
    lines.extend(removal.kept_data.iter().map(|kept| match &kept.owner {
        Some(owner) => format!(
            "Keeps {} of {owner}; whether to delete it is another decision",
            kept.path
        ),
        None => format!(
            "Keeps {}; nobody recorded whose data it is, so Scud never proposes to delete it",
            kept.path
        ),
    }));
    lines
}
