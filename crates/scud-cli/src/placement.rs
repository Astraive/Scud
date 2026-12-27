//! Where a package of a configured source goes: into an environment that is there already, or into
//! one that somebody accepted for it.

use std::env::consts::ARCH;

use scud_core::{
    Cause, Digest, EffectiveSettings, EnvironmentError, EnvironmentFit, EnvironmentId,
    EnvironmentName, EnvironmentProposal, EnvironmentRecord, Layer, Owner, ProposedEnvironment,
    RequestId, Scope, SourceDescriptor, SourceId, Userland, UserlandRepository, access,
};
use scud_runtime::{ApprovedImage, Environments, Order};
use scud_store::{EnvironmentRegistry, Place, Snapshot};

use crate::{Context, VERSION, environments::Foreign, human::plain};

type Progress<'p> = &'p mut dyn FnMut(&str);

/// Compares every environment of another distribution with what a package of this source needs.
pub fn fits(
    source: &SourceDescriptor,
    settings: &EffectiveSettings,
    environments: &[EnvironmentRecord],
    actor_uid: u32,
) -> Vec<EnvironmentFit> {
    let keyring = Digest::of_file(&source.keyring).ok();
    // Nobody chose the default scope, so it says nothing about environments.
    let scope = &settings.scope;
    let is_chosen = scope.origin.layer != Layer::Default;
    let is_owner = |owner: Owner| {
        let is_own = match owner {
            Owner::System => true,
            Owner::User { uid } => uid == actor_uid,
        };
        is_own && (!is_chosen || owner.scope() == scope.value)
    };
    environments
        .iter()
        .filter_map(|record| EnvironmentFit::of(record, source, keyring.as_ref(), is_owner))
        .collect()
}

fn registry(foreign: &Foreign) -> EnvironmentRegistry {
    let owner = Owner::User { uid: foreign.uid };
    EnvironmentRegistry::new(&foreign.user_records, owner, VERSION)
}

/// The environment that a package of this source needs, if Scud could make one. It only reads.
pub fn propose(
    source: &SourceDescriptor,
    settings: &EffectiveSettings,
    context: &Context,
) -> Result<Option<EnvironmentProposal>, Cause> {
    let Some(foreign) = &context.foreign else {
        return Ok(None);
    };
    let snapshot = registry(foreign).read()?;
    Ok(proposal(source, settings, foreign, &snapshot))
}

fn proposal(
    source: &SourceDescriptor,
    settings: &EffectiveSettings,
    foreign: &Foreign,
    snapshot: &Snapshot,
) -> Option<EnvironmentProposal> {
    if is_for_the_system(settings) {
        return None;
    }
    let distribution: SourceId = source.distribution.parse().ok()?;
    if settings.exclusion(&distribution).is_some() {
        return None;
    }
    let approved = foreign.images.select(&distribution, &source.release, ARCH);
    let approved = approved.ok().filter(|image| offers(image, source))?;
    Some(EnvironmentProposal::new(ProposedEnvironment {
        name: free_name(snapshot, source),
        owner: Owner::User { uid: foreign.uid },
        distribution: source.distribution.clone(),
        release: source.release.clone(),
        arch: approved.arch,
        image: approved.image,
        download_bytes: approved.download_bytes,
        access: access(&[]),
        earlier: snapshot
            .views()
            .iter()
            .flat_map(|view| view.environment.generations.first())
            .filter(|root| root.distribution == distribution && root.release == source.release)
            .count(),
    }))
}

/// Whether somebody asked for the system's environments. Scud only makes those of a user.
fn is_for_the_system(settings: &EffectiveSettings) -> bool {
    let scope = &settings.scope;
    scope.origin.layer != Layer::Default && scope.value == Scope::System
}

/// Whether a root from this image could have the packages of the source at all.
fn offers(image: &ApprovedImage, source: &SourceDescriptor) -> bool {
    let repositories = image.repositories.iter().map(|one| UserlandRepository {
        suites: one.suites.clone(),
        components: one.components.clone(),
        keyring_sha256: None,
    });
    let userland = Userland {
        distribution: image.distribution.to_string(),
        release: image.release.clone(),
        arch: image.package_arch.clone(),
        repositories: repositories.collect(),
    };
    userland.offers(source)
}

