//! `scud inspect`: one recorded operation as somebody else may read it.
//!
//! What it shows is chosen field by field. Every record is taken apart completely here, so a new
//! field does not compile before somebody decides about it. `docs/decisions/scud-txn-007.md` has
//! the reasons.

use std::{collections::BTreeSet, path::PathBuf};

use scud_core::{
    Action, Approval, Asked, Cause, CheckpointId, CheckpointNow, Completion, EffectiveSettings,
    Envelope, EnvironmentError, Error, Event, InspectedAction, InspectedApproval, InspectedChange,
    InspectedOutcome, InspectedPackage, InspectedPlace, InspectedPlan, InspectedRecovery,
    InspectedStep, InspectedSystem, InspectedText, Inspection, InstalledPackage, LeftOut,
    Leftovers, Operation, Outcome, Owner, PackageSelector, Payload, Plan, Proposal, Receipt,
    Recovery, Repository, Requester, RootGeneration, TargetIdentity, TextKind,
};

use crate::{Context, VERSION, change, doctor, environments, human, roots};

pub fn run(
    id: &str,
    with_messages: bool,
    settings: &EffectiveSettings,
    context: &Context,
) -> Result<Envelope, Error> {
    let operation = Operation::Inspect;
    let failed = |cause| Error::new(cause, Some(operation));
    let mut unreadable = None;
    let mut found = None;
    for records in change::records(context) {
        match records.journal.each() {
            Ok(entries) => {
                for entry in entries {
                    match entry {
                        Ok(entry) if entry.receipt.operation_id.as_deref() == Some(id) => {
                            found = Some(entry.receipt);
                        }
                        Ok(_) => {}
                        Err(error) => unreadable = Some(error),
                    }
                }
            }
            Err(error) => unreadable = Some(error),
        }
    }
    let receipt = found.ok_or_else(|| {
        failed(match unreadable {
            // It may be the one that is asked for.
            Some(error) => Cause::Journal(error.to_string()),
            None => Cause::UnknownOperation(id.to_owned()),
        })
    })?;
    let target = &receipt.plan.target;
    let recorded = roots::recorded(context);
    let mut views = recorded.iter().flatten().map(|view| &view.environment);
    let environment = views.find(|one| one.environment_id == target.environment_id);
    let root = environment.and_then(|one| one.generation(target.generation?));
    // The messages can name directories that only this record has.
    if with_messages && root.is_none() && target.owner != Owner::System {
        let unknown = EnvironmentError::Unknown(target.environment_id.to_string());
        return Err(failed(recorded.err().unwrap_or(unknown).into()));
    }
    let mut inspection = inspect(&receipt, root);
    let findings = doctor::findings(settings, context);
    let own = findings
        .iter()
        .filter(|finding| finding.environment_id.as_ref() == Some(&target.environment_id));
    inspection.findings = own.map(|finding| finding.code).collect();
    if let Some(InspectedRecovery::Checkpoint { id, now, .. }) = &mut inspection.recovery {
        *now = checkpoint(id, target, context);
    }
    if with_messages {
        let texts = texts(&receipt).into_iter();
        let private = Private::of(&receipt, root, context);
        inspection.messages = Some(
            texts
                .map(|(kind, text)| InspectedText {
                    kind,
                    text: private.replaced(text),
                })
                .collect(),
        );
    }
    let payload = Payload::Inspection(Box::new(inspection));
    Ok(Envelope::success(operation, None, payload))
}

/// What became of the checkpoint of an operation.
fn checkpoint(id: &CheckpointId, target: &TargetIdentity, context: &Context) -> CheckpointNow {
    let (Some(foreign), Ok(views)) = (&context.foreign, roots::environments(context)) else {
        return CheckpointNow::Unknown;
    };
    let mut views = views.iter().map(|view| &view.environment);
    let environment = views.find(|one| one.environment_id == target.environment_id);
    let Some(checkpoint) = environment.and_then(|one| one.checkpoint(id)) else {
        return CheckpointNow::Removed;
    };
    let owner = target.environment_id.as_str();
    let held = checkpoint.stored.as_ref();
    match held.map(|stored| foreign.runtime.holds(&stored.digest, owner)) {
        Some(Ok(true)) => CheckpointNow::Kept,
        Some(Ok(false)) => CheckpointNow::Missing,
        Some(Err(_)) | None => CheckpointNow::Unknown,
    }
}

