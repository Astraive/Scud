//! `scud search` and `scud info` over the sources of environments and the configured ones.

use std::{
    collections::{BTreeMap, BTreeSet},
    env::consts::ARCH,
    time::Duration,
};

use scud_catalog::{Catalog, Looked};
use scud_core::{
    Asked, CatalogDetail, CatalogEntry, Cause, ChangeRequest, Considered, Decision, Digest,
    EffectiveSettings, Envelope, EnvironmentFit, EnvironmentId, EnvironmentRecord, Error,
    Freshness, HostComponent, InstalledInstance, InstalledPackage, Misfit, MissingEnvironment,
    Operation, PackageCandidate, PackageDetail, PackageIndex, PackageSelector, Payload,
    PendingPlan, Placement, Relation, RequestId, Requester, Router, Routing, SourceDescriptor,
    SourceFailure, SourceId, SourceReport, TargetIdentity, Trust, VersionConstraint, cpu,
};

use crate::{
    Context,
    change::{self, ChangeOptions},
    human, placement, sources,
};

/// How long somebody else may need to fetch the first package lists of an environment.
const FIRST_LISTS: u16 = 300;

type Progress<'p> = &'p mut dyn FnMut(&str);

/// All of them have to fit.
#[derive(clap::Args)]
pub struct SearchFilters {
    /// Only this source. Repeat it for several.
    #[arg(long = "source", value_name = "ID")]
    pub sources: Vec<String>,
    /// Only packages for this architecture, in any distribution's spelling, and those for every
    /// architecture.
    #[arg(long, value_name = "NAME")]
    arch: Option<String>,
    /// Only packages that are installed somewhere.
    #[arg(long)]
    installed: bool,
    /// Show at most this many matches.
    #[arg(long, value_name = "COUNT")]
    limit: Option<usize>,
    /// Leave out this many matches at the beginning.
    #[arg(long, value_name = "COUNT", default_value_t = 0)]
    offset: usize,
}

/// What the sources of a request answered.
struct Answers<T> {
    target: Option<TargetIdentity>,
    found: Vec<Hit<T>>,
    indexes: Vec<PackageIndex>,
    sources: Vec<SourceReport>,
    /// What the result has to be read with.
    warnings: Vec<Cause>,
    /// Why an empty result is no proof of absence.
    gaps: Vec<String>,
}

struct Hit<T> {
    record: T,
    placement: Placement,
    is_native: bool,
    /// Why it may not be installed, whatever else there is.
    unfit: Option<Decision>,
}

impl<T> Hit<T> {
    /// Metadata that is too old still shows what there was, with a warning. Nothing of a source
    /// that may not be used is shown.
    fn is_shown(&self) -> bool {
        matches!(
            self.unfit,
            None | Some(Decision::StaleMetadata | Decision::WrongArchitecture | Decision::HostOnly)
        )
    }
}

/// The sources that a request is about.
struct Scope<'a> {
    router: Router<'a>,
    settings: &'a EffectiveSettings,
    environments: Vec<EnvironmentRecord>,
    catalog: Option<Catalog<'a>>,
    /// Whether the environment is asked.
    native: bool,
    configured: Vec<SourceId>,
}

