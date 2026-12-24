//! `scud sources`: which sources there are, who trusts them and how old their metadata is.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

use scud_catalog::{Catalog, Review};
use scud_core::{
    BlockedChanges, Cause, ChangeRequest, Digest, EffectiveSettings, Envelope, EnvironmentId,
    EnvironmentRecord, Error, Operation, Payload, Router, SourceFailure, SourceId, SourceProblem,
    SourceReport, SourceReview, SourceSwitch, Status, Trust,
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

/// The IDs that an environment uses for another authority than a configured source with that ID.
/// Both mean the same if the release, the repositories and the keyring are the same.
fn taken(settings: &EffectiveSettings, environments: &[EnvironmentRecord]) -> BTreeSet<SourceId> {
    let mut taken = BTreeSet::new();
    for source in &settings.configured_sources {
        let source = &source.descriptor;
        let mut serving = environments
            .iter()
            .filter(|environment| environment.sources.contains(&source.id))
            .peekable();
        if serving.peek().is_none() {
            continue;
        }
        let keyring = Digest::of_file(&source.keyring).ok();
        let is_same = |environment: &EnvironmentRecord| {
            let userland = environment.userland.as_ref().zip(keyring.as_ref());
            userland.is_some_and(|(userland, keyring)| userland.has_authority(source, keyring))
        };
        if !serving.all(is_same) {
            taken.insert(source.id.clone());
        }
    }
    taken
}

/// `None` when the user has no directory for it, and no source is configured.
pub fn catalog<'a>(
    settings: &'a EffectiveSettings,
    environments: &[EnvironmentRecord],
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
    Catalog::new(
        settings,
        &taken(settings, environments),
        directory,
        &context.programs,
        now,
    )
    .map(Some)
}

fn no_directory() -> Cause {
    Cause::Source(SourceFailure {
        code: SourceProblem::Local,
        message: "there is no directory for the metadata of sources; set HOME or XDG_DATA_HOME"
            .to_owned(),
    })
}

/// The environments whose own package manager offers the packages of a source, whatever ID they
/// have for it.
pub fn environments_of(
    source: &SourceId,
    settings: &EffectiveSettings,
    environments: &[EnvironmentRecord],
) -> Vec<EnvironmentId> {
    let mut configured = settings.configured_sources.iter();
    let configured = configured.find(|configured| configured.descriptor.id == *source);
    let serving = environments.iter().filter(|environment| {
        environment.sources.contains(source)
            || configured.is_some_and(|source| {
                let userland = environment.userland.as_ref();
                userland.is_some_and(|userland| userland.offers(&source.descriptor))
            })
    });
    serving
        .map(|environment| environment.environment_id.clone())
        .collect()
}