/// What of a record is not shown, each thing once.
#[derive(Default)]
struct Hidden<'r> {
    names: BTreeSet<&'r str>,
    users: BTreeSet<u32>,
    requests: BTreeSet<&'r str>,
    paths: BTreeSet<&'r str>,
    addresses: BTreeSet<&'r str>,
    unexpected: usize,
}

impl<'r> Hidden<'r> {
    fn repository(&mut self, repository: &'r Repository) {
        let Repository {
            uri,
            suites,
            components,
            signed_by,
            snapshots: _,
        } = repository;
        self.addresses.insert(uri);
        self.names
            .extend(suites.iter().chain(components).map(String::as_str));
        self.paths.insert(signed_by);
    }
}

fn inspect(receipt: &Receipt, root: Option<&RootGeneration>) -> Inspection {
    let mut hidden = Hidden::default();
    let Receipt {
        operation_id,
        requester,
        asked,
        plan,
        approval,
        evidence,
        repairs,
        recovery,
        started_at,
        completion,
        outcome,
        events,
    } = receipt;
    if let Some(Requester::Profile(name) | Requester::Project(name)) = requester {
        hidden.names.insert(name.as_str());
    }
    // The plan has the same, and the environment that it became.
    if let Some(Asked {
        package: _,
        environment: _,
        scope: _,
    }) = asked
    {}
    let Plan {
        id,
        change,
        package,
        target,
        policy,
        proposal,
    } = plan;
    hidden
        .names
        .extend(policy.sources.iter().map(|source| source.as_str()));
    let package = package.as_ref().and_then(|text| {
        let selector = text.parse::<PackageSelector>();
        hidden.unexpected += usize::from(selector.is_err());
        Some(selector.ok()?.name.to_string())
    });
    let Proposal {
        inputs,
        nothing_to_do: _,
        actions,
        trust,
        blockers,
        requires_root: _,
        impact: _,
        leftovers,
        synchronizes: _,
        remarks: _,
        indexes,
        left_open: _,
    } = proposal;
    hidden
        .names
        .extend(inputs.package_lists.keys().map(String::as_str));
    hidden
        .names
        .extend(trust.iter().map(|trust| trust.repository.as_str()));
    hidden
        .names
        .extend(indexes.iter().map(|index| index.repository.as_str()));
    if let Some(Leftovers {
        unneeded: _,
        kept_configuration,
    }) = leftovers
    {
        hidden
            .paths
            .extend(kept_configuration.iter().flatten().map(String::as_str));
    }
    let mut versions: std::collections::BTreeMap<_, _> =
        [("scud".to_owned(), VERSION.to_owned())].into();
    for (name, version) in &inputs.authority {
        // The rest are digests of configuration files and the name of the root.
        if !["pacman", "apt", "dpkg", "dnf", "rpm"].contains(&name.as_str()) {
            continue;
        }
        match is_version(version) {
            true => drop(versions.insert(name.clone(), version.clone())),
            false => hidden.unexpected += 1,
        }
    }
    let shown = actions.iter().map(|action| {
        let Action {
            effect,
            // Of a package that is in this list too.
            cause: _,
            name,
            arch,
            before_version_raw,
            after_version_raw,
            reason: _,
            artifact,
        } = action;
        if let Some(artifact) = artifact {
            hidden.names.insert(&artifact.repository);
        }
        InspectedAction {
            effect: *effect,
            name: name.clone(),
            arch: arch.clone(),
            before: before_version_raw.clone(),
            after: after_version_raw.clone(),
        }
    });
    let plan = InspectedPlan {
        id: id.clone(),
        change: *change,
        package,
        actions: shown.collect(),
        blockers: blockers.iter().map(|blocker| blocker.code).collect(),
    };
    let TargetIdentity {
        environment_id,
        name,
        backend,
        owner,
        generation,
    } = target;
    if name != environment_id.as_str() {
        hidden.names.insert(name);
    }
    if let Owner::User { uid } = owner {
        hidden.users.insert(*uid);
    }
    let place = InspectedPlace {
        environment_id: environment_id.clone(),
        backend: backend.clone(),
        scope: owner.scope(),
        generation: *generation,
        system: root.map(|root| system(root, &mut hidden)),
    };
    let approval = approval.as_ref().map(|approval| {
        let Approval {
            plan: _,
            actor_uid,
            method,
            approved_at,
        } = approval;
        hidden.users.insert(*actor_uid);
        InspectedApproval {
            method: *method,
            at: approved_at.clone(),
        }
    });
    let mut history = Vec::<InspectedStep>::new();
    for event in events {
        let Event {
            transaction_id: _,
            request_id,
            environment_id: _,
            generation: _,
            plan: _,
            ordinal: _,
            state,
            at,
            authority,
        } = event;
        hidden.requests.insert(request_id.as_str());
        match authority {
            scud_core::Authority::User { uid } => drop(hidden.users.insert(*uid)),
            scud_core::Authority::Backend { id: _ } => {}
            scud_core::Authority::Scud { revision } => {
                let is_plain = revision
                    .split(' ')
                    .all(|word| is_version(word.trim_matches(['(', ')'])));
                match is_plain {
                    true => drop(versions.insert("recordedBy".to_owned(), revision.clone())),
                    false => hidden.unexpected += 1,
                }
            }
        }
        history.push(InspectedStep {
            state: *state,
            at: at.clone(),
            seconds: history.last().and_then(|last| at.seconds_since(&last.at)),
        });
    }
    let recovery = recovery.as_ref().and_then(|recovery| match recovery {
        Recovery::None { reason } => Some(InspectedRecovery::None { reason: *reason }),
        // Only a preview is without an ID, and no preview is recorded.
        Recovery::Checkpoint { id: None, .. } => {
            hidden.unexpected += 1;
            None
        }
        Recovery::Checkpoint {
            id: Some(id),
            excluded,
            bytes,
            problems: _,
        } => {
            let shared = excluded.iter().filter(|place| *place != "/home");
            hidden.paths.extend(shared.map(String::as_str));
            Some(InspectedRecovery::Checkpoint {
                id: id.clone(),
                bytes: *bytes,
                now: CheckpointNow::Unknown,
            })
        }
    });
    let failed_steps = completion.as_ref().map_or(0, |one| one.failed_steps.len());
    let configuration = completion.iter().flat_map(|one| &one.new_configuration);
    hidden.paths.extend(configuration.map(String::as_str));
    Inspection {
        operation_id: operation_id.clone().unwrap_or_default(),
        versions,
        place,
        plan,
        approval,
        repairs: repairs.clone(),
        verified_files: evidence.len(),
        started_at: started_at.clone(),
        history,
        reported_success: completion.as_ref().map(|completion| completion.succeeded),
        outcome: outcome.as_ref().map(|found| ending(found, failed_steps)),
        recovery,
        findings: Vec::new(),
        left_out: LeftOut {
            names: hidden.names.len(),
            users: hidden.users.len(),
            requests: hidden.requests.len(),
            paths: hidden.paths.len(),
            addresses: hidden.addresses.len(),
            messages: texts(receipt).len(),
            unexpected: hidden.unexpected,
        },
        messages: None,
    }
}