pub fn search(
    mut selector: PackageSelector,
    filters: &SearchFilters,
    settings: &EffectiveSettings,
    context: &Context,
    progress: Progress,
) -> Result<Envelope, Error> {
    let operation = Operation::Search;
    let refused = |cause| Error::new(cause, Some(operation));
    let named = filters.sources.iter().map(|id| id.parse());
    let named: BTreeSet<SourceId> = named
        .collect::<Result<_, _>>()
        .map_err(|error| refused(Cause::Identifier(error)))?;
    if let Some(source) = selector.source.as_ref().filter(|_| !named.is_empty())
        && (named.len() > 1 || !named.contains(source))
    {
        let message = format!("`{source}:` and `--source` name different sources");
        return Err(refused(Cause::Arguments(message)));
    }
    if let (Some(only), 1) = (named.first(), named.len()) {
        selector.source = Some(only.clone());
    }
    let directory = sources::directory(context);
    let scope = scope(&selector, &named, settings, &directory, context).map_err(refused)?;
    let mut answers = scope.ask(
        operation,
        &selector,
        progress,
        |router, progress| {
            let answer = router.search(&selector, progress)?;
            Ok((answer.target, answer.value.found, answer.value.indexes))
        },
        |found| found.detail.candidate,
        |candidate| candidate,
    )?;
    answers.found.retain(Hit::is_shown);
    if !named.is_empty() {
        let is_named = |candidate: &PackageCandidate| named.contains(&candidate.source_id);
        answers.found.retain(|hit| is_named(&hit.record));
        answers
            .indexes
            .retain(|index| named.contains(&index.source_id));
    }
    if let Some(arch) = &filters.arch {
        let wanted = cpu(arch);
        answers.found.retain(|hit| {
            let candidate = &hit.record;
            let independent = matches!(candidate.arch.as_str(), "any" | "all" | "noarch");
            let same_cpu = wanted.is_some() && hit.placement.cpu.as_deref() == wanted;
            candidate.arch == *arch || independent || same_cpu
        });
    }
    if filters.installed {
        let unknown = answers
            .found
            .iter()
            .filter(|hit| hit.placement.installed.is_none())
            .count();
        if unknown > 0 {
            answers.gaps.push(format!(
                "an environment did not say what it has installed, so {unknown} matches are left out"
            ));
        }
        answers.found.retain(|hit| {
            let installed = hit.placement.installed.as_ref();
            installed.is_some_and(|instances| !instances.is_empty())
        });
    }
    let total = answers.found.len();
    let candidates = answers
        .found
        .into_iter()
        .skip(filters.offset)
        .take(filters.limit.unwrap_or(usize::MAX))
        .map(|hit| CatalogEntry {
            candidate: hit.record,
            placement: hit.placement,
        })
        .collect();
    let payload = Payload::Search {
        candidates,
        total,
        offset: filters.offset,
        indexes: answers.indexes,
        sources: answers.sources,
    };
    let mut envelope = Envelope::success(operation, answers.target, payload);
    for warning in &answers.warnings {
        envelope.warn(warning);
    }
    if !answers.gaps.is_empty() && (total == 0 || filters.installed) {
        envelope.warn(&Cause::InsufficientEvidence(answers.gaps));
    }
    Ok(envelope)
}

/// Finds the one package that the selector names. A name that several have is an error, because
/// picking one of them would be a guess.
pub fn info(
    selector: &PackageSelector,
    settings: &EffectiveSettings,
    context: &Context,
    progress: Progress,
) -> Result<Envelope, Error> {
    let operation = Operation::Info;
    let refused = |cause| Error::new(cause, Some(operation));
    let directory = sources::directory(context);
    let scope =
        scope(selector, &BTreeSet::new(), settings, &directory, context).map_err(refused)?;
    let mut answers = scope.ask(
        operation,
        selector,
        progress,
        |router, progress| {
            let answer = router.info(selector, progress)?;
            Ok((answer.target, answer.value.found, answer.value.indexes))
        },
        |found| found.detail,
        |detail| &detail.candidate,
    )?;
    answers.found.retain(Hit::is_shown);
    if answers.found.len() != 1 {
        let cause = if answers.found.is_empty() {
            absent(selector, settings, &mut answers)
        } else {
            Cause::AmbiguousPackage(answers.found.iter().map(name_of).collect())
        };
        return Err(Error {
            target: answers.target.map(Box::new),
            ..refused(cause)
        });
    }
    let hit = answers.found.remove(0);
    let payload = Payload::Info {
        package: Box::new(hit.into_detail()),
        indexes: answers.indexes,
        sources: answers.sources,
    };
    let mut envelope = Envelope::success(operation, answers.target, payload);
    for warning in &answers.warnings {
        envelope.warn(warning);
    }
    Ok(envelope)
}

impl Hit<PackageDetail> {
    fn into_detail(self) -> CatalogDetail {
        CatalogDetail {
            detail: self.record,
            placement: self.placement,
            redistributable: None,
        }
    }
}

