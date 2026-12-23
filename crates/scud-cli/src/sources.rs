//! `scud sources`: which sources there are, who trusts them and how old their metadata is.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

use scud_catalog::{Catalog, Review};
use scud_core::{
    BlockedChanges, Cause, ChangeRequest, EffectiveSettings, Envelope, EnvironmentId, Error,
    Operation, Payload, Router, SourceFailure, SourceId, SourceProblem, SourceReport, SourceReview,
    SourceSwitch, Status, Trust,
};

use crate::{Context, SourcesCommand, catalog::instance, change, human};

type Progress<'p> = &'p mut dyn FnMut(&str);

impl SourcesCommand {
    pub fn operation(&self) -> Operation {
        match self {
            Self::List => Operation::Sources,
            Self::Refresh { .. } => Operation::Refresh,
            Self::Approve { .. } => Operation::SourceApprove,
            Self::Disable { .. } => Operation::SourceDisable,
            Self::Enable { .. } => Operation::SourceEnable,
        }
    }
}

/// Where the metadata of sources and the decisions about them are.
pub fn directory(context: &Context) -> Option<PathBuf> {
    context.data.as_ref().map(|data| data.join("sources"))
}

/// Adds the user's own decisions to the settings, so that no request can get around them.
pub fn with_disabled(
    mut settings: EffectiveSettings,
    context: &Context,
) -> Result<EffectiveSettings, Cause> {
    if let Some(directory) = directory(context) {
        settings.disabled_sources = scud_catalog::disabled(&directory).map_err(Cause::Source)?;
    }
    Ok(settings)
}

/// `None` when the user has no directory for it, and no source is configured.
pub fn catalog<'a>(
    settings: &'a EffectiveSettings,
    native: &BTreeSet<SourceId>,
    directory: &'a Option<PathBuf>,
    context: &'a Context,
) -> Result<Option<Catalog<'a>>, Cause> {
    let Some(directory) = directory else {
        return if settings.configured_sources.is_empty() {
            Ok(None)
        } else {
            Err(no_directory())
        };
    };
    let now = (context.now)();
    Catalog::new(settings, native, directory, &context.programs, now).map(Some)
}

fn no_directory() -> Cause {
    Cause::Source(SourceFailure {
        code: SourceProblem::Local,
        message: "there is no directory for the metadata of sources; set HOME or XDG_DATA_HOME"
            .to_owned(),
    })
}

pub fn environments_of(
    source: &SourceId,
    environments: &[(EnvironmentId, BTreeSet<SourceId>)],
) -> Vec<EnvironmentId> {
    let serving = environments
        .iter()
        .filter(|(_, sources)| sources.contains(source));
    serving.map(|(id, _)| id.clone()).collect()
}

/// A source whose metadata and trust belong to an environment's own package manager.
pub fn native_report(
    source: &SourceId,
    backend: &str,
    settings: &EffectiveSettings,
    environments: &[(EnvironmentId, BTreeSet<SourceId>)],
) -> SourceReport {
    let trust = if settings.disabled_sources.contains_key(source) {
        Trust::Disabled
    } else if settings.exclusion(source).is_some() {
        Trust::Excluded
    } else {
        Trust::Native
    };
    SourceReport {
        source_id: source.clone(),
        ecosystem: backend.to_owned(),
        distribution: None,
        release: None,
        trust,
        policy_revision: None,
        approval: None,
        replaced: None,
        freshness: None,
        fetched_at: None,
        snapshot: None,
        last_attempt: None,
        environments: environments_of(source, environments),
    }
}