fn system<'r>(root: &'r RootGeneration, hidden: &mut Hidden<'r>) -> InspectedSystem {
    let RootGeneration {
        generation: _,
        state: _,
        request_id: _,
        // The checkpoint of an older operation, which is in the report of that one.
        restored_from: _,
        created_at: _,
        distribution,
        release,
        arch,
        image: _,
        repositories,
        backend: _,
        backend_version: _,
        root: _,
        guest: _,
        shares,
        starting_inventory: _,
        failure: _,
    } = root;
    repositories
        .iter()
        .for_each(|repository| hidden.repository(repository));
    hidden
        .paths
        .extend(shares.iter().map(|share| share.source.as_str()));
    InspectedSystem {
        distribution: distribution.to_string(),
        release: release.clone(),
        arch: arch.clone(),
    }
}

fn ending(outcome: &Outcome, failed_steps: usize) -> InspectedOutcome {
    let Outcome {
        state,
        observed_at,
        changes,
        problems,
    } = outcome;
    let package = |package: &Option<InstalledPackage>| {
        let InstalledPackage {
            name: _,
            arch: _,
            version_raw,
            reason,
            incomplete,
        } = package.as_ref()?;
        Some(InspectedPackage {
            version: version_raw.clone(),
            reason: *reason,
            incomplete: incomplete.is_some(),
        })
    };
    let changes = changes.iter().filter_map(|change| {
        let known = change.after.as_ref().or(change.before.as_ref())?;
        Some(InspectedChange {
            name: known.name.clone(),
            arch: known.arch.clone(),
            before: package(&change.before),
            after: package(&change.after),
        })
    });
    InspectedOutcome {
        state: *state,
        at: observed_at.clone(),
        changes: changes.collect(),
        problems: problems.len(),
        failed_steps,
    }
}

