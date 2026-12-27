//! `scud install`, `scud remove`, `scud update` and `scud repair`: preview, consent, verification,
//! record, change and a fresh look at the result, in that order.

use std::{
    iter,
    path::Path,
    thread,
    time::{Duration, Instant},
};

use scud_core::{
    ActionCause, Answer, Approval, ApprovalMethod, Asked, Authority, AuthorizedPlan,
    BackendFailure, Cause, ChangeRequest, Completion, Component, Diagnostic, Digest, Domain,
    EffectiveSettings, Ending, Envelope, Error, ExportChange, HistoryError, InstalledPackage,
    Intent, Layer, NoRecovery, NotAuthorized, Operation, Origin, Outcome, OutcomeState, Owner,
    PackageIndex, PackageSelector, Payload, Plan, PlanId, Receipt, Recovery, RequestId, Requester,
    Retry, Router, Severity, Status, TargetIdentity, Timestamp, TransactionState,
};
use scud_store::{Entry, Journal, JournalWriter, Ledger, StoreError};

use crate::{Context, VERSION, environments, exports, human, intents as requests};

type Progress<'p> = &'p mut dyn FnMut(&str);

const DEFAULT_WAIT: u16 = 10;
/// Between two looks at something that others are working on, and at an interruption.
const PAUSE: Duration = Duration::from_millis(200);
/// The same for a command that has no option for it.
pub const PATIENCE: Duration = Duration::from_secs(DEFAULT_WAIT as u64);

#[derive(Clone, clap::Args)]
pub struct ChangeOptions {
    /// Only show the plan.
    #[arg(long, conflicts_with = "plan")]
    dry_run: bool,
    /// Apply the plan with this ID without asking. If it is not the current plan any more,
    /// nothing changes.
    #[arg(long, value_name = "ID")]
    plan: Vec<PlanId>,
    /// How long to wait for another package manager to finish.
    #[arg(long, value_name = "SECONDS", default_value_t = DEFAULT_WAIT)]
    wait: u16,
    /// Repeating a command with the same ID shows what became of it and changes nothing again.
    #[arg(long, value_name = "ID")]
    request: Option<RequestId>,
    /// Whether this is one of several roots. The plans can be those of others then.
    #[arg(skip)]
    is_one_of_several: bool,
}

impl ChangeOptions {
    /// The same for one of several roots.
    pub fn of_several(&self) -> Self {
        Self {
            is_one_of_several: true,
            ..self.clone()
        }
    }

    pub fn plans(&self) -> &[PlanId] {
        &self.plan
    }

    /// The same request with at least this patience.
    pub fn waiting(&self, seconds: u16) -> Self {
        Self {
            wait: self.wait.max(seconds),
            ..self.clone()
        }
    }

    fn deadline(&self) -> Instant {
        Instant::now() + Duration::from_secs(self.wait.into())
    }

    /// Among several roots, an interruption is an answer like the others. Anywhere else it ends the
    /// process.
    fn go_on(&self, operation: Operation, context: &Context) -> Result<(), Error> {
        match self.is_one_of_several && (context.interrupted)() {
            true => Err(Error::new(Cause::NotStarted, Some(operation))),
            false => Ok(()),
        }
    }

    /// Whether only the plan was asked for. Whoever reads JSON is no person who could answer.
    pub fn is_preview(&self, json: bool) -> bool {
        self.dry_run || json && self.plan.is_empty()
    }
}

/// Where the operations of one owner are recorded, and whether this user may write there.
pub struct Records {
    pub journal: Journal,
    /// Who asked for the packages.
    pub intents: Ledger<Intent>,
    pub is_writable: bool,
}

/// Beside the operations, whoever they belong to.
fn intents(operations: &Path) -> Ledger<Intent> {
    Ledger::new(operations.with_file_name("intents.json"), VERSION)
}

/// The records of the machine, and those of the user's own environments.
pub fn records(context: &Context) -> Vec<Records> {
    let system = Records {
        journal: Journal::new(&context.operations, VERSION),
        intents: intents(&context.operations),
        is_writable: context.actor_uid == 0,
    };
    let own = context.foreign.as_ref().map(|foreign| Records {
        journal: Journal::new(&foreign.user_operations, VERSION),
        intents: intents(&foreign.user_operations),
        is_writable: true,
    });
    iter::once(system).chain(own).collect()
}

/// The records that an operation in this environment belongs to.
pub fn records_of(target: &TargetIdentity, context: &Context) -> Records {
    let mut all = records(context);
    match target.owner {
        // Only a frontend with foreign environments can have such a target.
        Owner::User { .. } if all.len() > 1 => all.remove(1),
        _ => all.remove(0),
    }
}

/// Whether this user may fetch package lists for an environment.
pub fn may_refresh(target: &TargetIdentity, context: &Context) -> bool {
    records_of(target, context).is_writable
}

/// What a change is about.
pub struct Request<'a> {
    pub change: ChangeRequest,
    /// `None` for an update.
    pub package: Option<&'a PackageSelector>,
    /// Whoever asks. `None` for an update.
    pub requester: Option<&'a Requester>,
    /// What the command said, whatever Scud chose for it since.
    pub asked: &'a Asked,
    pub chosen: Option<Chosen>,
    /// An update goes on without a checkpoint, and so without a way back.
    pub no_checkpoint: bool,
}