/// `arch:extra/jq`, which names this package in a request.
fn name_of(hit: &Hit<PackageDetail>) -> String {
    let candidate = &hit.record.candidate;
    format!(
        "{}:{}/{}",
        candidate.source_id, candidate.repository, candidate.name
    )
}

/// Why a name led to no package. Only complete lists can say that there is none.
fn absent(
    selector: &PackageSelector,
    settings: &EffectiveSettings,
    answers: &mut Answers<PackageDetail>,
) -> Cause {
    let label = settings
        .applications
        .iter()
        .find(|application| selector.source.is_none() && application.id == selector.name);
    if let Some(application) = label {
        return Cause::ApplicationIsNoPackage {
            application: application.id.clone(),
            packages: application.packages.iter().cloned().collect(),
        };
    }
    let is_refusal = |cause: &Cause| matches!(cause, Cause::Source(_));
    if selector.source.is_some()
        && let Some(at) = answers.warnings.iter().position(is_refusal)
    {
        return answers.warnings.remove(at);
    }
    if answers.gaps.is_empty() {
        Cause::PackageNotFound(selector.clone())
    } else {
        Cause::InsufficientEvidence(std::mem::take(&mut answers.gaps))
    }
}

/// `scud install` as it was asked for.
#[derive(Clone, Copy)]
pub struct Installation<'a> {
    pub selector: &'a PackageSelector,
    pub requester: &'a Requester,
    pub asked: &'a Asked,
    pub options: &'a ChangeOptions,
    /// The proposal of an environment that somebody accepted.
    pub accepted: Option<&'a RequestId>,
    pub json: bool,
}

