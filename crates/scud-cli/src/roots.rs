//! `scud update --all`: every environment of the user and the host, one after the other. Each is a
//! change of its own with its own plan, approval and record. `docs/decisions/scud-txn-006.md` says
//! why there is nothing over all of them.

use std::collections::BTreeMap;

use scud_core::{
    Cause, ChangeRequest, Diagnostic, Domain, EffectiveSettings, Envelope, EnvironmentError,
    EnvironmentState, EnvironmentView, Error, Operation, Owner, Payload, PlanId, Retry,
    RootResults, Router, Scope, Severity, Status, TargetIdentity,
};
use scud_store::EnvironmentRegistry;

use crate::{Context, VERSION, change};

type Progress<'p> = &'p mut dyn FnMut(&str);

/// One place whose packages an update is about.
enum Root {
    Known(TargetIdentity),
    /// It exists, and no package manager can use it now.
    Unusable(TargetIdentity, EnvironmentState),
    /// Something that knows of roots did not say of which.
    Unseen(Cause),
}

fn registry(context: &Context) -> Option<EnvironmentRegistry> {
    let foreign = context.foreign.as_ref()?;
    let owner = Owner::User { uid: foreign.uid };
    Some(EnvironmentRegistry::new(
        &foreign.user_records,
        owner,
        VERSION,
    ))
}

/// Every environment that Scud has a record of, also one that is gone.
pub fn recorded(context: &Context) -> Result<Vec<EnvironmentView>, EnvironmentError> {
    let read = |registry: EnvironmentRegistry| Ok(registry.read()?.views());
    registry(context).map_or(Ok(Vec::new()), read)
}

/// The environments that the user has. One that failed never was one, and one that was removed is
/// none any more.
pub fn environments(context: &Context) -> Result<Vec<EnvironmentView>, EnvironmentError> {
    let mut views = recorded(context)?;
    let gone = [EnvironmentState::Failed, EnvironmentState::Removed];
    views.retain(|view| !gone.contains(&view.state));
    Ok(views)
}

/// First the environments by their ID, then the host.
fn all(context: &Context) -> Vec<Root> {
    let mut unseen = Vec::new();
    let mut found = BTreeMap::new();
    match environments(context) {
        Ok(views) => found.extend(views.iter().map(|view| {
            let identity = view.identity();
            let place = (false, identity.environment_id.clone());
            (place, Root::Unusable(identity, view.state))
        })),
        Err(error) => unseen.push(Root::Unseen(error.into())),
    }
    let is_readable = unseen.is_empty();
    for backend in context.backends {
        match backend.environments() {
            Ok(records) => found.extend(records.into_iter().map(|record| {
                let is_host = record.owner == Owner::System;
                let identity = TargetIdentity {
                    environment_id: record.environment_id,
                    name: record.name,
                    backend: backend.id().clone(),
                    owner: record.owner,
                    generation: record.generation,
                };
                let place = (is_host, identity.environment_id.clone());
                (place, Root::Known(identity))
            })),
            // The same record is behind this, and it is named already.
            Err(_) if !is_readable => {}
            Err(failure) => unseen.push(Root::Unseen(Cause::Backend {
                backend: backend.id().clone(),
                failure,
            })),
        }
    }
    unseen.into_iter().chain(found.into_values()).collect()
}