/// What a command asks for, before anything is chosen.
pub fn asked(package: Option<&PackageSelector>, settings: &EffectiveSettings) -> Asked {
    let is_typed = |origin: &Origin| origin.layer == Layer::Invocation;
    let environment = settings.environment.as_ref();
    let environment = environment.filter(|named| is_typed(&named.origin));
    Asked {
        package: package.map(ToString::to_string),
        environment: environment.map(|named| named.value.clone()),
        scope: is_typed(&settings.scope.origin).then_some(settings.scope.value),
    }
}

/// A candidate of a configured source. The environment's own package manager has to install
/// exactly its file.
pub struct Chosen {
    /// As the user would name it.
    pub name: String,
    pub sha256: Option<Digest>,
}

impl Chosen {
    /// Why a plan is not about this candidate.
    fn mismatch(&self, plan: &Plan) -> Option<Cause> {
        let mut actions = plan.proposal.actions.iter();
        let own = actions.find(|action| action.cause == ActionCause::Requested)?;
        let planned = own.artifact.as_ref().map(|artifact| &artifact.sha256);
        (self.sha256.is_none() || planned != self.sha256.as_ref()).then(|| Cause::AnotherFile {
            package: self.name.clone(),
            environment: plan.target.environment_id.clone(),
            listed: self.sha256.clone(),
        })
    }
}

/// A change that needs no choice between sources.
pub fn answer_or_run(
    request: &Request,
    options: &ChangeOptions,
    json: bool,
    router: &Router,
    context: &Context,
    progress: Progress,
) -> Result<Envelope, Error> {
    match answered(request, options, router, context)? {
        Some(answer) => Ok(answer),
        None => run(request, options, json, router, context, progress),
    }
}

pub fn run(
    request: &Request,
    options: &ChangeOptions,
    json: bool,
    router: &Router,
    context: &Context,
    progress: Progress,
) -> Result<Envelope, Error> {
    let mut known = None;
    let result = carry_out(
        request, options, json, router, context, &mut known, progress,
    );
    let Some(plan) = known.filter(|_| options.is_one_of_several) else {
        return result;
    };
    // Among several results, each one has its plan, also if something fails after the approval.
    let mut envelope = result.unwrap_or_else(|error| Envelope::failure(&error));
    envelope.target.get_or_insert_with(|| plan.target.clone());
    envelope
        .payload
        .get_or_insert_with(|| plan_payload(plan, request.requester, &[]));
    Ok(envelope)
}

