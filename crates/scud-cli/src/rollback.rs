//! `scud rollback`: back to the checkpoint that was taken before an operation.
//!
//! The environment gets a new root that is made from the checkpoint. Nothing in the old one, in
//! `/home` or in a shared directory is changed.

use std::env;

use scud_core::{
    Cause, Checkpoint, CheckpointId, Difference, EffectiveSettings, Envelope, Environment,
    EnvironmentId, EnvironmentPayload, Error, Generation, LostOperation, NoRecovery, Operation,
    OutcomeState, Owner, Receipt, Recovery, RootGeneration, RootState, Router, Timestamp,
    differences,
};
use scud_runtime::{Environments, Order};
use scud_store::{EnvironmentRegistry, Place};

use crate::{
    Arguments, Context, VERSION, change,
    environments::{self, Done, Finder, Result, TargetArguments},
};

/// `scud rollback`
#[derive(clap::Args)]
pub struct RollbackArguments {
    /// The operation to take back, as `scud history` shows it, or the ID of a checkpoint.
    #[arg(value_name = "OPERATION")]
    reference: String,
    /// Go on only if this is still the current generation of the environment.
    #[arg(long, value_name = "NUMBER")]
    generation: Option<u64>,
    #[arg(long)]
    yes: bool,
    /// Repeating a command with the same ID goes back only once.
    #[arg(long, value_name = "ID")]
    request: Option<String>,
}

pub fn run(
    asked: &RollbackArguments,
    settings: &EffectiveSettings,
    arguments: &Arguments,
    context: &Context,
    progress: &mut dyn FnMut(&str),
) -> std::result::Result<Envelope, Error> {
    let done = go_back(asked, settings, arguments, context, progress);
    environments::finished(Operation::Rollback, done)
}

fn go_back(
    asked: &RollbackArguments,
    settings: &EffectiveSettings,
    arguments: &Arguments,
    context: &Context,
    progress: &mut dyn FnMut(&str),
) -> Result<Done> {
    let mut receipts = Vec::new();
    for records in change::records(context) {
        let entries = records.journal.entries();
        let entries = entries.map_err(|error| Cause::Journal(error.to_string()))?;
        receipts.extend(entries.into_iter().map(|entry| entry.receipt));
    }
    receipts.sort_by(|one, other| one.started_at.cmp(&other.started_at));
    let named = checkpoint_of(&asked.reference, &receipts)?;

    let foreign = environments::foreign(arguments, context)?;
    let owner = Owner::User { uid: foreign.uid };
    let registry = EnvironmentRegistry::new(&foreign.user_records, owner, VERSION);
    let (environment, id) = match named {
        Some(named) => named,
        None => {
            let views = registry.read()?.views();
            let mut all = views.iter().flat_map(|view| {
                let own = view.environment.checkpoints.iter();
                own.map(|one| (view.environment.environment_id.clone(), one.id.clone()))
            });
            let found = all.find(|(_, id)| id.as_str() == asked.reference);
            found.ok_or_else(|| Cause::UnknownOperation(asked.reference.clone()))?
        }
    };
    let environments = Environments {
        registry: &registry,
        runtime: foreign.runtime,
        images: foreign.images,
        now: &|| Timestamp::from((context.now)()),
    };
    let request_id = environments::request_id(asked.request.as_deref())?;
    if asked.yes {
        let snapshot = registry.read()?;
        let mut roots = snapshot.environment(&environment)?.generations.iter();
        // It names the generation that it has already replaced.
        let is_repeated = |root: &RootGeneration| {
            (&root.request_id, root.restored_from.as_ref()) == (&request_id, Some(&id))
        };
        if roots.any(is_repeated) {
            let built = environments.earlier(&environment, &request_id, Vec::new())?;
            return Ok(Done::changed(
                built.environment,
                built.transitions,
                None,
                built.leftovers,
            ));
        }
    }
    let finder = Finder {
        foreign,
        registry: &registry,
        scope: environments::scope(settings),
    };
    let view = finder.own(&TargetArguments {
        reference: environment.to_string(),
        generation: asked.generation,
    })?;
    let (_, checkpoint) = environments.restorable(&environment, &id)?;
    let root = view.environment.root();
    environments::permitted(settings, &root.distribution)?;
    foreign
        .images
        .select(&root.distribution, &root.release, &root.arch)?;
    // The new root sees the same directories or is not built.
    environments::sharing(foreign, &registry)?.renew(&root.shares)?;
    // Somebody can still find out how that one ended, but not once another root is in place. If
    // the root is gone, nobody can any more.
    let is_here = environments
        .observe([(&environment, root)])
        .iter()
        .any(|seen| seen.state != RootState::Missing);
    let mut open = receipts.iter().filter(|receipt| {
        receipt.is_unresolved() && receipt.plan.target.environment_id == environment
    });
    if let Some(open) = open.next().filter(|_| is_here) {
        let id = open.operation_id.clone().unwrap_or_default();
        return Err(Cause::Unresolved(id));
    }
    let target = view.identity();
    if asked.yes {
        let built = environments.build(
            &Order {
                request_id,
                place: Place::Successor(target),
                distribution: root.distribution.clone(),
                release: root.release.clone(),
                arch: env::consts::ARCH.to_owned(),
                shares: root.shares.clone(),
                restore: Some(id),
            },
            progress,
        )?;
        return Ok(Done::changed(
            built.environment,
            built.transitions,
            None,
            built.leftovers,
        ));
    }
    let router = Router::new(context.backends, settings);
    let known = router.identify(&environment).ok().flatten();
    let installed = known.and_then(|now| {
        router
            .inventory_of(&now, Operation::Rollback, progress)
            .ok()
    });
    let shared = root.shares.iter().map(|share| share.source.clone());
    let volumes = view.environment.data_volumes.iter().cloned();
    let payload = EnvironmentPayload::RollbackPreview {
        checkpoint: id,
        packages: installed.map(|now| differences(&now, &checkpoint.inventory)),
        lost: lost(&view.environment, &checkpoint, &receipts),
        kept_root: root.root.clone(),
        kept_data: volumes.chain(shared).collect(),
        environment: Box::new(view),
    };
    Ok(Done::new(Some(target), payload))
}

