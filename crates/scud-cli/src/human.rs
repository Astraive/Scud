//! Text for people. Programs read the JSON envelope instead.

use std::{collections::BTreeMap, fmt::Display};

use scud_core::{
    Action, ActionCause, CatalogDetail, ChangeCause, Decision, Diagnostic, EffectiveSettings,
    Envelope, Freshness, InstalledPackage, Inventory, NoRecovery, Owner, PackageCandidate,
    PackageIndex, Payload, Placement, Plan, Proposal, Receipt, Recovery, Removal, Requester,
    RootResults, Routing, Scope, Setting, Severity, SourceReport, SourceReview, SourceSwitch,
    Status, Trust,
};

use crate::{doctor, exports, inspect, intents, placement};

/// Replaces control characters and the invisible ones that change the direction of text, so text
/// from a backend can neither drive the terminal nor reorder a line.
pub fn plain(text: &str) -> String {
    let unsafe_in_line = |c: char| {
        c.is_control()
            || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
    };
    text.replace(unsafe_in_line, "\u{fffd}")
}

/// `error[backend-unavailable]: backend ...`, on one line.
pub fn diagnostic(diagnostic: &Diagnostic) -> String {
    let severity = match diagnostic.severity {
        Severity::Warning => "warning",
        Severity::Error => "error",
    };
    plain(&format!(
        "{severity}[{}]: {}",
        diagnostic.code, diagnostic.message
    ))
}

/// Only descriptions are cut to `width`. An identity is always written in full.
pub fn render(envelope: &Envelope, width: Option<usize>) -> String {
    let lines = lines(envelope, width);
    lines.iter().map(|line| plain(line) + "\n").collect()
}