/// `known` is the plan, once there is one.
fn carry_out(
    request: &Request,
    options: &ChangeOptions,
    json: bool,
    router: &Router,
    context: &Context,
    known: &mut Option<Plan>,
    progress: Progress,
) -> Result<Envelope, Error> {
    let &Request {
        change,
        package,
        requester,
        asked,
        ref chosen,
        no_checkpoint,
    } = request;
    // Why nobody wants a checkpoint, in an environment that could have one.
    let without = match change {
        ChangeRequest::Update => no_checkpoint.then_some(NoRecovery::Declined),
        _ => Some(NoRecovery::OnlyBeforeUpdates),
    };
    let operation = Operation::from(change);
    let go_on = || options.go_on(operation, context);
    let deadline = || options.deadline();
    let mut until = deadline();
    let now = || Timestamp::from((context.now)());
    let actor = Authority::User {
        uid: context.actor_uid,
    };
    let request_id = || match &options.request {
        Some(id) => Ok(id.clone()),
        None => environments::request_id(None).map_err(|cause| Error::new(cause, Some(operation))),
    };
    let repaired = match change {
        ChangeRequest::Repair => to_repair(router, context)?,
        _ => Vec::new(),
    };
    let ids = |receipts: &[Receipt]| -> Vec<_> {
        let ids = receipts.iter().filter_map(|one| one.operation_id.clone());
        ids.collect()
    };
    // The requests of others are a part of the plan, like everything else that stands in its way.
    let prepare = |progress: Progress| {
        let plan = match change {
            ChangeRequest::Repair => router.prepare_repair(repaired.clone(), progress)?,
            _ => router.prepare(change, package, progress)?,
        };
        match (change, package, requester) {
            (ChangeRequest::Remove, Some(selector), Some(requester)) => {
                let blockers = requests::blockers(&plan, selector, requester, context);
                let blockers = blockers.map_err(|cause| Error::new(cause, Some(operation)))?;
                Ok(plan.blocked_by(blockers))
            }
            _ => Ok(plan),
        }
    };
    let plan = patiently(until, &go_on, progress, |progress| prepare(progress))?;
    *known = Some(plan.clone());
    let mut repairs = ids(&repaired);
    repairs.retain(|id| !plan.proposal.left_open.contains(id));
    let plan_target = plan.target.clone();
    let target = Some(plan.target.clone());
    let failed = |cause: Cause| Error {
        target: target.clone().map(Box::new),
        ..Error::new(cause, Some(operation))
    };
    let unusable = |error: StoreError| failed(journal_cause(&error));

    let preview = options.is_preview(json);
    let is_root = context.actor_uid == 0;
    if plan.proposal.nothing_to_do {
        let mut receipt = unchanged(plan, request, now());
        let Records {
            journal,
            is_writable,
            ..
        } = records_of(&plan_target, context);
        receipt.repairs.clone_from(&repairs);
        // Nothing is changed, so nobody has to agree. Only the record needs its owner.
        let needs_record =
            requester.is_some_and(|own| *own != Requester::Manual) || !repairs.is_empty();
        if !preview && !is_writable && needs_record {
            return Err(failed(Cause::RootRequired));
        }
        if !preview && is_writable {
            let writer = turn(&journal, until, &go_on)?.map_err(unusable)?;
            if let Some(receipt) = earlier(request, options, router, context).map_err(failed)? {
                return Ok(repeated(operation, receipt));
            }
            let id = writer.new_id(&receipt.started_at);
            receipt.operation_id = Some(id.clone());
            let begun = receipt.begin(request_id()?, now(), actor);
            begun
                .and_then(|()| receipt.advance(TransactionState::Finalized, now(), own()))
                .map_err(|error| failed(Cause::Journal(error.to_string())))?;
            let entry = Entry {
                receipt: receipt.clone(),
                baseline: Vec::new(),
            };
            // The package is there already. Now one more asks for it.
            let packages = router.observe(&receipt.plan, progress)?;
            requests::settle(&receipt, &packages, context).map_err(unusable)?;
            writer.write(&id, &entry).map_err(unusable)?;
            if change == ChangeRequest::Repair {
                // Somebody may have finished it with the package manager itself.
                router.settle(progress)?;
            }
        }
        return Ok(Envelope {
            status: Status::Unchanged,
            ..Envelope::success(operation, target, receipt_payload(receipt, Vec::new()))
        });
    }
    if let Some(cause) = chosen.as_ref().and_then(|chosen| chosen.mismatch(&plan)) {
        return Ok(refused(plan, requester, &repairs, &failed(cause)));
    }
    // Whoever has yet to approve it sees the way back too.
    let undecided = |plan: Plan, cause: Cause, progress: Progress| {
        let way_back = router.recovery(&plan, without, progress).ok();
        let mut envelope = refused(plan, requester, &repairs, &failed(cause));
        if let Some(Payload::Plan { recovery, .. }) = &mut envelope.payload {
            *recovery = way_back;
        }
        envelope
    };
    let is_named = options.plan.contains(&plan.id);
    if let [approved] = &options.plan[..]
        && !options.is_one_of_several
        && !is_named
    {
        let stale = Cause::StalePlan(approved.stale(&plan.id));
        return Ok(undecided(plan, stale, progress));
    }
    if !plan.is_applicable() {
        let blocked = failed(Cause::PlanBlocked(plan.proposal.blockers.clone()));
        return Ok(refused(plan, requester, &repairs, &blocked));
    }
    if preview {
        let removal = requests::removal(&plan, context).map_err(failed)?;
        let recovery = router.recovery(&plan, without, progress)?;
        let plan = Box::new(plan);
        return Ok(Envelope::success(
            operation,
            target,
            Payload::Plan {
                plan,
                routing: None,
                requester: requester.cloned(),
                removal,
                recovery: Some(recovery),
                repairs,
            },
        ));
    }
    if plan.proposal.requires_root && !is_root {
        return Ok(undecided(plan, Cause::RootRequired, progress));
    }
    // Whoever names plans is not asked about the others.
    let method = match context.ask.filter(|_| options.plan.is_empty()) {
        _ if is_named => ApprovalMethod::PlanId,
        None => return Ok(undecided(plan, Cause::NotApproved, progress)),
        Some(ask) => {
            let removal = requests::removal(&plan, context).map_err(failed)?;
            let recovery = router.recovery(&plan, without, progress)?;
            if !ask(&human::question(
                &plan,
                &repairs,
                removal.as_deref(),
                &recovery,
            )) {
                go_on()?;
                // Among several results, the plan says what the answer was about.
                return match options.is_one_of_several {
                    true => Ok(undecided(plan, Cause::NotApproved, progress)),
                    false => Err(failed(Cause::NotApproved)),
                };
            }
            // Reading the plan does not count as waiting.
            until = deadline();
            ApprovalMethod::Prompt
        }
    };
    let approval = Approval {
        plan: plan.id.clone(),
        actor_uid: context.actor_uid,
        method,
        approved_at: now(),
    };

    let journal = records_of(&plan_target, context).journal;
    let writer = turn(&journal, until, &go_on)?.map_err(unusable)?;
    if let Some(receipt) = earlier(request, options, router, context).map_err(failed)? {
        return Ok(repeated(operation, receipt));
    }
    // What nobody knows about one root does not stop the others.
    let mut open = unresolved(&journal).map_err(unusable)?.into_iter();
    let is_here = |target: &TargetIdentity| {
        target.environment_id == plan_target.environment_id
            && !environments::has_moved_on(target, context)
    };
    if let Some((open, _)) = open.find(|(_, entry)| is_here(&entry.receipt.plan.target)) {
        return Err(failed(Cause::Unresolved(open)));
    }
    if change == ChangeRequest::Repair && ids(&to_repair(router, context)?) != ids(&repaired) {
        // Another one has finished some of it in the meantime.
        return Err(failed(Cause::StalePlan(vec![Component::Proposal])));
    }
    // Before anything is downloaded, so that the packages are not in it.
    let recovery = patiently(until, &go_on, progress, |progress| {
        router.checkpoint(&plan, without, &now(), progress)
    })?;
    // That can take a while and does not count as waiting.
    until = deadline();
    let settled = |used: bool| {
        let Recovery::Checkpoint { id: Some(id), .. } = &recovery else {
            return Vec::new();
        };
        let left = router.settle_checkpoint(&plan, id, used);
        let left = left.unwrap_or_else(|error| vec![error.to_string()]);
        let warnings = left.iter().map(|reason| {
            environments::cleanup_failed(format!(
                "a checkpoint that nobody needs could not be removed yet: {reason}"
            ))
        });
        warnings.collect::<Vec<_>>()
    };
    let stopped_with = |mut envelope: Envelope| {
        envelope.diagnostics.extend(settled(false));
        Ok(envelope)
    };
    let stopped = |error| Box::new(Err(error));
    let ready = (|| -> Result<_, Box<Result<Envelope, Error>>> {
        let evidence = if plan.proposal.actions.iter().any(|a| a.artifact.is_some()) {
            patiently(until, &go_on, progress, |progress| {
                router.verify(&plan, progress)
            })
            .map_err(stopped)?
        } else {
            Vec::new()
        };
        // Downloading takes time, and so does an answer. Look again at everything.
        let current =
            patiently(until, &go_on, progress, |progress| prepare(progress)).map_err(stopped)?;
        let baseline = patiently(until, &go_on, progress, |progress| {
            router.observe(&plan, progress)
        });
        let baseline = baseline.map_err(stopped)?;
        let authorized = match AuthorizedPlan::new(current.clone(), &approval, &evidence) {
            Ok(_) if Digest::of_inventory(&baseline) != current.proposal.inputs.installed => {
                Err(NotAuthorized::Stale(vec![Component::Installed]))
            }
            checked => checked,
        }
        .map_err(|reason| {
            let error = failed(match reason {
                NotAuthorized::Stale(components) => Cause::StalePlan(components),
                NotAuthorized::Blocked(blockers) => Cause::PlanBlocked(blockers),
                NotAuthorized::Unverified(files) => Cause::Unverified(files),
            });
            Box::new(Ok(refused(current.clone(), requester, &repairs, &error)))
        })?;
        // The last look before the change begins.
        go_on().map_err(stopped)?;
        Ok((evidence, current, baseline, authorized))
    })();
    let (evidence, current, baseline, authorized) = match ready {
        Ok(ready) => ready,
        Err(answer) => {
            return stopped_with(answer.unwrap_or_else(|error| Envelope::failure(&error)));
        }
    };

    let started_at = now();
    let id = writer.new_id(&started_at);
    let mut entry = Entry {
        receipt: Receipt {
            operation_id: Some(id.clone()),
            requester: requester.cloned(),
            asked: Some(asked.clone()),
            plan: current,
            approval: Some(approval),
            evidence,
            recovery: Some(recovery.clone()),
            repairs: repairs.clone(),
            started_at,
            completion: None,
            outcome: None,
            events: Vec::new(),
        },
        baseline,
    };
    let broken = |error: HistoryError| failed(Cause::Journal(error.to_string()));
    let backend = || Authority::Backend {
        id: plan_target.backend.clone(),
    };
    let receipt = &mut entry.receipt;
    receipt.begin(request_id()?, now(), actor).map_err(broken)?;
    receipt
        .advance(TransactionState::Verified, now(), backend())
        .map_err(broken)?;
    // Without this record nothing starts. From here on an interruption leaves it unresolved.
    if let Err(error) = writer.write(&id, &entry) {
        return stopped_with(Envelope::failure(&unusable(error)));
    }
    let applied = patiently(until, &|| Ok(()), progress, |progress| {
        // Also while another package manager has its turn, nothing has begun. An error of this one
        // is another matter: an interruption does not explain it.
        go_on()?;
        router.apply(&authorized, &id, progress)
    });
    let untouched = matches!(
        &applied,
        Err(error) if matches!(
            &*error.cause,
            Cause::StalePlan(_)
                | Cause::NotStarted
                | Cause::Backend { failure: BackendFailure::Busy, .. }
        )
    );
    entry.receipt.completion = Some(match &applied {
        Ok(completion) => completion.clone(),
        Err(error) => Completion {
            succeeded: false,
            messages: vec![error.to_string()],
            failed_steps: Vec::new(),
            new_configuration: Vec::new(),
        },
    });
    let applied_at = now();
    let receipt = &mut entry.receipt;
    receipt
        .advance(TransactionState::Applied, applied_at, backend())
        .map_err(broken)?;
    if let Err(error) = writer.write(&id, &entry) {
        return Ok(unrecorded(operation, entry.receipt, &error));
    }
    let mut seen = None;
    if untouched {
        // The adapter vouches that the native package manager was stopped before any change.
        if matches!(recovery, Recovery::Checkpoint { .. }) {
            entry.receipt.recovery = Some(Recovery::None {
                reason: NoRecovery::NothingChanged,
            });
        }
        entry.receipt.outcome = Some(Outcome::not_applied(&entry.receipt.plan, now()));
        let receipt = &mut entry.receipt;
        receipt
            .advance(TransactionState::Finalized, now(), backend())
            .map_err(broken)?;
    } else {
        seen = router.observe(&entry.receipt.plan, progress).ok();
        let ending = match applied.as_ref().map_or(Ending::Missing, reported) {
            // It can also have given up by itself, after a hook that did half of its work.
            Ending::Missing => logged(router, &entry.receipt.plan, &id),
            ending => ending,
        };
        if let Some(packages) = &seen {
            let outcome = outcome(&entry, packages, &ending, now());
            conclude(&mut entry.receipt, outcome).map_err(broken)?;
        }
    }
    // Until the outcome is in the record, the operation counts as unresolved, and whoever looks
    // at it again does this again.
    let packages = seen.unwrap_or_default();
    let (exports, warnings) = settle(&entry.receipt, &packages, router, context, progress);
    if let Err(error) = writer.write(&id, &entry) {
        return Ok(unrecorded(operation, entry.receipt, &error));
    }
    let left = match &entry.receipt.outcome {
        Some(_) if untouched => settled(false),
        Some(outcome) if outcome.state != OutcomeState::NotApplied => settled(true),
        // The older checkpoint may still be the better one.
        _ => Vec::new(),
    };
    let mut envelope = finished(operation, entry.receipt, exports, applied.err());
    envelope.diagnostics.extend(warnings);
    envelope.diagnostics.extend(left);
    Ok(envelope)
}