/// An explicit source is never replaced by another one. Without one the native package manager
/// comes first, and a configured source is only used if it alone is left.
pub fn install(
    installation: &Installation,
    settings: &EffectiveSettings,
    context: &Context,
    progress: Progress,
) -> Result<Envelope, Error> {
    let &Installation {
        selector,
        requester,
        asked,
        options,
        accepted,
        json,
    } = installation;
    let operation = Operation::Install;
    let refused = |cause| Error::new(cause, Some(operation));
    // Whoever accepted an environment has seen that nothing else fits. That may have changed.
    let unneeded = || {
        let reason = "this package does not need a new environment";
        refused(Cause::StaleProposal(reason.to_owned()))
    };
    let router = Router::new(context.backends, settings);
    let request = change::Request {
        change: ChangeRequest::Install,
        package: Some(selector),
        requester: Some(requester),
        asked,
        chosen: None,
        no_checkpoint: false,
    };
    if let Some(answer) = change::answered(&request, options, &router, context)? {
        return Ok(answer);
    }
    let mut apply = || change::run(&request, options, json, &router, context, progress);
    let directory = sources::directory(context);
    let scope =
        scope(selector, &BTreeSet::new(), settings, &directory, context).map_err(refused)?;
    if scope.configured.is_empty() {
        return match accepted {
            Some(_) => Err(unneeded()),
            None => apply(),
        };
    }
    let mut answers = scope.ask(
        operation,
        selector,
        &mut |_| {},
        |router, progress| {
            let answer = router.info(selector, progress)?;
            Ok((answer.target, answer.value.found, answer.value.indexes))
        },
        |found| found.detail,
        |detail| &detail.candidate,
    )?;
    let fits = |hit: &&Hit<PackageDetail>| hit.unfit.is_none();
    let native = answers.found.iter().filter(fits).any(|hit| hit.is_native);
    let foreign = answers
        .found
        .iter()
        .filter(fits)
        .filter(|hit| !hit.is_native);
    let choices = foreign.count();
    let mut has_native = false;
    let considered = answers.found.iter().map(|hit| Considered {
        entry: CatalogEntry {
            candidate: hit.record.candidate.clone(),
            placement: hit.placement.clone(),
        },
        decision: match hit.unfit {
            Some(reason) => reason,
            None if hit.is_native && !std::mem::replace(&mut has_native, true) => {
                Decision::Selected
            }
            None if hit.is_native => Decision::OtherRepositoryFirst,
            None if native => Decision::NativePreferred,
            None if choices > 1 => Decision::Ambiguous,
            None => Decision::Selected,
        },
    });
    let mut routing = Box::new(Routing {
        request: selector.to_string(),
        considered: considered.collect(),
        environments: Vec::new(),
        created: None,
    });
    let unchosen = |cause, routing| Envelope {
        payload: Some(Payload::Routing { routing }),
        ..Envelope::failure(&refused(cause))
    };
    if native && accepted.is_some() {
        return Err(unneeded());
    }
    if native {
        let mut envelope = apply()?;
        if let Some(Payload::Plan { routing: shown, .. }) = &mut envelope.payload {
            *shown = Some(routing);
        }
        return Ok(envelope);
    }
    // Without the native answer nobody knows whether it would have come first.
    if scope.native && answers.target.is_none() {
        return Ok(unchosen(answers.warnings.remove(0), routing));
    }
    if choices != 1 {
        let cause = if choices > 1 {
            let fitting = answers.found.iter().filter(fits);
            Cause::AmbiguousPackage(fitting.map(name_of).collect())
        } else if answers.found.is_empty() {
            absent(selector, settings, &mut answers)
        } else {
            Cause::NoEligibleCandidate {
                package: selector.to_string(),
                reasons: answers
                    .found
                    .iter()
                    .map(|hit| {
                        let reason = hit.unfit.map_or("", human::decision);
                        format!("{}: {reason}", name_of(hit))
                    })
                    .collect(),
            }
        };
        return Ok(unchosen(cause, routing));
    }
    let chosen = answers.found.iter().position(|hit| hit.unfit.is_none());
    let hit = answers.found.remove(chosen.expect("there is one"));
    let mut sources = settings.configured_sources.iter();
    let source = sources.find(|source| source.descriptor.id == hit.record.candidate.source_id);
    let source = &source.expect("the package is from it").descriptor;
    let actor = context.actor_uid;
    routing.environments = placement::fits(source, settings, &scope.environments, actor);
    let place = place(&routing.environments, settings, accepted);
    let (cause, proposal) = match place.map_err(refused) {
        Ok(Some(environment)) => {
            return in_environment(
                &hit,
                &environment,
                installation,
                routing,
                &answers.warnings,
                &scope,
                context,
                progress,
            );
        }
        Ok(None) => {
            let proposal = placement::propose(source, settings, context).map_err(refused)?;
            let userland = [&hit.placement.distribution, &hit.placement.release];
            let userland: Vec<_> = userland.into_iter().flatten().map(String::as_str).collect();
            let cause = Cause::EnvironmentRequired {
                package: name_of(&hit),
                userland: userland.join(" "),
                unfit: same_userland(&routing.environments),
            };
            (cause, proposal)
        }
        Err(error) => return Ok(unchosen(*error.cause, routing)),
    };
    let accepted = match (accepted, &proposal, context.ask) {
        (Some(accepted), ..) => Some(accepted.clone()),
        (None, Some(proposal), Some(ask)) if !options.is_preview(json) => {
            if !ask(&placement::question(proposal)) {
                return Err(refused(Cause::NotApproved));
            }
            Some(proposal.id.clone())
        }
        _ => None,
    };
    if let Some(accepted) = accepted {
        return in_new_environment(
            &accepted,
            source,
            &routing.environments,
            installation,
            settings,
            context,
            progress,
        );
    }
    let placement = &hit.placement;
    let pending = Box::new(PendingPlan {
        change: ChangeRequest::Install,
        missing: vec![MissingEnvironment {
            distribution: placement.distribution.clone(),
            release: placement.release.clone(),
            arch: hit.record.candidate.arch.clone(),
        }],
        proposal,
        package: hit.into_detail(),
        solved: false,
    });
    let payload = Payload::PendingPlan { pending, routing };
    let mut envelope = if options.is_preview(json) {
        let mut envelope = Envelope::success(operation, None, payload);
        envelope.warn(&cause);
        envelope
    } else {
        Envelope {
            payload: Some(payload),
            ..Envelope::failure(&refused(cause))
        }
    };
    for warning in &answers.warnings {
        envelope.warn(warning);
    }
    Ok(envelope)
}