fn lines(envelope: &Envelope, width: Option<usize>) -> Vec<String> {
    let place = envelope.target.as_ref().map_or_else(String::new, |target| {
        format!(" in {}", target.environment_id)
    });
    match &envelope.payload {
        Some(Payload::Search {
            candidates,
            total,
            offset,
            indexes,
            sources,
        }) => {
            let mut lines = Vec::new();
            for found in candidates {
                lines.push(identity(&found.candidate));
                if let Some(description) = &found.candidate.description {
                    lines.push(clip(&format!("    {description}"), width));
                }
                lines.extend(place_line(&found.placement));
            }
            if candidates.len() < *total {
                lines.push(format!(
                    "{} of {total} matches, after the first {offset}.",
                    candidates.len()
                ));
            }
            if *total == 0 {
                lines.push(format!("No matching packages{place}."));
            }
            lines.extend(looked_through(indexes, sources));
            lines
        }
        Some(Payload::Info {
            package,
            indexes,
            sources,
        }) => {
            let mut lines = detail_lines(package);
            lines.extend(looked_through(indexes, sources));
            lines
        }
        Some(Payload::Refresh { indexes, sources }) => {
            let mut lines: Vec<_> = sources.iter().map(source_line).collect();
            if let Some(target) = &envelope.target {
                let native = match target.owner.scope() {
                    Scope::User => "",
                    Scope::System => " The native ones were not changed.",
                };
                lines.push(format!(
                    "Fetched package lists{place}: {}.{native}",
                    list_ages(indexes)
                ));
            }
            lines
        }
        Some(Payload::Sources { sources }) if sources.is_empty() => {
            vec!["No sources.".to_owned()]
        }
        Some(Payload::Sources { sources }) => sources.iter().map(source_line).collect(),
        Some(Payload::SourceReview { review }) => {
            let mut lines = review_lines(review);
            if !review.approved {
                lines.push("Nothing was approved.".to_owned());
                lines.push(format!(
                    "To approve exactly this: scud sources approve {} --policy {}",
                    review.policy.source_id, review.policy_revision
                ));
            }
            lines
        }
        Some(Payload::SourceSwitch { switch }) => switch_lines(switch, envelope.status),
        Some(Payload::Inventory(inventory)) => {
            let authority = envelope
                .target
                .as_ref()
                .map_or("unknown", |target| target.backend.as_str());
            inventory_lines(inventory, &place, authority)
        }
        Some(Payload::Settings(settings)) => settings_lines(settings),
        Some(Payload::Environment(payload)) => crate::environments::lines(payload),
        Some(Payload::PendingPlan { pending, routing }) => {
            let detail = &pending.package.detail;
            let size = |size: &Option<String>| size.clone().unwrap_or_else(|| "unknown".to_owned());
            let mut lines = vec![format!(
                "{} {}, not solved:",
                pending.change,
                identity(&detail.candidate)
            )];
            lines.extend(pending.missing.iter().map(|missing| {
                let userland = [&missing.distribution, &missing.release]
                    .into_iter()
                    .flatten();
                let userland: Vec<_> = userland.map(String::as_str).collect();
                format!(
                    "  missing: an environment of {} for {}",
                    userland.join(" "),
                    missing.arch
                )
            }));
            lines.push(format!(
                "  this package alone: download {}, installed {}",
                size(&detail.download_size_raw),
                size(&detail.installed_size_raw)
            ));
            lines.push(
                "  which other packages it needs is unknown until that environment exists"
                    .to_owned(),
            );
            lines.extend(routing_lines(routing));
            lines.extend(pending.proposal.iter().flat_map(placement::proposal_lines));
            lines.push(
                "Incomplete preview without a plan ID. Nothing was created or changed.".to_owned(),
            );
            if let Some(proposal) = &pending.proposal {
                lines.push(format!(
                    "To make exactly that environment: scud install '{}' --new-env {}",
                    routing.request, proposal.id
                ));
            }
            lines
        }
        Some(Payload::Routing { routing }) => routing_lines(routing),
        Some(Payload::Retention { retention }) => intents::retention_lines(retention),
        Some(Payload::Release { release }) => intents::release_lines(release),
        Some(Payload::Export { change }) => exports::lines(change),
        Some(Payload::Exports { exports }) => exports::inspected_lines(exports),
        Some(Payload::Handler { handler }) => exports::handler_lines(handler),
        Some(Payload::Plan {
            plan,
            routing,
            requester,
            removal,
            recovery,
            repairs,
        }) => {
            let mut lines = plan_lines(plan);
            lines.extend(
                repairs
                    .iter()
                    .map(|id| format!("  finishes operation {id}")),
            );
            lines.extend(
                removal
                    .iter()
                    .flat_map(|removal| intents::removal_lines(removal)),
            );
            lines.extend(recovery.iter().flat_map(|one| recovery_lines(one, None)));
            lines.extend(routing.iter().flat_map(|routing| routing_lines(routing)));
            lines.push("Preview only. Nothing was changed.".to_owned());
            if plan.is_applicable() {
                let package = plan.package.as_ref();
                let package = package.map_or_else(String::new, |name| format!(" '{name}'"));
                let without = match is_declined(recovery.as_ref()) {
                    true => " --no-checkpoint",
                    false => "",
                };
                lines.push(format!(
                    "To apply exactly this plan: scud {}{package}{}{}{without} --plan {}",
                    plan.change,
                    requester_option(requester.as_ref()),
                    environment_option(plan),
                    plan.id
                ));
            }
            lines
        }
        Some(Payload::Receipt { receipt, exports }) => {
            let mut lines = receipt_lines(receipt);
            lines.extend(exports.iter().flat_map(exports::lines));
            lines
        }
        Some(Payload::History { operations }) if operations.is_empty() => {
            vec!["No operations.".to_owned()]
        }
        Some(Payload::History { operations }) => {
            operations.iter().flat_map(receipt_lines).collect()
        }
        Some(Payload::Roots(results)) => roots_lines(results, width),
        Some(Payload::Diagnosis(diagnosis)) => doctor::lines(diagnosis),
        Some(Payload::Inspection(inspection)) => inspect::lines(inspection),
        None => Vec::new(),
    }
}