/// Fetches the package lists for a later update. The lists that an update uses must not change
/// under it, so this waits for its turn like an operation, and is none.
pub fn refresh(
    router: &Router,
    wait: Duration,
    context: &Context,
    progress: Progress,
) -> Result<Answer<Vec<PackageIndex>>, Error> {
    let failed = |cause| Error::new(cause, Some(Operation::Refresh));
    let target = router.target(Operation::Refresh)?;
    let records = records_of(&target, context);
    if !records.is_writable {
        return Err(failed(Cause::RootRequired));
    }
    let _writer = records
        .journal
        .lock(Instant::now() + wait)
        .map_err(|error| failed(journal_cause(&error)))?;
    router.refresh(progress)
}

/// Looks at the environment of every operation without a known outcome and records what it finds.
/// It changes no package.
pub fn reconcile(
    router: &Router,
    context: &Context,
    progress: Progress,
) -> Result<Envelope, Error> {
    let operation = Operation::Reconcile;
    let failed = |cause| Error::new(cause, Some(operation));
    let unusable = |error: StoreError| failed(journal_cause(&error));
    let mut open = Vec::new();
    for records in records(context) {
        if !unresolved(&records.journal).map_err(unusable)?.is_empty() {
            open.push(records);
        }
    }
    // What this user may settle does not wait for the rest.
    let refused = open.iter().any(|records| !records.is_writable);
    open.retain(|records| records.is_writable);
    if refused && open.is_empty() {
        return Err(failed(Cause::RootRequired));
    }
    let deadline = Instant::now() + Duration::from_secs(DEFAULT_WAIT.into());
    let mut operations = Vec::new();
    let mut repairs = Vec::new();
    for Records { journal, .. } in &open {
        let writer = journal.lock(deadline).map_err(unusable)?;
        for (id, mut entry) in unresolved(journal).map_err(unusable)? {
            let now = Timestamp::from((context.now)());
            if environments::has_moved_on(&entry.receipt.plan.target, context) {
                conclude(&mut entry.receipt, not_seen(now))
                    .map_err(|error| failed(Cause::Journal(error.to_string())))?;
                writer.write(&id, &entry).map_err(unusable)?;
                operations.push(entry.receipt);
                continue;
            }
            let packages = router.observe(&entry.receipt.plan, progress)?;
            let ending = match entry.receipt.completion.as_ref().map(reported) {
                Some(Ending::Missing) => logged(router, &entry.receipt.plan, &id),
                Some(ending) => ending,
                None => router.ending(&entry.receipt.plan, &id)?,
            };
            let outcome = outcome(&entry, &packages, &ending, now);
            conclude(&mut entry.receipt, outcome)
                .map_err(|error| failed(Cause::Journal(error.to_string())))?;
            for change in settle(&entry.receipt, &packages, router, context, progress).0 {
                exports::lines(&change)
                    .iter()
                    .for_each(|line| progress(line));
            }
            writer.write(&id, &entry).map_err(unusable)?;
            repairs.extend(not_as_planned(&entry.receipt).filter(|_| {
                entry
                    .receipt
                    .outcome
                    .as_ref()
                    .is_some_and(|outcome| outcome.state == OutcomeState::NeedsRepair)
            }));
            operations.push(entry.receipt);
        }
    }
    router.settle(progress)?;
    if operations.is_empty() {
        return Ok(Envelope {
            status: Status::Unchanged,
            ..Envelope::success(operation, None, Payload::History { operations })
        });
    }
    let mut envelope = match repairs.first() {
        Some(_) => Envelope {
            status: Status::Partial,
            ..Envelope::success(operation, None, Payload::History { operations })
        },
        None => Envelope::success(operation, None, Payload::History { operations }),
    };
    envelope.diagnostics = repairs
        .into_iter()
        .flat_map(|cause| Envelope::failure(&failed(cause)).diagnostics)
        .collect();
    Ok(envelope)
}