/// A source whose metadata and trust belong to an environment's own package manager.
pub fn native_report(
    source: &SourceId,
    backend: &str,
    settings: &EffectiveSettings,
    environments: &[EnvironmentRecord],
) -> SourceReport {
    let mut serving = environments
        .iter()
        .filter(|environment| environment.sources.contains(source))
        .map(|environment| environment.userland.as_ref());
    let userland = serving.next().flatten();
    let is_one = serving.all(|other| other == userland);
    let userland = userland.filter(|_| is_one);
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
        distribution: userland.map(|userland| userland.distribution.clone()),
        release: userland.map(|userland| userland.release.clone()),
        trust,
        policy_revision: None,
        approval: None,
        replaced: None,
        freshness: None,
        fetched_at: None,
        snapshot: None,
        last_attempt: None,
        environments: environments_of(source, settings, environments),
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
    let directory = directory(context);
    let catalog = catalog(settings, &environments, &directory, context).map_err(refused)?;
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
                report.environments = environments_of(id, settings, &environments);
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
            refresh(
                &named,
                &environments,
                catalog.as_ref(),
                settings,
                context,
                progress,
            )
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
            let directory = directory.as_ref().ok_or_else(|| refused(no_directory()))?;
            let mut change = SourceSwitch {
                enabled: false,
                applied: false,
                blocked: blocked(&id, settings, &environments),
                dependants: dependants(&id, settings, &environments, catalog.as_ref(), &router),
                source_id: id.clone(),
            };
            let was_disabled = settings.disabled_sources.contains_key(&id);
            if !dry_run && !was_disabled {
                switch(directory, &id, false, context).map_err(failed)?;
                change.applied = true;
            }
            Ok(switched(operation, change, was_disabled))
        }
        SourcesCommand::Enable { source } => {
            let id = parse(source)?;
            let directory = directory.as_ref().ok_or_else(|| refused(no_directory()))?;
            let was_disabled = settings.disabled_sources.contains_key(&id);
            if was_disabled {
                switch(directory, &id, true, context).map_err(failed)?;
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
    settings: &EffectiveSettings,
    environments: &[EnvironmentRecord],
) -> Vec<BlockedChanges> {
    environments_of(id, settings, environments)
        .into_iter()
        .map(|environment_id| {
            let own = environments.iter().any(|environment| {
                environment.environment_id == environment_id && environment.sources.contains(id)
            });
            // An update goes by the environment's own source, which has another ID.
            let changes = if own {
                vec![ChangeRequest::Install, ChangeRequest::Update]
            } else {
                vec![ChangeRequest::Install]
            };
            BlockedChanges {
                environment_id,
                changes,
            }
        })
        .collect()
}

/// The installed packages that the source has. `None` when that is not known.
fn dependants(
    id: &SourceId,
    settings: &EffectiveSettings,
    environments: &[EnvironmentRecord],
    catalog: Option<&Catalog>,
    router: &Router,
) -> Option<Vec<scud_core::InstalledInstance>> {
    let mut found = Vec::new();
    for environment in environments.iter().filter(|environment| {
        environments_of(id, settings, environments).contains(&environment.environment_id)
    }) {
        let own = Some(id).filter(|id| environment.sources.contains(*id));
        let environment = environment.environment_id.clone();
        let operation = Operation::SourceDisable;
        let packages = router.installed_in(&environment, own, operation, &mut |_| {});
        let mut packages = packages.ok()?;
        if own.is_none() {
            let names = catalog?.names(id)?;
            packages.retain(|package| names.contains(&package.name));
        }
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
    environments: &[EnvironmentRecord],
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
            // A named environment is the whole request, as for a search.
            let all = named.is_empty() && settings.environment.is_none();
            named.contains(*id) || all && is_on
        })
        .cloned()
        .collect();
    let mut worked = false;
    let mut failures = Vec::new();
    let mut sources = Vec::new();
    if let Some(catalog) = catalog {
        for refreshed in catalog.refresh(&configured) {
            match refreshed {
                Ok(mut refreshed) => {
                    let id = &refreshed.report.source_id;
                    refreshed.report.environments = environments_of(id, settings, environments);
                    refreshed.remarks.iter().for_each(|text| progress(text));
                    worked |= refreshed.failure.is_none();
                    failures.extend(refreshed.failure.map(Cause::Source));
                    sources.push(refreshed.report);
                }
                Err(failure) => failures.push(Cause::Source(failure)),
            }
        }
    }
    let router = Router::new(context.backends, settings);
    let asked = router.target(operation);
    let own = |id: &SourceId| {
        let asked = asked.as_ref().ok();
        let id_of = |environment: &&EnvironmentRecord| {
            asked.is_some_and(|asked| asked.environment_id == environment.environment_id)
        };
        let found = environments.iter().find(id_of);
        found.is_some_and(|environment| environment.sources.contains(id))
    };
    if let Some(other) = named.iter().find(|id| !configured.contains(id) && !own(id)) {
        let message = format!(
            "`{other}` belongs to another environment than this request; name it with `--env`"
        );
        return Err(Error::new(Cause::Arguments(message), Some(operation)));
    }
    // pacman fetches several lists at once itself, so it does not run beside the others.
    let wants_native = if named.is_empty() {
        let may = |target| change::may_refresh(target, context);
        configured.is_empty() || asked.as_ref().is_ok_and(may)
    } else {
        named.iter().any(own)
    };
    let (mut target, mut indexes) = (None, Vec::new());
    if wants_native {
        match change::refresh(&router, change::PATIENCE, context, progress) {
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