/// Every root with its own result, and how many there are of each kind.
fn roots_lines(results: &RootResults, width: Option<usize>) -> Vec<String> {
    let mut all = Vec::new();
    let mut ends = BTreeMap::<&str, usize>::new();
    let mut next = Vec::new();
    let mut without = "";
    for root in &results.roots {
        let end = match (&root.payload, root.status) {
            (Some(Payload::Plan { .. }), Status::Success) => "only planned",
            (_, Status::Success) => "updated",
            (Some(Payload::Receipt { receipt, .. }), Status::Unchanged)
                if receipt.approval.is_some() =>
            {
                "updated before"
            }
            (_, Status::Unchanged) => "nothing to do",
            _ => "not as asked",
        };
        *ends.entry(end).or_default() += 1;
        let name = root.target.as_ref().map(|target| &target.name);
        all.push(format!(
            "== {}: {end}",
            name.map_or("Unknown", String::as_str)
        ));
        all.extend(lines(root, width));
        all.extend(root.diagnostics.iter().map(diagnostic));
        if let Some(Payload::Plan { plan, recovery, .. }) = &root.payload
            && plan.is_applicable()
            && (!plan.proposal.requires_root || results.owner_uid == 0)
        {
            next.push(format!(" --plan {}", plan.id));
            if is_declined(recovery.as_ref()) {
                without = " --no-checkpoint";
            }
        }
    }
    let ends: Vec<_> = ends
        .iter()
        .map(|(end, count)| format!("{count} {end}"))
        .collect();
    all.push(format!("Roots: {}.", ends.join(", ")));
    all.push(format!(
        "They are the environments of user {} and the host. Environments of other users are not \
         among them.",
        results.owner_uid
    ));
    if !next.is_empty() {
        all.push(format!(
            "To apply exactly these plans: scud update --all{without}{}",
            next.concat()
        ));
    }
    all
}

/// `arch:extra/jq 1.8.1-1 x86_64`. The first word is also what `scud info` takes.
fn identity(found: &PackageCandidate) -> String {
    format!(
        "{}:{}/{} {} {}",
        found.source_id, found.repository, found.name, found.version_raw, found.arch
    )
}

fn clip(line: &str, width: Option<usize>) -> String {
    match width {
        Some(width) if line.chars().count() > width => {
            let kept: String = line.chars().take(width.saturating_sub(1)).collect();
            kept + "\u{2026}"
        }
        _ => line.to_owned(),
    }
}

/// `core of 2026-12-15T05:00:00Z, extra is missing`
fn list_ages(indexes: &[PackageIndex]) -> String {
    let lists: Vec<_> = indexes
        .iter()
        .map(|index| match &index.published_at {
            Some(time) => format!("{} of {time}", index.repository),
            None => format!("{} is missing", index.repository),
        })
        .collect();
    lists.join(", ")
}

/// Says how old the package lists are that were looked through.
fn index_line(indexes: &[PackageIndex]) -> String {
    if indexes.is_empty() {
        "No package list was looked through.".to_owned()
    } else {
        format!(
            "Package lists: {}. Nothing was refreshed.",
            list_ages(indexes)
        )
    }
}

/// `    installed in native (1.8.1-1)`. Nothing when there is nothing to tell apart.
fn place_line(placement: &Placement) -> Option<String> {
    let mut parts = Vec::new();
    if placement.cpu_fits == Some(false) {
        parts.push("for another CPU than this machine's".to_owned());
    }
    if !placement.applications.is_empty() {
        let names: Vec<_> = placement
            .applications
            .iter()
            .map(|id| id.as_str())
            .collect();
        parts.push(format!("application {}", names.join(" and ")));
    }
    match &placement.installed {
        None => parts.push("not known whether it is installed".to_owned()),
        Some(installed) if installed.is_empty() => {}
        Some(installed) => {
            let places: Vec<_> = installed
                .iter()
                .map(|instance| format!("{} ({})", instance.environment_id, instance.version_raw))
                .collect();
            parts.push(format!("installed in {}", places.join(" and ")));
        }
    }
    (!parts.is_empty()).then(|| format!("    {}", parts.join(", ")))
}