/// Those that are of the right distribution, release and CPU, and still not taken.
fn same_userland(fits: &[EnvironmentFit]) -> Vec<EnvironmentFit> {
    let others = [Misfit::Distribution, Misfit::Release, Misfit::Architecture];
    let is_other = |fit: &&EnvironmentFit| fit.misfits.iter().any(|one| others.contains(one));
    fits.iter().filter(|fit| !is_other(fit)).cloned().collect()
}

/// The environment that a package goes into. One that fits is taken by itself. A named one only
/// has to be the right place: naming it accepts what else there is against it.
fn place(
    fits: &[EnvironmentFit],
    settings: &EffectiveSettings,
    accepted: Option<&RequestId>,
) -> Result<Option<EnvironmentId>, Cause> {
    if let Some(named) = &settings.environment {
        let mut fits = fits.iter();
        let fit = fits.find(|fit| fit.environment_id == named.value);
        let fit = fit.ok_or_else(|| Cause::UnknownEnvironment(named.value.clone()))?;
        return match fit.misfits.iter().all(|misfit| misfit.is_a_choice()) {
            true => Ok(Some(fit.environment_id.clone())),
            false => Err(Cause::EnvironmentUnfit {
                environment: fit.environment_id.clone(),
                misfits: fit.misfits.clone(),
            }),
        };
    }
    // Somebody may have accepted the same proposal, and that environment is here by now.
    if accepted.is_some() {
        return Ok(None);
    }
    let fitting = fits.iter().filter(|fit| fit.misfits.is_empty());
    let fitting: Vec<_> = fitting.map(|fit| fit.environment_id.clone()).collect();
    match &fitting[..] {
        [] => Ok(None),
        [one] => Ok(Some(one.clone())),
        _ => Err(Cause::AmbiguousEnvironment(fitting)),
    }
}

/// Makes the accepted environment, gives it its package lists and goes on there.
fn in_new_environment(
    accepted: &RequestId,
    source: &SourceDescriptor,
    seen: &[EnvironmentFit],
    installation: &Installation,
    settings: &EffectiveSettings,
    context: &Context,
    progress: Progress,
) -> Result<Envelope, Error> {
    let refused = |cause| Error::new(cause, Some(Operation::Install));
    let made = placement::provision(accepted, source, seen, settings, context, progress);
    let (environment, is_new) = made.map_err(refused)?;
    let router = Router::new(context.backends, settings);
    // It may have been changed since, or have other keys than the source.
    let fits = placement::fits(source, settings, &router.environments(), context.actor_uid);
    let mut own = fits.iter().filter(|fit| fit.environment_id == environment);
    let misfits = own.next().map(|fit| fit.misfits.clone());
    let misfits = misfits.unwrap_or_else(|| vec![Misfit::Unfinished]);
    if !misfits.is_empty() {
        return Err(refused(Cause::EnvironmentUnfit {
            environment,
            misfits,
        }));
    }
    if is_new {
        progress(&format!(
            "Made the environment {environment}. Fetching its package lists"
        ));
    }
    let inside = settings.clone().within(environment.clone());
    // Whoever accepted the same proposal at the same moment may be fetching them right now.
    let router = Router::new(context.backends, &inside);
    let wait = Duration::from_secs(FIRST_LISTS.into());
    change::refresh(&router, wait, context, progress)?;
    // Within a named environment, a package without a source would be the environment's own.
    let selector = PackageSelector {
        source: Some(source.id.clone()),
        ..installation.selector.clone()
    };
    let mut envelope = install(
        &Installation {
            selector: &selector,
            options: &installation.options.waiting(FIRST_LISTS),
            accepted: None,
            ..*installation
        },
        &inside,
        context,
        progress,
    )?;
    let routing = match &mut envelope.payload {
        Some(Payload::Plan { routing, .. }) => routing.as_mut(),
        Some(Payload::PendingPlan { routing, .. } | Payload::Routing { routing }) => Some(routing),
        _ => None,
    };
    if let Some(routing) = routing {
        routing.created = is_new.then_some(environment);
    }
    Ok(envelope)
}