/// `7.1.0`, `2.8.3ubuntu1` or `5.4.1-2~rc1`, and nothing that could be a sentence or a path.
fn is_version(text: &str) -> bool {
    let plain = |c: char| c.is_ascii_alphanumeric() || ".+:~_-".contains(c);
    !text.is_empty() && text.len() <= 64 && text.chars().all(plain)
}

/// Everything in a record that somebody wrote for people.
fn texts(receipt: &Receipt) -> Vec<(TextKind, &str)> {
    let proposal = &receipt.plan.proposal;
    let blockers = proposal
        .blockers
        .iter()
        .map(|one| (TextKind::Blocker, &one.message));
    let remarks = proposal.remarks.iter().map(|text| (TextKind::Remark, text));
    let mut texts: Vec<_> = blockers.chain(remarks).collect();
    if let Some(Completion {
        succeeded: _,
        messages,
        failed_steps,
        new_configuration,
    }) = &receipt.completion
    {
        texts.extend(messages.iter().map(|text| (TextKind::Message, text)));
        texts.extend(failed_steps.iter().map(|text| (TextKind::FailedStep, text)));
        texts.extend(
            new_configuration
                .iter()
                .map(|text| (TextKind::NewConfiguration, text)),
        );
    }
    let problems = receipt.outcome.iter().flat_map(|outcome| &outcome.problems);
    let unmade = match &receipt.recovery {
        Some(Recovery::Checkpoint { problems, .. }) => problems.as_slice(),
        _ => &[],
    };
    let problems = problems.chain(unmade);
    texts.extend(problems.map(|text| (TextKind::Problem, text)));
    texts
        .into_iter()
        .map(|(kind, text)| (kind, text.as_str()))
        .collect()
}

/// What is replaced in free text. It only finds what it knows, so the text is never called safe.
#[derive(Default)]
struct Private {
    shared: Vec<String>,
    homes: Vec<PathBuf>,
    users: Vec<String>,
}

/// What can stand after a path or an address in a sentence. All of it is also allowed inside of
/// one, so only at the very end it is taken for a part of the sentence.
const AFTER: &[char] = &['"', '\'', '`', '(', ')', '[', ']', '{', '}', ',', ';', '|'];

/// Where a path or an address ends at the latest. That can be too much, and never too little.
fn end(text: &str) -> usize {
    let is_end = |c: char| c.is_whitespace() || "<>".contains(c);
    let word = &text[..text.find(is_end).unwrap_or(text.len())];
    word.trim_end_matches(AFTER).len()
}

impl Private {
    fn of(receipt: &Receipt, root: Option<&RootGeneration>, context: &Context) -> Self {
        let users = receipt
            .events
            .iter()
            .filter_map(|event| match event.authority {
                scud_core::Authority::User { uid } => Some(uid),
                _ => None,
            });
        let users: BTreeSet<_> = users.chain([context.actor_uid]).collect();
        let listed: Vec<_> = users.into_iter().filter_map(environments::listed).collect();
        let own = context
            .foreign
            .as_ref()
            .and_then(|foreign| foreign.home.clone());
        let shares = root.iter().flat_map(|root| &root.shares);
        Self {
            shared: shares
                .flat_map(|share| [share.source.clone(), share.target.clone()])
                .collect(),
            homes: listed
                .iter()
                .map(|(_, home)| home.clone())
                .chain(own)
                .collect(),
            users: listed.into_iter().map(|(name, _)| name).collect(),
        }
    }