/// Which lists and which other sources a result comes from, and how old they are.
fn looked_through(indexes: &[PackageIndex], sources: &[SourceReport]) -> Vec<String> {
    let configured = || {
        sources
            .iter()
            .filter(|source| source.trust != Trust::Native)
    };
    let mut lines = Vec::new();
    if !indexes.is_empty() || configured().next().is_none() {
        lines.push(index_line(indexes));
    }
    lines.extend(configured().map(source_line));
    lines
}

/// `ubuntu-24.04 (ubuntu 24.04, apt): approved, metadata of ... fetched at ...`
fn source_line(source: &SourceReport) -> String {
    let release: Vec<_> = [&source.distribution, &source.release]
        .into_iter()
        .flatten()
        .map(String::as_str)
        .chain([source.ecosystem.as_str()])
        .collect();
    let trust = match source.trust {
        Trust::Native => "trusted as the native package manager is configured",
        Trust::Approved => "approved",
        Trust::NotApproved => "not approved yet",
        Trust::Changed => "changed since it was approved, so it has to be approved again",
        Trust::Disabled => "disabled",
        Trust::Excluded => "excluded by policy.allowed_sources",
        Trust::NoKeys => "without a readable keyring",
    };
    let mut line = format!(
        "Source {} ({}): {trust}",
        source.source_id,
        release.join(" ")
    );
    if let (Some(snapshot), Some(fetched_at)) = (&source.snapshot, &source.fetched_at) {
        line += &format!(
            ", metadata of {} fetched at {fetched_at}",
            snapshot.published_at
        );
    }
    line += match source.freshness {
        None | Some(Freshness::Fetched) => "",
        Some(Freshness::Retained) => ", kept because a later attempt failed",
        Some(Freshness::Expired) => ", too old",
        Some(Freshness::Unavailable) => match &source.snapshot {
            None => ", no metadata",
            Some(set) if Some(&set.policy_revision) == source.policy_revision.as_ref() => {
                ", changed on the disk since then, so it needs a refresh"
            }
            Some(_) => ", not checked under the current policy",
        },
    };
    if let Some((at, failure)) = source
        .last_attempt
        .as_ref()
        .and_then(|attempt| Some((&attempt.at, attempt.failure.as_ref()?)))
    {
        line += &format!("; the attempt at {at} failed: {failure}");
    }
    line
}

/// The whole policy and the question whether to trust it.
pub fn approval_question(review: &SourceReview) -> String {
    let lines: String = review_lines(review)
        .iter()
        .map(|line| plain(line) + "\n")
        .collect();
    lines + "Trust this source? [y/N] "
}

fn review_lines(review: &SourceReview) -> Vec<String> {
    let policy = &review.policy;
    let repositories: Vec<_> = policy
        .repositories
        .iter()
        .map(|name| name.as_str())
        .collect();
    let mut lines = vec![
        format!(
            "Source {}: {} {} for {}, {}`{}`, repositories {}",
            policy.source_id,
            policy.distribution,
            policy.release,
            policy.arch,
            policy
                .suite
                .as_ref()
                .map_or_else(String::new, |suite| format!("suite {suite} of ")),
            policy.origin,
            repositories.join(", ")
        ),
        format!("Keys that may sign it: {}", review.keys.join(", ")),
        format!("Keyring: SHA-256 {}", policy.keyring_sha256),
    ];
    if let Some(earlier) = &review.replaces {
        lines.push(format!(
            "It replaces the policy that user {} approved at {}. Metadata from before is not used \
             any more.",
            earlier.actor_uid, earlier.approved_at
        ));
    }
    lines.push(format!("Policy: {}", review.policy_revision));
    if review.approved {
        lines.push("Approved, for this user and this source alone.".to_owned());
    }
    lines
}