pub fn update(
    options: &change::ChangeOptions,
    no_checkpoint: bool,
    json: bool,
    settings: &EffectiveSettings,
    context: &Context,
    progress: Progress,
) -> Result<Envelope, Error> {
    let operation = Operation::Update;
    let all = all(context);
    if all.is_empty() {
        let cause = Cause::NoEnvironment(Scope::User);
        return Err(Error::new(cause, Some(operation)));
    }
    let options = options.of_several();
    let mut roots = Vec::new();
    for (index, root) in all.iter().enumerate() {
        let refusal = |cause, target: Option<&TargetIdentity>| {
            Envelope::failure(&Error {
                target: target.cloned().map(Box::new),
                ..Error::new(cause, Some(operation))
            })
        };
        // From the first turn on, an interruption ends no change that has begun. `change` looks at
        // it again until the change begins.
        let is_interrupted = (context.interrupted)();
        roots.push(match root {
            Root::Unseen(cause) => refusal(cause.clone(), None),
            Root::Known(target) | Root::Unusable(target, _) if is_interrupted => {
                refusal(Cause::NotStarted, Some(target))
            }
            Root::Unusable(target, state) => {
                let cause = EnvironmentError::NotReady {
                    environment: target.environment_id.clone(),
                    state: *state,
                };
                refusal(cause.into(), Some(target))
            }
            Root::Known(target) => {
                progress(&format!(
                    "{} of {}: {} ({})",
                    index + 1,
                    all.len(),
                    target.name,
                    target.environment_id
                ));
                let result = one(
                    target,
                    &options,
                    no_checkpoint,
                    json,
                    settings,
                    context,
                    progress,
                );
                // Nobody uses this root any more while the others have their turn.
                context.backends.iter().for_each(|backend| backend.leave());
                result.unwrap_or_else(|error| {
                    refusal(
                        *error.cause,
                        Some(error.target.as_deref().unwrap_or(target)),
                    )
                })
            }
        });
    }
    let results = RootResults {
        owner_uid: context.actor_uid,
        roots,
    };
    let mut envelope = Envelope {
        status: results.status(),
        ..Envelope::success(operation, None, Payload::Roots(results.clone()))
    };
    envelope.diagnostics = summary(&results).into_iter().collect();
    envelope
        .diagnostics
        .extend(unmatched(options.plans(), &results));
    Ok(envelope)
}

fn one(
    target: &TargetIdentity,
    options: &change::ChangeOptions,
    no_checkpoint: bool,
    json: bool,
    settings: &EffectiveSettings,
    context: &Context,
    progress: Progress,
) -> Result<Envelope, Error> {
    let settings = settings.clone().within(target.environment_id.clone());
    let request = change::Request {
        change: ChangeRequest::Update,
        package: None,
        requester: None,
        asked: &change::asked(None, &settings),
        chosen: None,
        no_checkpoint,
    };
    let router = Router::new(context.backends, &settings);
    change::answer_or_run(&request, options, json, &router, context, progress)
}

/// The plan that the result of a root is about.
fn plan_of(root: &Envelope) -> Option<&PlanId> {
    match &root.payload {
        Some(Payload::Plan { plan, .. }) => Some(&plan.id),
        Some(Payload::Receipt { receipt, .. }) => Some(&receipt.plan.id),
        _ => None,
    }
}

/// Plans that the command named and no root has now. As long as one root has shown no plan, for
/// example because its turn did not come, they can be its own, and nobody knows whether they are
/// still current. The entry of that root says why.
fn unmatched(plans: &[PlanId], results: &RootResults) -> impl Iterator<Item = Diagnostic> {
    let known: Option<Vec<_>> = results.roots.iter().map(plan_of).collect();
    let is_other = move |plan: &&PlanId| known.as_ref().is_some_and(|known| !known.contains(plan));
    let others = plans.iter().filter(is_other);
    others.map(|plan| Diagnostic {
        severity: Severity::Warning,
        code: "stale-plan".to_owned(),
        domain: Domain::Request,
        retry: Retry::Never,
        message: format!("{plan} is the current plan of no root that was looked at"),
    })
}

/// Which roots are not as asked, if there are any.
fn summary(results: &RootResults) -> Option<Diagnostic> {
    let is_open = |root: &&Envelope| !matches!(root.status, Status::Success | Status::Unchanged);
    let open: Vec<_> = results.roots.iter().filter(is_open).collect();
    let reason = |root: &&Envelope| {
        let mut errors = root.diagnostics.iter();
        let error = errors.find(|found| found.severity == Severity::Error);
        let name = root.target.as_ref().map(|target| &target.name);
        format!(
            "{} ({})",
            name.map_or("unknown roots", String::as_str),
            error.map_or("unknown", |error| &error.code)
        )
    };
    let reasons: Vec<_> = open.iter().map(reason).collect();
    let mut all = open.iter().flat_map(|root| &root.diagnostics);
    (!open.is_empty()).then(|| Diagnostic {
        severity: Severity::Error,
        code: "not-every-root".to_owned(),
        domain: Domain::Target,
        retry: match all.any(|found| found.retry == Retry::AfterReconcile) {
            true => Retry::AfterReconcile,
            false => Retry::Safe,
        },
        message: format!(
            "{} of {} roots are not as asked: {}",
            open.len(),
            results.roots.len(),
            reasons.join(", ")
        ),
    })
}