    fn replaced(&self, text: &str) -> String {
        let mut text = without_addresses(&without_bare_addresses(text));
        let mut paths: Vec<_> = self
            .shared
            .iter()
            .map(|path| (path.clone(), "[shared directory]"))
            .chain(
                self.homes
                    .iter()
                    .map(|path| (path.display().to_string(), "[home]")),
            )
            .filter(|(path, _)| path.len() > 1)
            .collect();
        // One of them can be inside of another.
        paths.sort_by_key(|(path, _)| std::cmp::Reverse(path.len()));
        for (path, instead) in &paths {
            text = without_path(&text, path, instead);
        }
        // Whoever else has a home there.
        text = without_path(&text, "/home/", "[home]");
        for user in &self.users {
            text = without_word(&text, user, "[user]");
        }
        text
    }
}

/// Replaces a path and everything inside of it. What only begins with the same letters stays.
fn without_path(text: &str, path: &str, instead: &str) -> String {
    let mut result = String::new();
    let mut rest = text;
    while let Some(start) = rest.find(path) {
        let (before, found) = rest.split_at(start);
        let after = &found[path.len()..];
        result += before;
        let is_whole = path.ends_with('/')
            || !after.starts_with(|c: char| c.is_alphanumeric() || "._-".contains(c));
        if is_whole {
            result += instead;
            rest = &after[end(after)..];
        } else {
            result += path;
            rest = after;
        }
    }
    result + rest
}

/// Keeps the host of `alice@mirror.example:/a`, `alice:pw@mirror/a` and `mirror.example/a`, which
/// have no `://`.
fn without_bare_addresses(text: &str) -> String {
    let mut result = String::new();
    for word in text.split_inclusive(|c: char| c.is_whitespace() || "<>".contains(c)) {
        let start = word.find(|c| !AFTER.contains(&c)).unwrap_or(word.len());
        let (before, rest) = word.split_at(start);
        let (body, after) = rest.split_at(end(rest));
        match bare_address(body) {
            Some(shown) => result += &format!("{before}{shown}{after}"),
            None => result += word,
        }
    }
    result
}

fn bare_address(word: &str) -> Option<String> {
    if word.contains("://") {
        return None;
    }
    if let Some(at) = word.find('@')
        && word[..at].contains(':')
        && !word.starts_with('/')
    {
        // A user with a password, which can have an `@` too. What is behind it can be a single
        // name, because nothing else looks like this.
        let end = word[at..].find(['/', '?', '#']);
        let (authority, path) = word.split_at(end.map_or(word.len(), |end| at + end));
        let host = authority.rsplit('@').next().unwrap_or_default();
        let host = if is_host(host) { host } else { "[...]" };
        let path = if path.len() > 1 { "/[...]" } else { path };
        return Some(format!("[...]@{host}{path}"));
    }
    let (user, address) = match word.split_once('@') {
        Some((user, address)) if !user.is_empty() && !user.starts_with('/') => ("[...]@", address),
        _ => ("", word),
    };
    let end = address.find(['/', '?', '#']).unwrap_or(address.len());
    let (host, path) = address.split_at(end);
    if is_domain(host) && path.len() > 1 {
        return Some(format!("{user}{host}/[...]"));
    }
    // The form of `scp`, in which the host can be a single name. The path can have a `/` too.
    let (host, path) = address.split_once(':')?;
    let is_name = host.starts_with(|c: char| c.is_ascii_alphabetic()) && is_host(host);
    (!user.is_empty() && is_name && !path.is_empty()).then(|| format!("{user}{host}:[...]"))
}