fn switch_lines(switch: &SourceSwitch, status: Status) -> Vec<String> {
    let id = &switch.source_id;
    let mut lines = vec![match (switch.enabled, switch.applied) {
        (_, false) if status == Status::Unchanged => format!("Source {id} is so already."),
        (true, _) => format!("Source {id} is enabled again."),
        (false, true) => format!("Source {id} is disabled."),
        (false, false) => format!("Preview only. Source {id} would be disabled."),
    }];
    if switch.enabled {
        return lines;
    }
    for blocked in &switch.blocked {
        let changes: Vec<_> = blocked.changes.iter().map(ToString::to_string).collect();
        lines.push(format!(
            "Not possible in {} without it: {}",
            blocked.environment_id,
            changes.join(", ")
        ));
    }
    lines.push(match &switch.dependants {
        None => "It is not known which installed packages came from it.".to_owned(),
        Some(packages) if packages.is_empty() => "No installed package came from it.".to_owned(),
        Some(packages) => {
            let names: Vec<_> = packages
                .iter()
                .map(|package| package.name.as_str())
                .collect();
            format!(
                "{} installed packages stay and get no updates from it: {}",
                packages.len(),
                names.join(", ")
            )
        }
    });
    lines
}

fn detail_lines(package: &CatalogDetail) -> Vec<String> {
    let (placement, package) = (&package.placement, &package.detail);
    let licenses = package.licenses.as_ref().map(|names| names.join(", "));
    let mut lines = vec![identity(&package.candidate)];
    lines.extend(place_line(placement));
    for (label, value) in [
        ("description", &package.candidate.description),
        ("url", &package.url),
        ("licenses", &licenses),
        ("download size", &package.download_size_raw),
        ("installed size", &package.installed_size_raw),
    ] {
        lines.push(format!(
            "  {label}: {}",
            value.as_deref().unwrap_or("unknown")
        ));
    }
    lines
}

/// Every candidate and why it was chosen or not.
fn routing_lines(routing: &Routing) -> Vec<String> {
    let considered = routing.considered.iter().map(|considered| {
        format!(
            "Considered {}: {}",
            identity(&considered.entry.candidate),
            decision(considered.decision)
        )
    });
    considered
        .chain(placement::fit_lines(&routing.environments))
        .collect()
}

pub fn decision(decision: Decision) -> &'static str {
    match decision {
        Decision::Selected => "selected",
        Decision::NativePreferred => "native packages come first; name the source to get this one",
        Decision::OtherRepositoryFirst => "pacman prefers another repository",
        Decision::Ambiguous => "fits as well as another one; name the source",
        Decision::SourceDisabled => "its source is disabled",
        Decision::SourceExcluded => "its source is excluded by policy.allowed_sources",
        Decision::PolicyChanged => {
            "its source has no metadata that was checked under an approved policy"
        }
        Decision::StaleMetadata => "the metadata of its source is too old; refresh it",
        Decision::WrongArchitecture => "it is for another CPU",
        Decision::HostOnly => "it is a part of the machine, which no environment has",
    }
}

/// What leads a later command to the same environment. The machine's own packages need nothing.
fn environment_option(plan: &Plan) -> String {
    match plan.target.owner {
        Owner::System => String::new(),
        Owner::User { .. } => format!(" --env {}", plan.target.environment_id),
    }
}

/// The whole plan and the question whether to apply it.
pub fn question(
    plan: &Plan,
    repairs: &[String],
    removal: Option<&Removal>,
    recovery: &Recovery,
) -> String {
    let lines: String = plan_lines(plan)
        .into_iter()
        .chain(repair_lines(repairs))
        .chain(removal.into_iter().flat_map(intents::removal_lines))
        .chain(recovery_lines(recovery, None))
        .map(|line| plain(&line) + "\n")
        .collect();
    lines + "Apply this plan? [y/N] "
}

