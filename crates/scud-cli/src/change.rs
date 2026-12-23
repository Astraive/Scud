//! `scud install`, `scud remove` and `scud update`: preview, consent, verification, record, change and a fresh
//! look at the result, in that order.

use std::{
    iter,
    path::Path,
    thread,
    time::{Duration, Instant},
};

use scud_core::{
    ActionCause, Answer, Approval, ApprovalMethod, Authority, AuthorizedPlan, BackendFailure,
    Cause, ChangeRequest, Completion, Component, Diagnostic, Digest, Domain, Ending, Envelope,
    Error, ExportChange, HistoryError, InstalledPackage, Intent, NotAuthorized, Operation, Outcome,
    OutcomeState, Owner, PackageIndex, PackageSelector, Payload, Plan, PlanId, Receipt, RequestId,
    Requester, Retry, Router, Severity, Status, TargetIdentity, Timestamp, TransactionState,
};
use scud_store::{Entry, Journal, Ledger, StoreError};

use crate::{Context, VERSION, environments, exports, human, intents as requests};

type Progress<'p> = &'p mut dyn FnMut(&str);

const DEFAULT_WAIT: u16 = 10;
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
    plan: Option<PlanId>,
    /// How long to wait for another package manager to finish.
    #[arg(long, value_name = "SECONDS", default_value_t = DEFAULT_WAIT)]
    wait: u16,
    /// Repeating a command with the same ID shows what became of it and changes nothing again.
    #[arg(long, value_name = "ID")]
    request: Option<RequestId>,
}

impl ChangeOptions {
    /// The same request with at least this patience.
    pub fn waiting(&self, seconds: u16) -> Self {
        Self {
            wait: self.wait.max(seconds),
            ..self.clone()
        }
    }