/// `mirror.example:8080` or `10.0.0.1`, and not a file or a version with dots in it.
fn is_domain(text: &str) -> bool {
    let (name, port) = text.split_once(':').unwrap_or((text, ""));
    let labels: Vec<_> = name.split('.').collect();
    let plain = |label: &&str| {
        !label.is_empty() && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    };
    let is_number = |label: &&str| label.bytes().all(|byte| byte.is_ascii_digit());
    let last = labels.last().copied().unwrap_or_default();
    let is_top = last.len() > 1 && last.bytes().all(|byte| byte.is_ascii_alphabetic());
    labels.len() > 1
        && labels.iter().all(plain)
        && (is_top || (labels.len() == 4 && labels.iter().all(is_number)))
        && port.bytes().all(|byte| byte.is_ascii_digit())
}

/// Keeps `https://` and the host of each address.
fn without_addresses(text: &str) -> String {
    let mut result = String::new();
    let mut rest = text;
    while let Some(start) = rest.find("://") {
        let (before, found) = rest.split_at(start + 3);
        result += before;
        let (address, after) = found.split_at(end(found));
        let (authority, path) =
            address.split_at(address.find(['/', '?', '#']).unwrap_or(address.len()));
        let host = authority.rsplit('@').next().unwrap_or_default();
        if host.len() < authority.len() {
            result += "[...]@";
        }
        result += if is_host(host) { host } else { "[...]" };
        result += if path.len() > 1 { "/[...]" } else { path };
        rest = after;
    }
    result + rest
}

/// `mirror.example:8080` or `[fd00::1]:8080`. Anything else could be a user with a password.
fn is_host(text: &str) -> bool {
    let (name, port, others) = match text.strip_prefix('[') {
        Some(rest) => match rest.split_once(']') {
            Some((name, port)) => (name, port.strip_prefix(':').unwrap_or(port), ":.%"),
            None => return false,
        },
        None => {
            let (name, port) = text.split_once(':').unwrap_or((text, ""));
            (name, port, "-._")
        }
    };
    let is_known = |c: char| c.is_alphanumeric() || others.contains(c);
    name.chars().all(is_known) && port.chars().all(|c| c.is_ascii_digit())
}

fn without_word(text: &str, word: &str, instead: &str) -> String {
    if word.is_empty() {
        return text.to_owned();
    }
    let mut result = String::new();
    let mut rest = text;
    while let Some(start) = rest.find(word) {
        let (before, found) = rest.split_at(start);
        let after = &found[word.len()..];
        let in_word = |c: char| c.is_alphanumeric() || c == '_';
        let is_word = !before.ends_with(in_word) && !after.starts_with(in_word);
        result += before;
        result += if is_word { instead } else { word };
        rest = after;
    }
    result + rest
}