fn repair_lines(repairs: &[String]) -> impl Iterator<Item = String> {
    repairs
        .iter()
        .map(|id| format!("  finishes operation {id}"))
}

/// Whether a later command has to say again that it wants no checkpoint.
fn is_declined(recovery: Option<&Recovery>) -> bool {
    let reason = NoRecovery::Declined;
    recovery == Some(&Recovery::None { reason })
}

/// The way back, before a change or after the operation with this ID.
fn recovery_lines(recovery: &Recovery, operation: Option<&str>) -> Vec<String> {
    let (id, excluded, bytes, problems) = match recovery {
        Recovery::None { reason } => return vec![format!("  no way back: {reason}")],
        Recovery::Checkpoint {
            id,
            excluded,
            bytes,
            problems,
        } => (id, excluded.join(", "), mib(*bytes), problems),
    };
    let mut lines = match (id, operation) {
        (Some(id), Some(operation)) => vec![
            format!("  checkpoint {id}, without {excluded}"),
            format!("  to go back to it, as long as it is kept: scud rollback {operation}"),
        ],
        _ => vec![format!(
            "  way back: first a checkpoint of {bytes} MiB, which ends the root for a moment and \
             leaves out {excluded}"
        )],
    };
    lines.extend(problems.iter().map(|problem| {
        format!("  the checkpoint is not possible right now, and nothing is updated without it: {problem}")
    }));
    lines
}

/// Rounded up, so that something is never nothing.
pub fn mib(bytes: u64) -> u64 {
    bytes.div_ceil(1 << 20)
}

/// Without it, a copied command would ask for somebody else.
fn requester_option(requester: Option<&Requester>) -> String {
    match requester {
        None | Some(Requester::Manual) => String::new(),
        Some(requester) => format!(" --for {requester}"),
    }
}

fn plan_lines(plan: &Plan) -> Vec<String> {
    let Proposal {
        actions,
        trust,
        blockers,
        impact,
        leftovers,
        requires_root,
        synchronizes,
        remarks,
        indexes,
        ..
    } = &plan.proposal;
    let mut lines = vec![format!(
        "{} in {}, planned by {}:",
        change(plan),
        plan.target.environment_id,
        plan.target.backend
    )];
    lines.extend(
        actions
            .iter()
            .map(|action| format!("  {}", action_line(action))),
    );
    if *synchronizes {
        let names = plan.proposal.inputs.package_lists.keys();
        let names: Vec<_> = names.map(String::as_str).collect();
        lines.push(format!(
            "  replace the native package lists: {}",
            names.join(", ")
        ));
    } else if actions.is_empty() {
        lines.push(match plan.is_applicable() {
            true => "  no package changes".to_owned(),
            false => "  no complete set of changes".to_owned(),
        });
    }
    lines.extend(trust.iter().map(|source| {
        format!(
            "Signatures: {} {}",
            source.repository,
            if source.release_signed {
                "has a trusted one on its release, which names the digest of every package"
            } else if source.signature_required {
                "needs one by a trusted key for every package"
            } else {
                "does not need one"
            }
        )
    }));
    let unknown = || "unknown".to_owned();
    if !actions.is_empty() {
        let cached = match impact.cached.as_slice() {
            [] => String::new(),
            names => format!(", {} already in the cache", names.join(", ")),
        };
        let download = impact.download_bytes;
        lines.extend([
            format!(
                "Download: {}{cached}",
                download.map_or_else(unknown, |bytes| format!("{bytes} bytes"))
            ),
            format!(
                "Installed size: {}",
                impact
                    .installed_change_raw
                    .as_ref()
                    .map_or_else(unknown, |size| format!("{size}, rounded"))
            ),
            format!(
                "Services that start or restart: {}",
                match &impact.services {
                    None => unknown(),
                    Some(names) if names.is_empty() => "none".to_owned(),
                    Some(names) => names.join(", "),
                }
            ),
            format!(
                "Restart needed: {}",
                match impact.restart_required {
                    None => "unknown",
                    Some(true) => "yes",
                    Some(false) => "no",
                }
            ),
        ]);
    }
    if let Some(leftovers) = leftovers {
        for (label, names) in [
            ("Not needed afterwards, but kept", &leftovers.unneeded),
            (
                "Changed configuration, kept under another name",
                &leftovers.kept_configuration,
            ),
        ] {
            let names = match names {
                None => unknown(),
                Some(names) if names.is_empty() => continue,
                Some(names) => names.join(", "),
            };
            lines.push(format!("{label}: {names}"));
        }
    }
    if !indexes.is_empty() {
        lines.push(format!("Package lists: {}", list_ages(indexes)));
    }
    lines.extend(
        remarks
            .iter()
            .map(|text| format!("{}: {text}", plan.target.backend)),
    );
    lines.extend(
        blockers
            .iter()
            .map(|blocker| format!("Blocked: {}", blocker.message)),
    );
    if *requires_root {
        lines.push("Permission: applying it needs root".to_owned());
    }
    lines.push(format!("Plan: {}", plan.id));
    lines
}