pub fn history(id: Option<&str>, context: &Context) -> Result<Envelope, Error> {
    let operation = Operation::History;
    let failed = |cause| Error::new(cause, Some(operation));
    let mut entries = Vec::new();
    for Records { journal, .. } in records(context) {
        let own = journal.entries();
        entries.extend(own.map_err(|error| failed(Cause::Journal(error.to_string())))?);
    }
    entries.sort_by(|one, other| one.receipt.started_at.cmp(&other.receipt.started_at));
    let operations: Vec<_> = entries
        .into_iter()
        .map(|entry| entry.receipt)
        .filter(|receipt| id.is_none_or(|id| receipt.operation_id.as_deref() == Some(id)))
        .collect();
    match id {
        Some(id) if operations.is_empty() => Err(failed(Cause::UnknownOperation(id.to_owned()))),
        _ => Ok(Envelope::success(
            operation,
            None,
            Payload::History { operations },
        )),
    }
}

fn journal_cause(error: &StoreError) -> Cause {
    match error {
        StoreError::Busy => Cause::OperationRunning,
        error => Cause::Journal(error.to_string()),
    }
}

fn unresolved(journal: &Journal) -> Result<Vec<(String, Entry)>, StoreError> {
    Ok(journal
        .entries()?
        .into_iter()
        .filter(|entry| entry.receipt.is_unresolved())
        .filter_map(|entry| Some((entry.receipt.operation_id.clone()?, entry)))
        .collect())
}