/// The text for people.
pub fn lines(inspection: &Inspection) -> Vec<String> {
    let Inspection { place, plan, .. } = inspection;
    let package = plan
        .package
        .as_ref()
        .map_or_else(String::new, |name| format!(" {name}"));
    let generation = place
        .generation
        .map_or_else(String::new, |one| format!(", generation {}", one.0));
    let system = place.system.as_ref().map_or_else(String::new, |system| {
        format!(
            ", {} {} {}",
            system.distribution, system.release, system.arch
        )
    });
    let mut lines = vec![
        format!(
            "Operation {}: {}{package}",
            inspection.operation_id, plan.change
        ),
        format!(
            "  in {} ({} scope, {}{generation}{system})",
            place.environment_id, place.scope, place.backend
        ),
    ];
    let repairs = inspection.repairs.iter();
    lines.extend(repairs.map(|id| format!("  finishes operation {id}")));
    let versions = inspection.versions.iter();
    let versions: Vec<_> = versions
        .map(|(name, version)| format!("{name} {version}"))
        .collect();
    lines.push(format!("  versions: {}", versions.join(", ")));
    lines.push(format!("  plan: {}", plan.id));
    let version = |version: &Option<String>| version.clone().unwrap_or_else(|| "absent".to_owned());
    lines.extend(plan.actions.iter().map(|action| {
        format!(
            "    {} {} {}: {} -> {}",
            action.effect,
            action.name,
            action.arch,
            version(&action.before),
            version(&action.after)
        )
    }));
    let blockers = plan
        .blockers
        .iter()
        .map(|code| format!("    blocked: {code}"));
    lines.extend(blockers);
    lines.push(match &inspection.approval {
        Some(approval) => format!(
            "  approved at {}, {} files verified",
            approval.at, inspection.verified_files
        ),
        None => "  nobody had to approve anything".to_owned(),
    });
    lines.push(format!("  started at {}", inspection.started_at));
    lines.extend(inspection.history.iter().map(|step| {
        let since = step
            .seconds
            .map_or_else(String::new, |seconds| format!(", {seconds} s later"));
        format!("    {} at {}{since}", step.state, step.at)
    }));
    lines.push(format!(
        "  the package manager reported: {}",
        match inspection.reported_success {
            None => "nothing",
            Some(true) => "success",
            Some(false) => "a failure",
        }
    ));
    match &inspection.outcome {
        None => lines.push("  outcome: not known".to_owned()),
        Some(outcome) => {
            lines.push(format!(
                "  outcome: {}, seen at {}, {} differences from the plan, {} failed steps",
                outcome.state, outcome.at, outcome.problems, outcome.failed_steps
            ));
            let state = |package: &Option<InspectedPackage>| match package {
                None => "absent".to_owned(),
                Some(package) if package.incomplete => {
                    format!("{}, only partly installed", package.version)
                }
                Some(package) => package.version.clone(),
            };
            lines.extend(outcome.changes.iter().map(|change| {
                format!(
                    "    {} {}: {} -> {}",
                    change.name,
                    change.arch,
                    state(&change.before),
                    state(&change.after)
                )
            }));
        }
    }
    lines.push(match &inspection.recovery {
        None => "  way back: not recorded".to_owned(),
        Some(InspectedRecovery::None { reason }) => format!("  no way back: {reason}"),
        Some(InspectedRecovery::Checkpoint { id, bytes, now }) => format!(
            "  way back: checkpoint {id} of {} MiB, {}",
            human::mib(*bytes),
            match now {
                CheckpointNow::Kept => "which is still there",
                CheckpointNow::Removed => "which was removed since, or a newer one took its place",
                CheckpointNow::Missing => "which Podman does not have any more",
                CheckpointNow::Unknown => "and nobody could find out whether it is still there",
            }
        ),
    });
    let findings: Vec<_> = inspection
        .findings
        .iter()
        .map(ToString::to_string)
        .collect();
    lines.push(match findings.is_empty() {
        true => "  `scud doctor` finds nothing about this root now".to_owned(),
        false => format!("  `scud doctor` finds now: {}", findings.join(", ")),
    });
    let left_out = &inspection.left_out;
    lines.push(format!(
        "Left out: {} names, {} users, {} request IDs, {} paths, {} addresses, {} messages, {} \
         unexpected values. The names and versions of packages are still here: read this before \
         you pass it on.",
        left_out.names,
        left_out.users,
        left_out.requests,
        left_out.paths,
        left_out.addresses,
        left_out.messages,
        left_out.unexpected
    ));
    if let Some(messages) = &inspection.messages {
        lines.push(
            "Messages, with home directories, shared directories, the user's name and all of an \
             address but its host replaced. Scripts can print anything, so there may still be \
             something private in them:"
                .to_owned(),
        );
        let text = |found: &InspectedText| format!("  {}: {}", found.kind, found.text);
        lines.extend(messages.iter().map(text));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_private_text_is_replaced_and_nothing_else() {
        let private = Private {
            shared: vec!["/srv/secret".to_owned(), "/projects/app".to_owned()],
            homes: vec!["/home/alice".into(), "/var/lib/alice".into()],
            users: vec!["alice".to_owned()],
        };
        for (text, expected) in [
            ("alice has malice", "[user] has malice"),
            ("in /home/alice/x/y: no", "in [home] no"),
            ("(/home/bob)", "([home])"),
            (
                "/var/lib/alice and /var/lib/alice2",
                "[home] and /var/lib/alice2",
            ),
            (
                "/srv/secret/a /srv/secrets/b",
                "[shared directory] /srv/secrets/b",
            ),
            ("'/projects/app'", "'[shared directory]'"),
            ("/usr/bin/jq 1.7", "/usr/bin/jq 1.7"),
            (
                "http://alice:pw@mirror.example:8080/a?b#c",
                "http://[...]@mirror.example:8080/[...]",
            ),
            ("https://mirror.example/", "https://mirror.example/"),
            (
                "https://mirror.example?token=1",
                "https://mirror.example/[...]",
            ),
            ("file:///home/alice/lists done", "file:///[...] done"),
            ("a://b://c/d", "a://b:/[...]"),
            // Every one of these signs is allowed in an address.
            (
                "http://alice:pa,secret@mirror.example/repo?token=secret",
                "http://[...]@mirror.example/[...]",
            ),
            (
                "at http://[fd00::1]:8080/secret/repo?token=secret now",
                "at http://[fd00::1]:8080/[...] now",
            ),
            (
                "https://mirror.example/a;jsessionid=secret/b",
                "https://mirror.example/[...]",
            ),
            (
                "https://mirror.example/a(secret)/b",
                "https://mirror.example/[...]",
            ),
            (
                "https://mirror.example/a's/secret",
                "https://mirror.example/[...]",
            ),
            (
                "https://mirror.example/a[]=secret",
                "https://mirror.example/[...]",
            ),
            ("https://alice:secret/b", "https://[...]/[...]"),
            ("https://[secret/b", "https://[...]/[...]"),
            // And these end a sentence more often than an address.
            (
                "(see 'https://mirror.example/a').",
                "(see 'https://mirror.example/[...]",
            ),
            (
                "<https://mirror.example/a>, b",
                "<https://mirror.example/[...]>, b",
            ),
            (
                "[https://mirror.example/a]",
                "[https://mirror.example/[...]]",
            ),
            ("/srv/secret/a,secret/b, c", "[shared directory], c"),
            (
                "to me@mirror.example:/secret/repo, then",
                "to [...]@mirror.example:/[...], then",
            ),
            ("'git@host:secret.git'", "'[...]@host:[...]'"),
            (
                "(me:pw@mirror.example/secret?token=1).",
                "([...]@mirror.example/[...]",
            ),
            ("me:secret@mirror/repo", "[...]@mirror/[...]"),
            ("from me:secret@mirror", "from [...]@mirror"),
            ("me:sec@ret@mirror.example/x", "[...]@mirror.example/[...]"),
            ("me:sec/ret@mirror/x@secret", "[...]@mirror/[...]"),
            ("me:secret@mirror:secret", "[...]@[...]"),
            ("git@host:secret@secret", "[...]@host:[...]"),
            (
                "Err:3 mirror.example:8080/secret noble",
                "Err:3 mirror.example:8080/[...] noble",
            ),
            ("10.0.0.1/secret\nnext", "10.0.0.1/[...]\nnext"),
            ("", ""),
        ] {
            assert_eq!(private.replaced(text), expected, "{text}");
        }
        // What package managers print and what only looks like an address.
        for text in [
            "Get:1 noble-updates/main amd64 libjq1 amd64 1.7.1-3ubuntu0.24.04.4 [141 kB]",
            "Setting up libc6:amd64 (2.39-0ubuntu8.6) ...",
            "dpkg: error processing package nano (--configure):",
            "Unpacking nano (7.2-2ubuntu0.1) over (7.2-2build1) ...",
            "update-alternatives: using /bin/nano to provide /usr/bin/editor (editor) in auto mode",
            "warning: /etc/nanorc installed as /etc/nanorc.pacnew",
            "error: failed to prepare transaction (could not satisfy dependencies)",
            "installing getty@tty1.service: unit getty@.service /usr/lib/systemd/system/getty@.service",
            "==> Building image from preset: /etc/mkinitcpio.d/linux.preset: 'default'",
            ">>> [RPM] %post(nano-0:8.5-1.fc45.x86_64) scriptlet failed, exit status 1",
            "vim-minimal-2:9.2.1514-1.fc45.x86_64 from @System",
            "usr/lib/libjq.so.1.0.4 python3.12/site-packages 1/2 and/or 2026.12/a",
        ] {
            assert_eq!(private.replaced(text), text);
        }
        assert!(is_version("2:9.2.1514-1.fc45~rc1+x_y"));
        for text in ["", "a b", "/etc/x", "a@b", "1\n2"] {
            assert!(!is_version(text), "{text}");
        }
    }
}