/// `install jq`, or only `update`
fn change(plan: &Plan) -> String {
    let package = plan.package.as_ref();
    package.map_or_else(
        || plan.change.to_string(),
        |package| format!("{} {package}", plan.change),
    )
}

fn action_line(action: &Action) -> String {
    let versions = [&action.before_version_raw, &action.after_version_raw];
    let mut versions: Vec<_> = versions.into_iter().flatten().map(String::as_str).collect();
    versions.dedup();
    let origin = action.artifact.as_ref().map_or_else(String::new, |found| {
        format!("{}:{}/", found.source_id, found.repository)
    });
    let cause = match &action.cause {
        ActionCause::Requested => "requested".to_owned(),
        ActionCause::Dependency => "dependency".to_owned(),
        ActionCause::Update => "update".to_owned(),
        ActionCause::Repair => "repair".to_owned(),
        ActionCause::ReplacedBy { name } => format!("replaced by {name}"),
    };
    format!(
        "{} {origin}{} {} {}, {cause}",
        action.effect,
        action.name,
        versions.join(" -> "),
        action.arch
    )
}

fn receipt_lines(receipt: &Receipt) -> Vec<String> {
    let plan = &receipt.plan;
    let mut lines = vec![format!(
        "{} in {}: {}",
        change(plan),
        plan.target.environment_id,
        receipt
            .outcome
            .as_ref()
            .map_or_else(|| "outcome not known".to_owned(), |o| o.state.to_string())
    )];
    let state = |package: &Option<InstalledPackage>| {
        package.as_ref().map_or_else(
            || "absent".to_owned(),
            |package| format!("{} {}", package.version_raw, package.reason),
        )
    };
    if let Some(outcome) = &receipt.outcome {
        lines.extend(outcome.changes.iter().filter_map(|change| {
            let package = change.after.as_ref().or(change.before.as_ref())?;
            Some(format!(
                "  {} {}: {} -> {}",
                package.name,
                package.arch,
                state(&change.before),
                state(&change.after)
            ))
        }));
        lines.extend(outcome.problems.iter().map(|text| format!("  {text}")));
    }
    if let Some(completion) = &receipt.completion {
        let messages = completion.messages.iter();
        lines.extend(messages.map(|text| format!("  {}: {text}", plan.target.backend)));
        let files = completion.new_configuration.iter();
        lines.extend(files.map(|file| format!("  compare and merge: {file}")));
    }
    let repairs = receipt.repairs.iter();
    lines.extend(repairs.map(|id| format!("  a repair of operation {id}")));
    let operation = receipt.operation_id.as_deref();
    lines.extend(
        receipt
            .recovery
            .iter()
            .flat_map(|recovery| recovery_lines(recovery, operation)),
    );
    lines.push(match &receipt.operation_id {
        Some(id) => format!("  operation {id}, started at {}", receipt.started_at),
        None => "  not recorded".to_owned(),
    });
    lines.extend(receipt.events.iter().map(|event| {
        let (ordinal, state) = (event.ordinal, event.state);
        format!(
            "    {ordinal}. {state} at {}, by {}",
            event.at, event.authority
        )
    }));
    lines
}