pub fn run(
    command: &SourcesCommand,
    settings: &EffectiveSettings,
    json: bool,
    context: &Context,
    progress: Progress,
) -> Result<Envelope, Error> {
    let operation = command.operation();
    let refused = |cause| Error::new(cause, Some(operation));
    let router = Router::new(context.backends, settings);
    let environments = router.environments();
    let native: BTreeMap<SourceId, String> = router.native_sources();
    let ids: BTreeSet<_> = native.keys().cloned().collect();
    let directory = directory(context);
    let catalog = catalog(settings, &ids, &directory, context).map_err(refused)?;
    let parse = |text: &str| {
        let id: SourceId = text
            .parse()
            .map_err(|error| refused(Cause::Identifier(error)))?;
        let mut configured = catalog.iter().flat_map(Catalog::ids);
        if native.contains_key(&id) || configured.any(|known| *known == id) {
            Ok(id)
        } else {
            Err(refused(Cause::UnknownSource(id)))
        }
    };
    let failed = |failure| refused(Cause::Source(failure));
    match command {
        SourcesCommand::List => {
            let mut sources: Vec<_> = native
                .iter()
                .map(|(id, backend)| native_report(id, backend, settings, &environments))
                .collect();
            for id in catalog.iter().flat_map(Catalog::ids) {
                let report = catalog.as_ref().and_then(|catalog| catalog.report(id));
                let mut report = report.expect("it is one of its own").map_err(failed)?;
                report.environments = environments_of(id, &environments);
                sources.push(report);
            }
            let payload = Payload::Sources { sources };
            Ok(Envelope::success(operation, None, payload))
        }
        SourcesCommand::Refresh { sources } => {
            let named: BTreeSet<_> = sources
                .iter()
                .map(|text| parse(text))
                .collect::<Result<_, _>>()?;
            refresh(&named, &ids, catalog.as_ref(), settings, context, progress)
        }
        SourcesCommand::Approve { source, policy } => {
            let id = parse(source)?;
            let configured = catalog.as_ref().and_then(|catalog| {
                let review = catalog.review(&id)?;
                Some((catalog, review))
            });
            let Some((catalog, review)) = configured else {
                let message = format!(
                    "`{id}` belongs to an environment, whose own package manager decides what it \
                     trusts"
                );
                return Err(refused(Cause::Arguments(message)));
            };
            let known = catalog.report(&id).expect("it was just reviewed");
            let known = known.map_err(failed)?;
            approve(
                catalog,
                review.map_err(failed)?,
                &known,
                policy.as_deref(),
                json,
                context,
            )
            .map_err(refused)
        }
        SourcesCommand::Disable { source, dry_run } => {
            let id = parse(source)?;
            let directory = directory.ok_or_else(|| refused(no_directory()))?;
            let mut change = SourceSwitch {
                enabled: false,
                applied: false,
                blocked: blocked(&id, &environments),
                dependants: dependants(&id, &environments, &router, operation),
                source_id: id.clone(),
            };
            let was_disabled = settings.disabled_sources.contains_key(&id);
            if !dry_run && !was_disabled {
                switch(&directory, &id, false, context).map_err(failed)?;
                change.applied = true;
            }
            Ok(switched(operation, change, was_disabled))
        }
        SourcesCommand::Enable { source } => {
            let id = parse(source)?;
            let directory = directory.ok_or_else(|| refused(no_directory()))?;
            let was_disabled = settings.disabled_sources.contains_key(&id);
            if was_disabled {
                switch(&directory, &id, true, context).map_err(failed)?;
            }
            let change = SourceSwitch {
                source_id: id,
                enabled: true,
                applied: was_disabled,
                blocked: Vec::new(),
                dependants: Some(Vec::new()),
            };
            Ok(switched(operation, change, !was_disabled))
        }
    }
}

fn switch(
    directory: &std::path::Path,
    id: &SourceId,
    enabled: bool,
    context: &Context,
) -> Result<(), SourceFailure> {
    let now = (context.now)();
    scud_catalog::switch(directory, id, enabled, context.actor_uid, now)
}

fn switched(operation: Operation, change: SourceSwitch, was_so: bool) -> Envelope {
    let switch = Box::new(change);
    Envelope {
        status: if was_so {
            Status::Unchanged
        } else {
            Status::Success
        },
        ..Envelope::success(operation, None, Payload::SourceSwitch { switch })
    }
}

/// What an environment that takes packages from the source cannot do without it. An update needs
/// all of its sources: it would be a partial one otherwise.
fn blocked(
    id: &SourceId,
    environments: &[(EnvironmentId, BTreeSet<SourceId>)],
) -> Vec<BlockedChanges> {
    environments_of(id, environments)
        .into_iter()
        .map(|environment_id| BlockedChanges {
            environment_id,
            changes: vec![ChangeRequest::Install, ChangeRequest::Update],
        })
        .collect()
}

fn dependants(
    id: &SourceId,
    environments: &[(EnvironmentId, BTreeSet<SourceId>)],
    router: &Router,
    operation: Operation,
) -> Option<Vec<scud_core::InstalledInstance>> {
    let mut found = Vec::new();
    for environment in environments_of(id, environments) {
        let packages = router.installed_in(&environment, Some(id), operation, &mut |_| {});
        let packages = packages.ok()?;
        found.extend(
            packages
                .iter()
                .map(|package| instance(&environment, package)),
        );
    }
    Some(found)
}