/// The operations that a repair of the chosen environment is about, oldest first. What nobody has
/// looked at yet comes before that.
fn to_repair(router: &Router, context: &Context) -> Result<Vec<Receipt>, Error> {
    let target = router.target(Operation::Repair)?;
    let failed = |cause| Error {
        target: Some(Box::new(target.clone())),
        ..Error::new(cause, Some(Operation::Repair))
    };
    let entries = records_of(&target, context).journal.entries();
    let entries = entries.map_err(|error| failed(journal_cause(&error)))?;
    let receipts = entries.into_iter().map(|entry| entry.receipt);
    let receipts: Vec<_> = receipts
        .filter(|receipt| {
            let own = &receipt.plan.target;
            (&own.environment_id, own.generation) == (&target.environment_id, target.generation)
        })
        .collect();
    match receipts.iter().find(|receipt| receipt.is_unresolved()) {
        Some(receipt) => Err(failed(Cause::Unresolved(
            receipt.operation_id.clone().unwrap_or_default(),
        ))),
        None => Ok(Receipt::open(receipts)),
    }
}

/// The answer when the package manager has worked and nobody could write down what became of it.
/// On the disk the operation is still open, so this must not say more.
fn unrecorded(operation: Operation, mut receipt: Receipt, error: &StoreError) -> Envelope {
    let known = [
        TransactionState::Planned,
        TransactionState::Verified,
        TransactionState::Applied,
    ];
    receipt.outcome = None;
    receipt.events.retain(|event| known.contains(&event.state));
    let mut envelope = finished(operation, receipt, Vec::new(), None);
    let cause = journal_cause(error);
    envelope
        .diagnostics
        .push(Diagnostic::new(Severity::Error, &cause));
    envelope
}

fn own() -> Authority {
    Authority::Scud {
        revision: VERSION.to_owned(),
    }
}

/// Records what a look at the packages showed.
fn conclude(receipt: &mut Receipt, outcome: Outcome) -> Result<(), HistoryError> {
    let at = outcome.observed_at.clone();
    let end = match outcome.state {
        OutcomeState::NeedsRepair => TransactionState::RepairRequired,
        _ => TransactionState::Finalized,
    };
    receipt.outcome = Some(outcome);
    receipt.advance(TransactionState::Reconciled, at.clone(), own())?;
    receipt.advance(end, at, own())
}

/// The answer to a request that was carried out before. It comes before everything else, because
/// what was done already changes what Scud would choose and plan now, and an environment that a
/// change left unfinished is no place for another one.
pub fn answered(
    request: &Request,
    options: &ChangeOptions,
    router: &Router,
    context: &Context,
) -> Result<Option<Envelope>, Error> {
    if options.request.is_none() {
        return Ok(None);
    }
    let operation = Operation::from(request.change);
    let failed = |cause| Error::new(cause, Some(operation));
    let until = options.deadline();
    let go_on = || options.go_on(operation, context);
    // Whoever carries out the same request right now has it until the outcome is known.
    let records = records(context);
    let writers = records
        .iter()
        .filter(|records| records.is_writable && records.journal.exists())
        .map(|records| turn(&records.journal, until, &go_on))
        .collect::<Result<Result<Vec<_>, _>, _>>()?;
    let _writers = writers.map_err(|error| failed(journal_cause(&error)))?;
    let receipt = earlier(request, options, router, context).map_err(failed)?;
    Ok(receipt.map(|receipt| repeated(operation, receipt)))
}