/// Installs a candidate of a configured source into the environment that has its distribution, with
/// that environment's own package manager.
#[expect(clippy::too_many_arguments, reason = "the parts of one command")]
fn in_environment(
    hit: &Hit<PackageDetail>,
    environment: &EnvironmentId,
    installation: &Installation,
    routing: Box<Routing>,
    warnings: &[Cause],
    scope: &Scope,
    context: &Context,
    progress: Progress,
) -> Result<Envelope, Error> {
    let candidate = &hit.record.candidate;
    let mut records = scope.environments.iter();
    let record = records.find(|record| record.environment_id == *environment);
    let mut configured = scope.settings.configured_sources.iter();
    let source = configured.find(|source| source.descriptor.id == candidate.source_id);
    // The environment has its own name for the source, and calls a suite what is a repository.
    let suite = source.and_then(|source| source.descriptor.suite.as_ref()?.parse().ok());
    let selector = PackageSelector {
        source: record.and_then(|record| record.sources.first().cloned()),
        repository: suite,
        name: candidate
            .name
            .parse()
            .map_err(|error| Error::new(Cause::Identifier(error), Some(Operation::Install)))?,
        version: Some(VersionConstraint {
            relation: Relation::Equal,
            version: candidate.version_raw.clone(),
        }),
    };
    let settings = scope.settings.clone().within(environment.clone());
    let request = change::Request {
        change: ChangeRequest::Install,
        package: Some(&selector),
        requester: Some(installation.requester),
        asked: installation.asked,
        chosen: Some(change::Chosen {
            name: name_of(hit),
            sha256: hit.placement.artifact_sha256.clone(),
        }),
        no_checkpoint: false,
    };
    let router = Router::new(context.backends, &settings);
    let Installation { options, json, .. } = *installation;
    let mut envelope = change::run(&request, options, json, &router, context, progress)?;
    if let Some(Payload::Plan { routing: shown, .. }) = &mut envelope.payload {
        *shown = Some(routing);
    }
    for warning in warnings {
        envelope.warn(warning);
    }
    Ok(envelope)
}

fn scope<'a>(
    selector: &PackageSelector,
    named: &BTreeSet<SourceId>,
    settings: &'a EffectiveSettings,
    directory: &'a Option<std::path::PathBuf>,
    context: &'a Context,
) -> Result<Scope<'a>, Cause> {
    let router = Router::new(context.backends, settings);
    let environments = router.environments();
    let native: BTreeSet<_> = environments
        .iter()
        .flat_map(|environment| environment.sources.clone())
        .collect();
    let catalog = sources::catalog(settings, &environments, directory, context)?;
    let configured: Vec<_> = catalog.iter().flat_map(Catalog::ids).cloned().collect();
    let asked = |id: &SourceId| {
        selector.source.as_ref().is_none_or(|source| source == id)
            && (named.is_empty() || named.contains(id))
    };
    if let Some(unknown) = named
        .iter()
        .find(|id| !native.contains(*id) && !configured.contains(id))
    {
        return Err(Cause::UnknownSource(unknown.clone()));
    }
    // A named environment is the whole request. It takes no packages from other sources.
    let chosen: Vec<_> = configured.into_iter().filter(asked).collect();
    // Unless it is the place for a package of a source that was named too.
    let is_place = settings.environment.as_ref().is_some_and(|named| {
        let own = |one: &&EnvironmentRecord| one.environment_id == named.value;
        let serves_it = environments
            .iter()
            .find(own)
            .is_some_and(|one| one.sources.iter().any(|id| chosen.contains(id)));
        selector.source.as_ref().is_some_and(|source| {
            sources::environments_of(source, settings, &environments).contains(&named.value)
        }) && !chosen.is_empty()
            && !serves_it
    });
    let has_environment = settings.environment.is_some() && !is_place;
    let explicit = selector.source.is_some() || !named.is_empty();
    // Without a named environment, one of another scope is not asked.
    let is_asked = |environment: &EnvironmentRecord| {
        environment.owner.scope() == settings.scope.value && environment.sources.iter().any(asked)
    };
    let only_configured = explicit && !environments.iter().any(is_asked) && !chosen.is_empty();
    Ok(Scope {
        native: has_environment || !only_configured,
        configured: if has_environment { Vec::new() } else { chosen },
        router,
        settings,
        environments,
        catalog,
    })
}