fn approve(
    catalog: &Catalog,
    review: Review,
    known: &SourceReport,
    revision: Option<&str>,
    json: bool,
    context: &Context,
) -> Result<Envelope, Cause> {
    let operation = Operation::SourceApprove;
    let Review {
        policy,
        fingerprints,
    } = review;
    let current = policy.revision();
    let mut review = Box::new(SourceReview {
        policy_revision: current.clone(),
        policy,
        keys: fingerprints,
        replaces: known.replaced.clone(),
        approved: known.approval.is_some(),
    });
    let done = |status, review| Envelope {
        status,
        ..Envelope::success(operation, None, Payload::SourceReview { review })
    };
    if review.approved {
        return Ok(done(Status::Unchanged, review));
    }
    let refused = |cause, review| Envelope {
        payload: Some(Payload::SourceReview { review }),
        ..Envelope::failure(&Error::new(cause, Some(operation)))
    };
    match (revision, context.ask) {
        (Some(revision), _) if revision != current.as_str() => {
            let id = &review.policy.source_id;
            let cause = Cause::Source(SourceFailure {
                code: SourceProblem::PolicyChanged,
                message: format!(
                    "that is not the policy of source `{id}` any more; look at it again"
                ),
            });
            return Ok(refused(cause, review));
        }
        (Some(_), _) => {}
        (None, _) if json => return Ok(done(Status::Success, review)),
        (None, None) => return Ok(refused(Cause::NotApproved, review)),
        (None, Some(ask)) => {
            if !ask(&human::approval_question(&review)) {
                return Err(Cause::NotApproved);
            }
        }
    }
    catalog
        .approve(review.policy.clone(), context.actor_uid)
        .map_err(Cause::Source)?;
    review.approved = true;
    Ok(done(Status::Success, review))
}

/// Fetches the lists of the environment and the metadata of configured sources. Each one that
/// fails keeps what it had, and is reported beside those that worked.
fn refresh(
    named: &BTreeSet<SourceId>,
    native: &BTreeSet<SourceId>,
    catalog: Option<&Catalog>,
    settings: &EffectiveSettings,
    context: &Context,
    progress: Progress,
) -> Result<Envelope, Error> {
    let operation = Operation::Refresh;
    let configured: Vec<_> = catalog
        .iter()
        .flat_map(|catalog| catalog.ids())
        .filter(|id| {
            // Nobody has to hear about a source that was switched off on purpose.
            let is_on = settings.exclusion(id).is_none();
            named.contains(*id) || named.is_empty() && is_on
        })
        .cloned()
        .collect();
    let mut worked = false;
    let mut failures = Vec::new();
    let mut sources = Vec::new();
    if let Some(catalog) = catalog {
        for refreshed in catalog.refresh(&configured) {
            match refreshed {
                Ok(refreshed) => {
                    refreshed.remarks.iter().for_each(|text| progress(text));
                    worked |= refreshed.failure.is_none();
                    failures.extend(refreshed.failure.map(Cause::Source));
                    sources.push(refreshed.report);
                }
                Err(failure) => failures.push(Cause::Source(failure)),
            }
        }
    }
    // pacman fetches several lists at once itself, so it does not run beside the others.
    let wants_native = if named.is_empty() {
        configured.is_empty() || context.actor_uid == 0
    } else {
        named.iter().any(|id| native.contains(id))
    };
    let (mut target, mut indexes) = (None, Vec::new());
    if wants_native {
        match change::refresh(&Router::new(context.backends, settings), context, progress) {
            Ok(answer) => {
                worked = true;
                target = Some(answer.target);
                indexes = answer.value;
            }
            Err(error) if configured.is_empty() => return Err(error),
            Err(error) => failures.push(*error.cause),
        }
    } else if named.is_empty() {
        progress("The package lists for `scud update` were left out, because that needs root.");
    }
    let payload = Payload::Refresh { indexes, sources };
    let mut envelope = Envelope::success(operation, target, payload);
    if let Some(first) = failures.first() {
        envelope.status = if worked {
            Status::Partial
        } else {
            first.status()
        };
        let severity = scud_core::Severity::Error;
        envelope.diagnostics = failures
            .iter()
            .map(|cause| scud_core::Diagnostic::new(severity, cause))
            .collect();
    }
    Ok(envelope)
}