    /// Whether only the plan was asked for. Whoever reads JSON is no person who could answer.
    pub fn is_preview(&self, json: bool) -> bool {
        self.dry_run || json && self.plan.is_none()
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
    pub chosen: Option<Chosen>,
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

pub fn run(
    request: &Request,
    options: &ChangeOptions,
    json: bool,
    router: &Router,
    context: &Context,
    progress: Progress,
) -> Result<Envelope, Error> {
    let &Request {
        change,
        package,
        requester,
        ref chosen,
    } = request;
    let operation = Operation::from(change);
    let deadline = || Instant::now() + Duration::from_secs(options.wait.into());
    let mut until = deadline();
    let now = || Timestamp::from((context.now)());
    // Before a plan is made: what was done already would look like something else now.
    if let Some(id) = &options.request {
        let target = match package {
            Some(package) => router.target_of(package, operation)?,
            None => router.target(operation)?,
        };
        let failed = |cause| Error {
            target: Some(Box::new(target.clone())),
            ..Error::new(cause, Some(operation))
        };
        let Records {
            journal,
            is_writable,
            ..
        } = records_of(&target, context);
        // Whoever carries out the same request right now has it until the outcome is known.
        let writer = is_writable.then(|| journal.lock(until)).transpose();
        let _writer = writer.map_err(|error| failed(journal_cause(&error)))?;
        if let Some(receipt) = earlier(&journal, id, &target, request).map_err(failed)? {
            return Ok(repeated(operation, receipt));
        }
    }
    let actor = Authority::User {
        uid: context.actor_uid,
    };
    let request_id = || match &options.request {
        Some(id) => Ok(id.clone()),
        None => environments::request_id(None).map_err(|cause| Error::new(cause, Some(operation))),
    };
    // The requests of others are a part of the plan, like everything else that stands in its way.
    let prepare = |progress: Progress| {
        let plan = router.prepare(change, package, progress)?;
        match (change, package, requester) {
            (ChangeRequest::Remove, Some(selector), Some(requester)) => {
                let blockers = requests::blockers(&plan, selector, requester, context);
                let blockers = blockers.map_err(|cause| Error::new(cause, Some(operation)))?;
                Ok(plan.blocked_by(blockers))
            }
            _ => Ok(plan),
        }
    };
    let plan = patiently(until, progress, |progress| prepare(progress))?;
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
        let mut receipt = unchanged(plan, requester.cloned(), now());
        let Records {
            journal,
            is_writable,
            ..
        } = records_of(&plan_target, context);
        // Nothing is changed, so nobody has to agree. Only the record needs its owner.
        if !preview && !is_writable && requester.is_some_and(|own| *own != Requester::Manual) {
            return Err(failed(Cause::RootRequired));
        }
        if !preview && is_writable {
            let writer = journal.lock(until).map_err(unusable)?;
            if let Some(id) = &options.request
                && let Some(receipt) =
                    earlier(&journal, id, &plan_target, request).map_err(failed)?
            {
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
            writer.write(&id, &entry).map_err(unusable)?;
            // The package is there already. Now one more asks for it.
            let packages = router.observe(&receipt.plan, progress)?;
            requests::settle(&receipt, &packages, context).map_err(unusable)?;
        }
        return Ok(Envelope {
            status: Status::Unchanged,
            ..Envelope::success(operation, target, receipt_payload(receipt, Vec::new()))
        });
    }
    if let Some(cause) = chosen.as_ref().and_then(|chosen| chosen.mismatch(&plan)) {
        return Ok(refused(plan, requester, &failed(cause)));
    }
    if let Some(approved) = &options.plan {
        let stale = approved.stale(&plan.id);
        if !stale.is_empty() {
            return Ok(refused(plan, requester, &failed(Cause::StalePlan(stale))));
        }
    }
    if !plan.is_applicable() {
        let blocked = failed(Cause::PlanBlocked(plan.proposal.blockers.clone()));
        return Ok(refused(plan, requester, &blocked));
    }
    if preview {
        let removal = requests::removal(&plan, context).map_err(failed)?;
        let plan = Box::new(plan);
        return Ok(Envelope::success(
            operation,
            target,
            Payload::Plan {
                plan,
                routing: None,
                requester: requester.cloned(),
                removal,
            },
        ));
    }
    if plan.proposal.requires_root && !is_root {
        return Ok(refused(plan, requester, &failed(Cause::RootRequired)));
    }
    let method = match (&options.plan, context.ask) {
        (Some(_), _) => ApprovalMethod::PlanId,
        (None, None) => return Ok(refused(plan, requester, &failed(Cause::NotApproved))),
        (None, Some(ask)) => {
            let removal = requests::removal(&plan, context).map_err(failed)?;
            if !ask(&human::question(&plan, removal.as_deref())) {
                return Err(failed(Cause::NotApproved));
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
    let writer = journal.lock(until).map_err(unusable)?;
    if let Some(id) = &options.request
        && let Some(receipt) = earlier(&journal, id, &plan_target, request).map_err(failed)?
    {
        return Ok(repeated(operation, receipt));
    }
    if let Some(open) = unresolved(&journal).map_err(unusable)?.into_iter().next() {
        return Err(failed(Cause::Unresolved(open.0)));
    }
    let evidence = if plan.proposal.actions.iter().any(|a| a.artifact.is_some()) {
        patiently(until, progress, |progress| router.verify(&plan, progress))?
    } else {
        Vec::new()
    };
    // Downloading takes time, and so does an answer. Look again at everything.
    let current = patiently(until, progress, |progress| prepare(progress))?;
    let baseline = patiently(until, progress, |progress| router.observe(&plan, progress))?;
    let authorized = match AuthorizedPlan::new(current.clone(), &approval, &evidence) {
        Ok(_) if Digest::of_inventory(&baseline) != current.proposal.inputs.installed => {
            Err(NotAuthorized::Stale(vec![Component::Installed]))
        }
        checked => checked,
    }
    .map_err(|reason| {
        failed(match reason {
            NotAuthorized::Stale(components) => Cause::StalePlan(components),
            NotAuthorized::Blocked(blockers) => Cause::PlanBlocked(blockers),
            NotAuthorized::Unverified(files) => Cause::Unverified(files),
        })
    });
    let authorized = match authorized {
        Ok(authorized) => authorized,
        Err(error) => return Ok(refused(current, requester, &error)),
    };

    let started_at = now();
    let id = writer.new_id(&started_at);
    let mut entry = Entry {
        receipt: Receipt {
            operation_id: Some(id.clone()),
            requester: requester.cloned(),
            plan: current,
            approval: Some(approval),
            evidence,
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
    writer.write(&id, &entry).map_err(unusable)?;
    let applied = patiently(until, progress, |progress| {
        router.apply(&authorized, &id, progress)
    });
    let untouched = matches!(
        &applied,
        Err(error) if matches!(
            &*error.cause,
            Cause::StalePlan(_) | Cause::Backend { failure: BackendFailure::Busy, .. }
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
    writer.write(&id, &entry).map_err(unusable)?;
    let mut seen = None;
    if untouched {
        // The adapter vouches that the native package manager was stopped before any change.
        entry.receipt.outcome = Some(Outcome::not_applied(&entry.receipt.plan, now()));
        let receipt = &mut entry.receipt;
        receipt
            .advance(TransactionState::Finalized, now(), backend())
            .map_err(broken)?;
    } else {
        seen = router.observe(&entry.receipt.plan, progress).ok();
        let ending = match applied.as_ref().map_or(Ending::Missing, reported) {
            // Whoever ended the package manager may also have ended the report about it.
            Ending::Missing => match router.ending(&entry.receipt.plan, &id) {
                Ok(Ending::Started) => Ending::Started,
                _ => Ending::Missing,
            },
            ending => ending,
        };
        if let Some(packages) = &seen {
            let outcome = outcome(&entry, packages, &ending, now());
            conclude(&mut entry.receipt, outcome).map_err(broken)?;
        }
    }
    writer.write(&id, &entry).map_err(unusable)?;
    let packages = seen.unwrap_or_default();
    let (exports, warnings) = settle(&entry.receipt, &packages, router, context, progress);
    let mut envelope = finished(operation, entry.receipt, exports, applied.err());
    envelope.diagnostics.extend(warnings);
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
            let packages = router.observe(&entry.receipt.plan, progress)?;
            let ending = match &entry.receipt.completion {
                Some(completion) => reported(completion),
                None => router.ending(&entry.receipt.plan, &id)?,
            };
            let now = Timestamp::from((context.now)());
            let outcome = outcome(&entry, &packages, &ending, now);
            conclude(&mut entry.receipt, outcome)
                .map_err(|error| failed(Cause::Journal(error.to_string())))?;
            writer.write(&id, &entry).map_err(unusable)?;
            for change in settle(&entry.receipt, &packages, router, context, progress).0 {
                exports::lines(&change)
                    .iter()
                    .for_each(|line| progress(line));
            }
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

/// The operation that carried out this request in this environment. A request that was about
/// something else, or about a generation that is gone, is no answer.
fn earlier(
    journal: &Journal,
    id: &RequestId,
    target: &TargetIdentity,
    asked: &Request,
) -> Result<Option<Receipt>, Cause> {
    let entries = journal.entries().map_err(|error| journal_cause(&error))?;
    let mut receipts = entries.into_iter().map(|entry| entry.receipt);
    let found = receipts.find(|receipt| {
        receipt.request_id() == Some(id)
            && receipt.plan.target.environment_id == target.environment_id
    });
    let Some(receipt) = found else {
        return Ok(None);
    };
    let operation = receipt.operation_id.clone().unwrap_or_default();
    let is_same = receipt.plan.change == asked.change
        && receipt.plan.package == asked.package.map(ToString::to_string)
        && receipt.requester.as_ref() == asked.requester
        && receipt.plan.target.generation == target.generation;
    if !is_same {
        return Err(Cause::RequestReused {
            request: id.clone(),
            operation,
        });
    }
    match receipt.outcome {
        None => Err(Cause::Unresolved(operation)),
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

fn outcome(
    entry: &Entry,
    packages: &[InstalledPackage],
    ending: &Ending,
    now: Timestamp,
) -> Outcome {
    Outcome::observe(&entry.receipt.plan, &entry.baseline, packages, ending, now)
}

fn unchanged(plan: Plan, requester: Option<Requester>, now: Timestamp) -> Receipt {
    Receipt {
        operation_id: None,
        requester,
        plan,
        approval: None,
        evidence: Vec::new(),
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
fn refused(plan: Plan, requester: Option<&Requester>, error: &Error) -> Envelope {
    Envelope {
        payload: Some(Payload::Plan {
            plan: Box::new(plan),
            routing: None,
            requester: requester.cloned(),
            removal: None,
        }),
        ..Envelope::failure(error)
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
            changed: !outcome.changes.is_empty(),
            problems: outcome.problems,
        })
}

/// Repeats a step while another program holds the native lock, up to the deadline. The step has
/// not changed anything then.
fn patiently<T>(
    deadline: Instant,
    progress: Progress,
    mut step: impl FnMut(Progress) -> Result<T, Error>,
) -> Result<T, Error> {
    let mut last = String::new();
    loop {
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
            return result;
        }
        thread::sleep(Duration::from_millis(200));
    }
}