/// The checkpoint that was taken before an operation. `None` if there is no such operation.
fn checkpoint_of(
    reference: &str,
    receipts: &[Receipt],
) -> Result<Option<(EnvironmentId, CheckpointId)>> {
    let mut receipts = receipts.iter();
    let is_named = |receipt: &&Receipt| receipt.operation_id.as_deref() == Some(reference);
    let Some(receipt) = receipts.find(is_named) else {
        return Ok(None);
    };
    let target = &receipt.plan.target;
    let reason = match &receipt.recovery {
        Some(Recovery::Checkpoint { id: Some(id), .. }) => {
            return Ok(Some((target.environment_id.clone(), id.clone())));
        }
        _ if target.owner == Owner::System => Some(NoRecovery::NativeHost),
        Some(Recovery::None { reason }) => Some(*reason),
        _ => None,
    };
    Err(Cause::NoWayBack {
        operation: reference.to_owned(),
        reason,
    })
}

/// The operations that the current root has and the checkpoint has not, oldest first.
fn lost(
    environment: &Environment,
    checkpoint: &Checkpoint,
    receipts: &[Receipt],
) -> Vec<LostOperation> {
    // A root has what was done in it, and what its own checkpoint had.
    let mut parts: Vec<(Generation, Option<&Timestamp>)> = Vec::new();
    let mut next = environment.current.map(|current| (current, None));
    while let Some((generation, until)) = next {
        parts.push((generation, until));
        let root = environment.generation(generation);
        let origin = root.and_then(|root| root.restored_from.as_ref());
        next = origin
            .filter(|_| generation != checkpoint.generation)
            .and_then(|origin| environment.checkpoint(origin))
            .map(|origin| (origin.generation, Some(&origin.taken_at)));
    }
    let is_lost = |receipt: &&Receipt| {
        let target = &receipt.plan.target;
        let state = receipt.outcome.as_ref().map(|outcome| outcome.state);
        let is_change = !matches!(
            state,
            Some(OutcomeState::Unchanged | OutcomeState::NotApplied)
        );
        let at = &receipt.started_at;
        let in_root = parts.iter().any(|(generation, until)| {
            target.generation == Some(*generation)
                && until.is_none_or(|until| at < until)
                && (*generation != checkpoint.generation || *at >= checkpoint.taken_at)
        });
        target.environment_id == environment.environment_id && is_change && in_root
    };
    let lost = receipts.iter().filter(is_lost);
    lost.map(|receipt| LostOperation {
        operation_id: receipt.operation_id.clone().unwrap_or_default(),
        change: receipt.plan.change,
        package: receipt.plan.package.clone(),
        started_at: receipt.started_at.clone(),
    })
    .collect()
}

/// The text for people.
pub fn lines(payload: &EnvironmentPayload) -> Vec<String> {
    let EnvironmentPayload::RollbackPreview {
        environment,
        checkpoint: id,
        packages,
        lost,
        kept_root,
        kept_data,
    } = payload
    else {
        return Vec::new();
    };
    let mut lines = vec![environments::summary(environment)];
    if let Some(checkpoint) = environment.environment.checkpoint(id) {
        lines.push(format!(
            "  would go back to {}, with {} packages, in a new generation",
            checkpoint.taken_at,
            checkpoint.inventory.len()
        ));
    }
    match packages {
        None => lines.push(
            "  what is installed now cannot be read, so nobody knows which packages would differ"
                .to_owned(),
        ),
        Some(packages) if packages.is_empty() => {
            lines.push("  its packages would be the same".to_owned());
        }
        Some(packages) => lines.extend(packages.iter().map(package_line)),
    }
    lines.extend(lost.iter().map(|operation| {
        let package = operation.package.as_ref();
        format!(
            "  taken back: {}{}, operation {} at {}",
            operation.change,
            package.map_or_else(String::new, |name| format!(" {name}")),
            operation.operation_id,
            operation.started_at
        )
    }));
    let kept = kept_data.iter();
    lines.extend(kept.map(|data| format!("  stays as it is now: {data}")));
    lines.push(format!(
        "  files outside of those that are newer than the checkpoint are only in the old root, \
         which stays: {kept_root}"
    ));
    let current = environment.environment.current;
    let generation = current.map_or_else(String::new, |now| format!(" --generation {}", now.0));
    lines.push(format!(
        "Nothing was changed. To do exactly this: scud rollback {id}{generation} --yes"
    ));
    lines
}

fn package_line(difference: &Difference) -> String {
    let package = difference.before.as_ref().or(difference.after.as_ref());
    let name = package.map_or("", |package| package.name.as_str());
    let version = |package: &Option<scud_core::InstalledPackage>| {
        package.as_ref().map_or_else(
            || "absent".to_owned(),
            |package| format!("{} {}", package.version_raw, package.reason),
        )
    };
    format!(
        "  {name}: {} -> {}",
        version(&difference.before),
        version(&difference.after)
    )
}