/// `ubuntu-24.04`, or that with a number.
fn free_name(snapshot: &Snapshot, source: &SourceDescriptor) -> EnvironmentName {
    let views = snapshot.views();
    let is_free = |name: &EnvironmentName| !views.iter().any(|one| one.name.as_ref() == Some(name));
    let base = format!("{}-{}", source.distribution, source.release);
    let names = (2..).map(|number| format!("{base}-{number}"));
    std::iter::once(base.clone())
        .chain(names)
        .map(|name| name.parse().expect("the names of an approved image"))
        .find(is_free)
        .expect("a free number")
}

/// Makes the environment of a proposal that somebody accepted, unless an earlier command or one
/// that runs right now does the same. Returns whether this command made it.
pub fn provision(
    accepted: &RequestId,
    source: &SourceDescriptor,
    fits: &[EnvironmentFit],
    settings: &EffectiveSettings,
    context: &Context,
    progress: Progress,
) -> Result<(EnvironmentId, bool), Cause> {
    let stale = |reason: &str| Err(Cause::StaleProposal(reason.to_owned()));
    let Some(foreign) = &context.foreign else {
        return Err(EnvironmentError::Unsupported.into());
    };
    if !EnvironmentProposal::is_id(accepted) {
        return stale("this is not the ID of a proposal");
    }
    if is_for_the_system(settings) {
        return Err(EnvironmentError::UserScopeOnly.into());
    }
    let registry = registry(foreign);
    let snapshot = registry.read()?;
    let views = snapshot.views();
    let earlier = views.iter().find_map(|view| {
        let mut roots = view.environment.generations.iter();
        let root = roots.find(|root| root.request_id == *accepted)?;
        Some((view.name.clone(), root.clone()))
    });
    let (name, distribution, release, arch) = match earlier {
        Some((Some(name), root)) => (name, root.distribution, root.release, root.arch),
        Some((None, _)) => return stale("its environment was removed"),
        None if fits.iter().any(|fit| fit.misfits.is_empty()) => {
            return stale("an environment that fits is there by now");
        }
        None => {
            let now = proposal(source, settings, foreign, &snapshot);
            let Some(proposal) = now.filter(|proposal| proposal.id == *accepted) else {
                return stale("the environments, the image or the scope are not what they were");
            };
            let content = proposal.content;
            let distribution = content.distribution.parse()?;
            (content.name, distribution, content.release, content.arch)
        }
    };
    let now = || (context.now)().into();
    let environments = Environments {
        registry: &registry,
        runtime: foreign.runtime,
        images: foreign.images,
        now: &now,
    };
    let order = Order {
        request_id: accepted.clone(),
        place: Place::New(name),
        distribution,
        release,
        arch,
        shares: Vec::new(),
        restore: None,
    };
    let built = environments.build(&order, progress)?;
    let id = built.environment.environment.environment_id;
    Ok((id, !built.transitions.is_empty()))
}

/// What a proposal says to a person.
pub fn proposal_lines(proposal: &EnvironmentProposal) -> Vec<String> {
    let content = &proposal.content;
    let size = content.download_bytes.map_or_else(
        || "an unknown size".to_owned(),
        |bytes| format!("{} MiB", bytes.div_ceil(1 << 20)),
    );
    let mut lines = vec![
        format!(
            "Scud could make the environment `{}` of {} {} for you, from {}@{}:",
            content.name,
            content.distribution,
            content.release,
            content.image.origin,
            content.image.manifest_digest
        ),
        format!("  download: {size}, and then its package lists"),
        "  it could reach:".to_owned(),
    ];
    lines.extend(
        content
            .access
            .iter()
            .map(|row| format!("    {}: {}", row.resource, row.effective)),
    );
    lines
}

pub fn question(proposal: &EnvironmentProposal) -> String {
    let lines: String = proposal_lines(proposal)
        .iter()
        .map(|line| plain(line) + "\n")
        .collect();
    lines + "Make this environment? The package has a plan of its own afterwards. [y/N] "
}

pub fn fit_lines(fits: &[EnvironmentFit]) -> Vec<String> {
    let lines = fits.iter().map(|fit| {
        let reasons: Vec<_> = fit.misfits.iter().map(ToString::to_string).collect();
        let generation = fit.generation.map_or(0, |generation| generation.0);
        let verdict = match (
            &reasons[..],
            fit.misfits.iter().all(|one| one.is_a_choice()),
        ) {
            ([], _) => "fits".to_owned(),
            (reasons, true) => format!("{}; `--env` takes it all the same", reasons.join(", ")),
            (reasons, false) => reasons.join(", "),
        };
        format!(
            "Environment {} ({}, generation {generation}): {verdict}",
            fit.name, fit.environment_id
        )
    });
    lines.collect()
}