fn inventory_lines(inventory: &Inventory, place: &str, authority: &str) -> Vec<String> {
    let observation = &inventory.observation;
    let generation = observation.generation.map_or_else(
        || "not recorded".to_owned(),
        |generation| format!("generation {}", generation.0),
    );
    let mut lines = vec![format!(
        "{}{place}: {} packages, reported by {authority} at {}, {generation}",
        if inventory.current {
            "Installed"
        } else {
            "Last known, may be out of date"
        },
        observation.packages.len(),
        observation.observed_at
    )];
    lines.extend(observation.packages.iter().map(|observed| {
        let package = &observed.package;
        format!(
            "{} {} {} {}",
            package.name, package.version_raw, package.arch, package.reason
        )
    }));
    if !observation.changes.is_empty() {
        lines.push(format!(
            "Changed since the generation before, first seen at {}:",
            observation.first_observed_at
        ));
    }
    let state = |package: &Option<InstalledPackage>| {
        package.as_ref().map_or_else(
            || "absent".to_owned(),
            |package| format!("{} {}", package.version_raw, package.reason),
        )
    };
    lines.extend(observation.changes.iter().filter_map(|change| {
        let package = change.after.as_ref().or(change.before.as_ref())?;
        Some(format!(
            "  {}{} {} {}: {} -> {}",
            match change.cause {
                ChangeCause::External => "outside Scud, ",
                ChangeCause::Operation => "by Scud, ",
            },
            change.kind,
            package.name,
            package.arch,
            state(&change.before),
            state(&change.after)
        ))
    }));
    for intent in &inventory.intents {
        if let Some(since) = &intent.missing_since {
            lines.push(format!(
                "Missing since {since}: {} asked for `{}`, last seen as {}",
                intent.requester, intent.requested, intent.instance
            ));
        }
    }
    lines
}

fn settings_lines(settings: &EffectiveSettings) -> Vec<String> {
    let mut lines = setting_lines("scope", &settings.scope);
    match &settings.environment {
        Some(environment) => lines.extend(setting_lines("environment", environment)),
        None => lines.push("environment is not set".to_owned()),
    }
    let Some(sources) = &settings.sources else {
        lines.push("sources are not restricted".to_owned());
        return lines;
    };
    let permitted: Vec<_> = sources
        .permitted
        .iter()
        .map(|source| source.as_str())
        .collect();
    lines.push(match permitted.as_slice() {
        [] => "no source is permitted".to_owned(),
        _ => format!("sources = {}", permitted.join(", ")),
    });
    lines.extend(
        sources
            .limits
            .iter()
            .map(|limit| format!("  limited by {}", limit.origin)),
    );
    lines.extend(sources.refused.iter().map(|refused| {
        format!(
            "  {} is requested by {} but excluded by {}",
            refused.source_id, refused.requested_by, refused.excluded_by
        )
    }));
    lines
}

fn setting_lines<T: Display>(name: &str, setting: &Setting<T>) -> Vec<String> {
    let mut lines = vec![format!(
        "{name} = {}, from {}",
        setting.value, setting.origin
    )];
    lines.extend(
        setting
            .overridden
            .iter()
            .map(|lost| format!("  overrides {}, from {}", lost.value, lost.origin)),
    );
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backend_text_cannot_drive_the_terminal() {
        assert_eq!(plain("jq\u{1b}[2J\n1.7"), "jq\u{fffd}[2J\u{fffd}1.7");
        assert_eq!(plain("a\u{202e}cba\u{2069}"), "a\u{fffd}cba\u{fffd}");
    }
}