impl Scope<'_> {
    /// Asks the environment and every configured source, and nobody else.
    fn ask<T>(
        &self,
        operation: Operation,
        selector: &PackageSelector,
        progress: Progress,
        native: impl FnOnce(
            &Router,
            Progress,
        ) -> Result<(TargetIdentity, Vec<T>, Vec<PackageIndex>), Error>,
        convert: impl Fn(scud_catalog::Found) -> T,
        candidate: impl Fn(&T) -> &PackageCandidate,
    ) -> Result<Answers<T>, Error> {
        // One text can be a version of several package systems, and mean something else in each.
        if let Some(constraint) = &selector.version
            && usize::from(self.native) + usize::from(!self.configured.is_empty()) > 1
        {
            let cause = Cause::IncomparableVersions(constraint.version.clone());
            return Err(Error::new(cause, Some(operation)));
        }
        let mut answers = Answers {
            target: None,
            found: Vec::new(),
            indexes: Vec::new(),
            sources: Vec::new(),
            warnings: Vec::new(),
            gaps: Vec::new(),
        };
        let mut found = Vec::new();
        if self.native {
            match native(&self.router, progress) {
                Ok((target, records, indexes)) => {
                    let own =
                        |one: &&EnvironmentRecord| one.environment_id == target.environment_id;
                    let record = self.environments.iter().find(own);
                    let sources = record.map(|one| one.sources.clone()).unwrap_or_default();
                    let userland = record.and_then(|one| one.userland.as_ref());
                    let origin = userland.map_or((None, None), |userland| {
                        let distribution = userland.distribution.clone();
                        (Some(distribution), Some(userland.release.clone()))
                    });
                    for source in sources.iter().filter(|source| {
                        selector
                            .source
                            .as_ref()
                            .is_none_or(|asked| asked == *source)
                    }) {
                        answers.sources.push(sources::native_report(
                            source,
                            target.backend.as_str(),
                            self.settings,
                            &self.environments,
                        ));
                    }
                    found.extend(records.into_iter().map(|record| {
                        let ecosystem = target.backend.to_string();
                        (record, ecosystem, true, origin.clone(), None, None)
                    }));
                    answers.indexes = indexes;
                    answers.target = Some(target);
                }
                // The configured sources can still answer.
                Err(error) if !self.configured.is_empty() => {
                    answers.gaps.push(error.to_string());
                    answers.warnings.push(*error.cause);
                }
                Err(error) => return Err(error),
            }
        }
        for id in &self.configured {
            let looked = self
                .catalog
                .as_ref()
                .and_then(|catalog| catalog.look(id, selector, operation != Operation::Search));
            let looked = match looked {
                Some(Ok(looked)) => looked,
                Some(Err(failure)) => {
                    return Err(Error::new(Cause::Source(failure), Some(operation)));
                }
                None => continue,
            };
            let Looked {
                report,
                found: records,
                problem,
            } = looked;
            let unfit = match (&problem, report.trust, report.freshness) {
                (_, Trust::Disabled, _) => Some(Decision::SourceDisabled),
                (_, Trust::Excluded, _) => Some(Decision::SourceExcluded),
                (Some(_), ..) => Some(Decision::PolicyChanged),
                (None, _, Some(Freshness::Expired)) => Some(Decision::StaleMetadata),
                _ => None,
            };
            explain(&report, problem, &mut answers);
            let origin = (report.distribution.clone(), report.release.clone());
            found.extend(records.into_iter().map(|record| {
                let digest = record.sha256.clone();
                (
                    convert(record),
                    report.ecosystem.clone(),
                    false,
                    origin.clone(),
                    digest,
                    unfit,
                )
            }));
            answers.sources.push(SourceReport {
                environments: self.environments_of(id),
                ..report
            });
        }
        let mut installed = BTreeMap::new();
        for (record, ecosystem, is_native, origin, sha256, unfit) in found {
            let placement = self.placement(
                candidate(&record),
                ecosystem,
                origin,
                sha256,
                operation,
                &mut installed,
            );
            // It would have to go into an environment.
            let is_host_only = !is_native && HostComponent::of(&candidate(&record).name).is_some();
            let wrong_cpu = placement.cpu_fits == Some(false);
            answers.found.push(Hit {
                record,
                is_native,
                unfit: unfit
                    .or_else(|| wrong_cpu.then_some(Decision::WrongArchitecture))
                    .or_else(|| is_host_only.then_some(Decision::HostOnly)),
                placement,
            });
        }
        Ok(answers)
    }

    fn environments_of(&self, source: &SourceId) -> Vec<EnvironmentId> {
        let mut found = sources::environments_of(source, self.settings, &self.environments);
        if !self.native
            && let Some(named) = &self.settings.environment
        {
            found.retain(|id| *id == named.value);
        }
        found
    }

    fn placement(
        &self,
        candidate: &PackageCandidate,
        ecosystem: String,
        (distribution, release): (Option<String>, Option<String>),
        artifact_sha256: Option<Digest>,
        operation: Operation,
        known: &mut BTreeMap<EnvironmentId, Option<Vec<InstalledPackage>>>,
    ) -> Placement {
        let cpu = cpu(&candidate.arch);
        let environments = self.environments_of(&candidate.source_id);
        let mut installed = Some(Vec::new());
        for id in &environments {
            let packages = known.entry(id.clone()).or_insert_with(|| {
                // A lookup starts no root only to ask it.
                let is_idle = self.router.is_idle(id);
                let ask = || self.router.installed_in(id, None, operation, &mut |_| {});
                (!is_idle).then(ask)?.ok()
            });
            let Some(packages) = packages else {
                // One environment without an answer leaves the question open.
                installed = None;
                break;
            };
            let instances = packages
                .iter()
                .filter(|package| package.name == candidate.name)
                .map(|package| instance(id, package));
            if let Some(installed) = &mut installed {
                installed.extend(instances);
            }
        }
        let exact = format!("{}:{}", candidate.source_id, candidate.name);
        let applications = self.settings.applications.iter();
        Placement {
            applications: applications
                .filter(|application| application.packages.contains(&exact))
                .map(|application| application.id.clone())
                .collect(),
            ecosystem,
            distribution,
            release,
            cpu: cpu.map(str::to_owned),
            cpu_fits: cpu.map(|cpu| cpu == ARCH),
            artifact_sha256,
            environments,
            installed,
        }
    }
}