/// The operation that carried out this request. Only a command that names another environment
/// asks for another one. A request that was about something else, or about a generation that is
/// gone, is no answer.
fn earlier(
    request: &Request,
    options: &ChangeOptions,
    router: &Router,
    context: &Context,
) -> Result<Option<Receipt>, Cause> {
    let Some(id) = &options.request else {
        return Ok(None);
    };
    let mut found = Vec::new();
    for records in records(context) {
        let entries = records.journal.entries();
        let entries = entries.map_err(|error| journal_cause(&error))?;
        let receipts = entries.into_iter().map(|entry| entry.receipt);
        found.extend(receipts.filter(|receipt| receipt.request_id() == Some(id)));
    }
    let environment = |receipt: &Receipt| receipt.plan.target.environment_id.clone();
    let reused = |receipt: &Receipt| Cause::RequestReused {
        request: id.clone(),
        operation: receipt.operation_id.clone().unwrap_or_default(),
    };
    let unnamed = |receipt: &Receipt| {
        let asked = receipt.asked.as_ref();
        asked.is_some_and(|asked| asked.environment.is_none())
    };
    if let Some(named) = &request.asked.environment {
        // What no environment has as its name comes here as it was typed. If one had it that was
        // removed, that name is only in the record.
        let had_name = |receipt: &&Receipt| receipt.plan.target.name == named.as_str();
        if let Some(receipt) = found.iter().rfind(had_name)
            && router.identify(&environment(receipt))?.is_none()
        {
            return Err(reused(receipt));
        }
        found.retain(|receipt| environment(receipt) == *named);
    } else if found.iter().any(unnamed) {
        found.retain(unnamed);
    }
    let receipt = match found.len() {
        0 => return Ok(None),
        1 => found.remove(0),
        _ => {
            let several = found.iter().map(environment).collect();
            return Err(Cause::AmbiguousEnvironment(several));
        }
    };
    let package = match &receipt.asked {
        Some(asked) => &asked.package,
        None => &receipt.plan.package,
    };
    let target = &receipt.plan.target;
    let current = router.identify(&target.environment_id)?;
    let scope = target.owner.scope();
    let is_same = receipt.plan.change == request.change
        && *package == request.asked.package
        && receipt.requester.as_ref() == request.requester
        && current.is_some_and(|current| current.generation == target.generation)
        && request.asked.scope.is_none_or(|asked| asked == scope);
    if !is_same {
        return Err(reused(&receipt));
    }
    match receipt.outcome {
        None => Err(Cause::Unresolved(receipt.operation_id.unwrap_or_default())),
        Some(_) => Ok(Some(receipt)),
    }
}

/// The recorded outcome of a request that was carried out before.
fn repeated(operation: Operation, receipt: Receipt) -> Envelope {
    let mut envelope = finished(operation, receipt, Vec::new(), None);
    if envelope.status == Status::Success {
        envelope.status = Status::Unchanged;
    }
    envelope
}

fn reported(completion: &Completion) -> Ending {
    if completion.succeeded {
        Ending::Reported {
            failed: completion.failed_steps.clone(),
        }
    } else {
        Ending::Missing
    }
}

/// What the native log has after a report of a failure. Whoever ended the package manager may also
/// have ended that report. An end in the log proves no success then, and without the log nobody can
/// say that there was no beginning.
fn logged(router: &Router, plan: &Plan, operation_id: &str) -> Ending {
    match router.ending(plan, operation_id) {
        Ok(ending @ (Ending::Started | Ending::Prepared)) => ending,
        Ok(_) => Ending::Missing,
        Err(_) => Ending::Started,
    }
}

fn outcome(
    entry: &Entry,
    packages: &[InstalledPackage],
    ending: &Ending,
    now: Timestamp,
) -> Outcome {
    let plan = &entry.receipt.plan;
    let mut outcome = Outcome::observe(plan, &entry.baseline, packages, ending, now);
    let was_cut_off = matches!(ending, Ending::Started | Ending::Prepared | Ending::Missing);
    let done = [OutcomeState::Succeeded, OutcomeState::Unchanged];
    if was_cut_off && !done.contains(&outcome.state) {
        outcome.problems.push(match why(&entry.receipt) {
            Some(text) => format!("the package manager said: {text}"),
            None => "why it stopped is unknown".to_owned(),
        });
    }
    outcome
}

/// What a package manager writes about the usual obstacles, among its other messages.
const TELLING: [&str; 4] = [
    "No space left on device",
    "not enough free disk space",
    " too full: ",
    " exists in filesystem",
];

/// The package manager's own reason, if Scud heard it.
fn why(receipt: &Receipt) -> Option<String> {
    let messages = &receipt.completion.as_ref()?.messages;
    let is_telling = |text: &&String| TELLING.iter().any(|sign| text.contains(sign));
    let telling: Vec<_> = messages.iter().filter(is_telling).cloned().collect();
    let is_error = |text: &&String| {
        let others = ["warning: ", "W: ", "Warning", "backend `"];
        !others.iter().any(|start| text.starts_with(start))
    };
    let all = match telling.is_empty() {
        false => telling,
        true => messages.iter().filter(is_error).cloned().collect(),
    };
    let first = all.get(..5).unwrap_or(&all);
    (!first.is_empty()).then(|| first.join("; "))
}

/// The outcome of an operation that nobody looked at before its root was replaced or removed.
fn not_seen(now: Timestamp) -> Outcome {
    Outcome {
        state: OutcomeState::NeedsRepair,
        observed_at: now,
        changes: Vec::new(),
        problems: vec![
            "the root that this was about was replaced or removed before anybody looked, so nobody \
             knows what became of it"
                .to_owned(),
        ],
    }
}

fn unchanged(plan: Plan, request: &Request, now: Timestamp) -> Receipt {
    Receipt {
        operation_id: None,
        requester: request.requester.cloned(),
        asked: Some(request.asked.clone()),
        plan,
        approval: None,
        evidence: Vec::new(),
        recovery: Some(Recovery::None {
            reason: NoRecovery::NothingToDo,
        }),
        repairs: Vec::new(),
        started_at: now.clone(),
        completion: None,
        outcome: Some(Outcome {
            state: OutcomeState::Unchanged,
            observed_at: now,
            changes: Vec::new(),
            problems: Vec::new(),
        }),
        events: Vec::new(),
    }
}