/// Notes what the metadata of a source can and cannot show.
fn explain<T>(report: &SourceReport, problem: Option<SourceFailure>, answers: &mut Answers<T>) {
    if let Some(problem) = problem {
        answers.gaps.push(problem.message.clone());
        answers.warnings.push(Cause::Source(problem));
        return;
    }
    let age = report.fetched_at.as_ref().map_or_else(String::new, |at| {
        format!(
            "the metadata of source `{}` was fetched at {at}",
            report.source_id
        )
    });
    let text = match report.freshness {
        Some(Freshness::Expired) => format!("{age} and is too old to say what there is now"),
        Some(Freshness::Retained) => {
            let failed = report.last_attempt.as_ref();
            format!(
                "{age}, and the last attempt{} failed",
                failed.map_or_else(String::new, |attempt| format!(" at {}", attempt.at))
            )
        }
        _ => return,
    };
    answers.gaps.push(text.clone());
    answers.warnings.push(Cause::OldMetadata(text));
}

pub fn instance(environment: &EnvironmentId, package: &InstalledPackage) -> InstalledInstance {
    InstalledInstance {
        environment_id: environment.clone(),
        name: package.name.clone(),
        arch: package.arch.clone(),
        version_raw: package.version_raw.clone(),
        reason: package.reason,
    }
}