fn receipt_payload(receipt: Receipt, exports: Vec<ExportChange>) -> Payload {
    Payload::Receipt {
        receipt: Box::new(receipt),
        exports,
    }
}

/// Brings Scud's other records up to date with a finished operation. The packages are as they
/// are, so a record that cannot be written is a warning.
fn settle(
    receipt: &Receipt,
    packages: &[InstalledPackage],
    router: &Router,
    context: &Context,
    progress: Progress,
) -> (Vec<ExportChange>, Vec<Diagnostic>) {
    let mut warnings = Vec::new();
    let mut warn = |cause: &Cause| warnings.push(Diagnostic::new(Severity::Warning, cause));
    if let Err(error) = requests::settle(receipt, packages, context) {
        warn(&journal_cause(&error));
    }
    let (changes, problems) = exports::settle(receipt, packages, router, context, progress);
    problems.iter().for_each(warn);
    (changes, warnings)
}

/// A refusal that shows the plan that counts now.
fn refused(
    plan: Plan,
    requester: Option<&Requester>,
    repairs: &[String],
    error: &Error,
) -> Envelope {
    Envelope {
        payload: Some(plan_payload(plan, requester, repairs)),
        ..Envelope::failure(error)
    }
}

fn plan_payload(plan: Plan, requester: Option<&Requester>, repairs: &[String]) -> Payload {
    Payload::Plan {
        plan: Box::new(plan),
        routing: None,
        requester: requester.cloned(),
        removal: None,
        recovery: None,
        repairs: repairs.to_vec(),
    }
}

/// What the installed packages show decides, not what the native package manager reported.
fn finished(
    operation: Operation,
    receipt: Receipt,
    exports: Vec<ExportChange>,
    error: Option<Error>,
) -> Envelope {
    let target = receipt.plan.target.clone();
    let state = receipt.outcome.as_ref().map(|outcome| outcome.state);
    let failure = match state {
        Some(OutcomeState::Succeeded | OutcomeState::Unchanged) => None,
        Some(OutcomeState::NotApplied) => error
            .clone()
            .map(|error| *error.cause)
            .or_else(|| not_as_planned(&receipt).next()),
        Some(OutcomeState::NeedsRepair) => not_as_planned(&receipt).next(),
        None => receipt.operation_id.clone().map(Cause::Unresolved),
    };
    let mut envelope = match failure {
        Some(cause) => Envelope::failure(&Error {
            cause: Box::new(cause),
            operation: Some(operation),
            target: Some(Box::new(target)),
        }),
        None => Envelope::success(
            operation,
            Some(target),
            receipt_payload(receipt.clone(), Vec::new()),
        ),
    };
    let files = receipt
        .completion
        .as_ref()
        .map(|completion| completion.new_configuration.join(", "))
        .filter(|files| !files.is_empty());
    envelope.diagnostics.extend(files.map(|files| Diagnostic {
        severity: Severity::Warning,
        code: "configuration-pending".to_owned(),
        domain: Domain::Backend,
        retry: Retry::Never,
        message: format!(
            "compare these files with the ones in use, and keep what you need: {files}"
        ),
    }));
    envelope.payload = Some(receipt_payload(receipt, exports));
    envelope
}

fn not_as_planned(receipt: &Receipt) -> impl Iterator<Item = Cause> {
    let id = receipt.operation_id.clone().unwrap_or_default();
    receipt
        .outcome
        .clone()
        .into_iter()
        .map(move |outcome| Cause::NotAsPlanned {
            id: id.clone(),
            needs_repair: outcome.state == OutcomeState::NeedsRepair,
            problems: outcome.problems,
        })
}

/// Repeats a step while another program holds the native lock, up to the deadline. The step has
/// not changed anything then.
///
/// `go_on` is an error once somebody has interrupted Scud. What ends after that ends because of it.
fn patiently<T>(
    deadline: Instant,
    go_on: &dyn Fn() -> Result<(), Error>,
    progress: Progress,
    mut step: impl FnMut(Progress) -> Result<T, Error>,
) -> Result<T, Error> {
    let mut last = String::new();
    loop {
        go_on()?;
        let result = step(&mut |message| {
            if message != last {
                message.clone_into(&mut last);
                progress(message);
            }
        });
        let busy = matches!(
            &result,
            Err(error) if matches!(
                &*error.cause,
                Cause::Backend { failure: BackendFailure::Busy, .. }
            )
        );
        if !busy || Instant::now() >= deadline {
            if result.is_err() {
                go_on()?;
            }
            return result;
        }
        thread::sleep(PAUSE);
    }
}

/// Waits for the lock of a journal like [`patiently`].
fn turn<'j>(
    journal: &'j Journal,
    deadline: Instant,
    go_on: &dyn Fn() -> Result<(), Error>,
) -> Result<Result<JournalWriter<'j>, StoreError>, Error> {
    loop {
        go_on()?;
        let now = Instant::now();
        match journal.lock(deadline.min(now + PAUSE)) {
            Err(StoreError::Busy) if now < deadline => {}
            done => return Ok(done),
        }
    }
}
