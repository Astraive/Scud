//! `scud doctor`: what needs attention, and the command that leads on. It changes nothing, takes
//! no lock and starts no root, so it says nothing about the inside of one.

use std::{
    collections::BTreeSet,
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

use rustix::fs::statvfs;
use scud_core::{
    Cause, Checkpoint, Concern, ConcernCode, Diagnosis, EffectiveSettings, Envelope, EnvironmentId,
    EnvironmentState, EnvironmentView, Error, NativeLock, Operation, OutcomeState, Owner,
    PackageName, Payload, Receipt, Router, RuntimeReport, TargetIdentity,
};
use scud_runtime::Runtime;
use scud_store::{EnvironmentRegistry, InventoryStore, StoreError};

use crate::{Context, VERSION, change, exports, roots, sources};

/// What a package manager and Scud's records need at least to end what they have begun.
const NEEDED_BYTES: u64 = 256 << 20;
const NEEDED_INODES: u64 = 5_000;

pub fn run(settings: &EffectiveSettings, context: &Context) -> Envelope {
    let findings = findings(settings, context);
    let unseen: Vec<_> = findings
        .iter()
        .filter(|finding| !finding.examined)
        .map(|finding| finding.message.clone())
        .collect();
    let operation = Operation::Doctor;
    let payload = Payload::Diagnosis(Diagnosis {
        owner_uid: context.actor_uid,
        findings,
    });
    match unseen.is_empty() {
        true => Envelope::success(operation, None, payload),
        false => Envelope {
            payload: Some(payload),
            ..Envelope::failure(&Error::new(Cause::NotExamined(unseen), Some(operation)))
        },
    }
}

/// Everything that needs attention. What could not be looked at is a finding too.
pub fn findings(settings: &EffectiveSettings, context: &Context) -> Vec<Concern> {
    let mut doctor = Doctor {
        context,
        findings: Vec::new(),
        full: BTreeSet::new(),
        knows_environments: true,
    };
    let receipts = doctor.records(settings);
    doctor.environments(&receipts);
    let native = doctor.managers(&Router::new(context.backends, settings), &receipts);
    doctor.room(&native, "packages", "sudo pacman -Sc");
    let own = context.foreign.iter();
    let own = own.flat_map(|foreign| {
        [
            foreign.user_records.clone(),
            foreign.user_operations.clone(),
        ]
    });
    let records: Vec<_> = [context.operations.clone()]
        .into_iter()
        .chain(own)
        .collect();
    doctor.room(&records, "Scud's records", "df -h");
    doctor.findings
}

struct Doctor<'a> {
    context: &'a Context<'a>,
    findings: Vec<Concern>,
    /// The file systems that are named already. One full disk is one finding.
    full: BTreeSet<u64>,
    /// Whether the user's record of them can be read.
    knows_environments: bool,
}

impl Doctor<'_> {
    fn add(&mut self, code: ConcernCode, message: impl Into<String>, next: impl Into<String>) {
        self.findings.push(Concern {
            code,
            environment_id: None,
            examined: true,
            message: message.into(),
            next: next.into(),
        });
    }

    fn unseen(&mut self, code: ConcernCode, message: impl Into<String>, next: impl Into<String>) {
        self.add(code, message, next);
        self.findings
            .last_mut()
            .expect("it was just added")
            .examined = false;
    }

    /// Names the environment that the last finding is about.
    fn about(&mut self, environment: &EnvironmentId) {
        let last = self.findings.last_mut().expect("it was just added");
        last.environment_id = Some(environment.clone());
    }

    /// `sudo` for what only root may do.
    fn as_owner(&self, owner: Owner, command: &str) -> String {
        match owner == Owner::System && self.context.actor_uid != 0 {
            true => format!("sudo {command}"),
            false => command.to_owned(),
        }
    }

    /// Reads all of Scud's own records and returns the operations, oldest first.
    fn records(&mut self, settings: &EffectiveSettings) -> Vec<Receipt> {
        let context = self.context;
        let mut receipts = Vec::new();
        for records in change::records(context) {
            match records.journal.each() {
                Ok(entries) => {
                    for entry in entries {
                        match entry {
                            Ok(entry) => receipts.push(entry.receipt),
                            Err(error) => self.unreadable(&error),
                        }
                    }
                }
                Err(error) => self.unreadable(&error),
            }
            if let Err(error) = records.intents.read() {
                self.unreadable(&error);
            }
        }
        receipts.sort_by(|one, other| one.started_at.cmp(&other.started_at));
        if let Some(foreign) = &context.foreign {
            let registries = [
                (&foreign.user_records, Owner::User { uid: foreign.uid }),
                (&foreign.system_records, Owner::System),
            ];
            for (directory, owner) in registries {
                let registry = EnvironmentRegistry::new(directory, owner, VERSION);
                if let Err(error) = registry.read() {
                    self.knows_environments &= owner == Owner::System;
                    // Without it nobody knows which roots are Scud's, so it is not to be replaced.
                    self.unseen(
                        ConcernCode::RecordUnreadable,
                        format!(
                            "{error}. Without this record Scud finds none of its environments. \
                             Bring the file back from a copy. The roots themselves are still there"
                        ),
                        "podman ps --all --filter name=scud-",
                    );
                }
            }
        }
        if let Err(cause) = exports::all(context) {
            self.unseen(
                ConcernCode::RecordUnreadable,
                format!("the record of exports: {cause}"),
                "scud exports",
            );
        }
        if let Err(cause) = sources::with_disabled(settings.clone(), context) {
            self.unseen(
                ConcernCode::RecordUnreadable,
                format!("the decisions about sources: {cause}"),
                "scud sources list",
            );
        }
        receipts
    }

    /// Reads the last known packages of an environment.
    fn inventory(&mut self, target: &TargetIdentity) {
        let Some(state) = &self.context.state else {
            return;
        };
        let store = InventoryStore::new(state.join("inventory"), VERSION);
        if let Err(error) = store.last(target) {
            self.unreadable(&error);
            self.about(&target.environment_id);
        }
    }

    fn unreadable(&mut self, error: &StoreError) {
        let quoted =
            |path: &Path| format!("'{}'", path.display().to_string().replace('\'', r"'\''"));
        let next = match error {
            StoreError::Invalid { path, .. } => {
                let shared = &self.context.operations;
                // Who asked for packages is recorded beside the operations.
                let is_shared = path.starts_with(shared) || path.parent() == shared.parent();
                let owner = match is_shared {
                    true => Owner::System,
                    false => Owner::User {
                        uid: self.context.actor_uid,
                    },
                };
                let path = quoted(path);
                self.as_owner(owner, &format!("mv --no-clobber {path} {path}.unreadable"))
            }
            StoreError::NewerFormat { .. } => "scud --version".to_owned(),
            StoreError::Io { path, .. } => format!("ls -ld {}", quoted(path)),
            _ => "scud history".to_owned(),
        };
        let advice = match error {
            StoreError::Invalid { .. } => {
                ". Scud changes nothing beside it until it can be read or is out of the way. \
                 Bring it back from a copy if you have one; without it nobody knows what it said"
            }
            StoreError::NewerFormat { .. } => ". Use the Scud that wrote it",
            _ => "",
        };
        self.unseen(
            ConcernCode::RecordUnreadable,
            format!("{error}{advice}"),
            next,
        );
    }

    /// Compares the environments with their operations and their roots. What the records say about
    /// one root is one finding, and so is a root that is gone.
    fn environments(&mut self, receipts: &[Receipt]) {
        // That the record cannot be read is known already.
        let views = roots::environments(self.context).unwrap_or_default();
        let Some(foreign) = self.context.foreign.as_ref().filter(|_| !views.is_empty()) else {
            return;
        };
        let report = foreign.runtime.probe();
        self.runtime(&report);
        for view in &views {
            let root = &view.environment.root().root;
            let way_back = self.checkpoints(view, foreign.runtime, report.storage.is_some());
            let is_whole = view.state.is_usable()
                || [EnvironmentState::Updating, EnvironmentState::NeedsRepair]
                    .contains(&view.state);
            // One that is being built or removed may be there or not.
            let seen = is_whole.then(|| foreign.runtime.state(root));
            if matches!(
                seen.as_ref().map(|seen| seen.as_deref()),
                Some(Ok("absent"))
            ) {
                self.missing(view, &way_back);
                continue;
            }
            self.environment(view, receipts, &way_back);
            let reason = match seen {
                None => continue,
                // It is a finding already that the runtime itself does not answer.
                Some(_) if report.storage.is_none() => continue,
                Some(Ok(state)) => match state.as_str() {
                    "created" | "stopped" | "exited" | "running" | "paused" => continue,
                    state => format!("it is `{state}`, which Scud does not know"),
                },
                Some(Err(error)) => error.to_string(),
            };
            let message = format!("the root of {}: {reason}", view.identity().name);
            let next = format!("podman inspect {root}");
            self.unseen(ConcernCode::RootUnknown, message, next);
            self.about(&view.environment.environment_id);
        }
    }

    /// Asks the runtime for every checkpoint and returns what to say about the newest one that it
    /// has, where the root itself is not as it should be.
    fn checkpoints(
        &mut self,
        view: &EnvironmentView,
        runtime: &dyn Runtime,
        answers: bool,
    ) -> String {
        // While an environment is removed, its checkpoints go one after the other.
        if view.state == EnvironmentState::Removing || !answers {
            return String::new();
        }
        let id = &view.environment.environment_id;
        let name = view.identity().name;
        let mut newest: Option<&Checkpoint> = None;
        for checkpoint in &view.environment.checkpoints {
            // Whoever makes one is still at it, or the next command removes it.
            let Some(stored) = &checkpoint.stored else {
                continue;
            };
            let Checkpoint {
                id: own,
                taken_at,
                image,
                ..
            } = checkpoint;
            match runtime.holds(&stored.digest, id.as_str()) {
                Ok(true) => {
                    if newest.is_none_or(|newest| newest.taken_at <= *taken_at) {
                        newest = Some(checkpoint);
                    }
                    continue;
                }
                Ok(false) => self.add(
                    ConcernCode::CheckpointMissing,
                    format!(
                        "the checkpoint {own} of {name} from {taken_at} is gone, so nobody can go \
                         back to it. This makes Scud forget it, and `scud env checkpoint {id}` \
                         takes a new one"
                    ),
                    format!("scud env checkpoint {id} --remove {own}"),
                ),
                Err(error) => self.unseen(
                    ConcernCode::CheckpointUnknown,
                    format!("the checkpoint {own} of {name}: {error}"),
                    format!("podman image inspect {image}"),
                ),
            }
            self.about(id);
        }
        newest.map_or_else(String::new, |Checkpoint { id, taken_at, .. }| {
            format!(
                ". `scud rollback {id}` shows how to go back to the packages of {taken_at} instead"
            )
        })
    }

    fn missing(&mut self, view: &EnvironmentView, way_back: &str) {
        let id = &view.environment.environment_id;
        self.add(
            ConcernCode::RootMissing,
            format!(
                "the root of {} is gone, with its packages. A rebuild makes a new one, and /home \
                 stays if its volume is still there{way_back}",
                view.identity().name
            ),
            format!("scud env rebuild {id}"),
        );
        self.about(id);
    }

    /// What the records say about one environment.
    fn environment(&mut self, view: &EnvironmentView, receipts: &[Receipt], way_back: &str) {
        let target = view.identity();
        let (id, name) = (&target.environment_id, &target.name);
        let own = || of_root(receipts, &target);
        if let Some(open) = own().find(|receipt| receipt.is_unresolved()) {
            self.unresolved(open, name);
        } else if view.state == EnvironmentState::NeedsRepair {
            let is_repair = |receipt: &&Receipt| state(receipt) == Some(OutcomeState::NeedsRepair);
            let cause = own().filter(is_repair).last();
            let cause = cause.and_then(|receipt| receipt.operation_id.as_deref());
            let cause = cause.map_or_else(String::new, |id| format!(", since operation {id}"));
            self.add(
                ConcernCode::NeedsRepair,
                format!(
                    "{name} is not as planned{cause}. If somebody has finished it since, `scud \
                     reconcile` finds that out. A rebuild gives it a new root without the packages \
                     of the old one, and /home stays{way_back}"
                ),
                format!("scud env rebuild {id}"),
            );
        } else if !view.state.is_usable() {
            let next = match view.state {
                EnvironmentState::Updating => "scud reconcile".to_owned(),
                _ => format!("scud env remove {id} --yes"),
            };
            self.add(
                ConcernCode::EnvironmentNotReady,
                format!(
                    "{name} is {}. If no other Scud is working on it, one was interrupted",
                    view.state
                ),
                next,
            );
        } else {
            return;
        }
        self.about(id);
    }

    fn unresolved(&mut self, receipt: &Receipt, name: &str) {
        let id = receipt.operation_id.as_deref().unwrap_or_default();
        let next = self.as_owner(receipt.plan.target.owner, "scud reconcile");
        self.add(
            ConcernCode::OperationUnresolved,
            format!(
                "nobody knows how operation {id} in {name} ended. It still runs, or it was \
                 interrupted"
            ),
            next,
        );
    }

    /// Asks every package manager, without starting a root, and returns the places where the
    /// host's own packages are.
    fn managers(&mut self, router: &Router, receipts: &[Receipt]) -> Vec<PathBuf> {
        let mut places = Vec::new();
        for backend in self.context.backends {
            let records = match backend.environments() {
                Ok(records) => records,
                // It reads the record of environments, which is named already.
                Err(_) if !self.knows_environments => continue,
                Err(failure) => {
                    let message = format!("`{}` {failure}", backend.id());
                    self.unseen(ConcernCode::NativeUnreadable, message, "scud list");
                    continue;
                }
            };
            for record in records {
                let target = TargetIdentity {
                    environment_id: record.environment_id,
                    name: record.name,
                    backend: backend.id().clone(),
                    owner: record.owner,
                    generation: record.generation,
                };
                self.inventory(&target);
                if target.owner != Owner::System {
                    continue;
                }
                self.repairs(&target, receipts);
                match router.examine(&target, Operation::Doctor) {
                    Ok(examined) => {
                        places.extend(examined.places);
                        if let Some(lock) = &examined.lock {
                            self.lock(lock);
                            self.about(&target.environment_id);
                        }
                    }
                    Err(error) => {
                        let message = format!("{}: {error}", target.name);
                        self.unseen(ConcernCode::NativeUnreadable, message, "scud list");
                        self.about(&target.environment_id);
                    }
                }
            }
        }
        places
    }

    /// What is left open of the changes of the host.
    fn repairs(&mut self, target: &TargetIdentity, receipts: &[Receipt]) {
        let own = || of_root(receipts, target);
        if let Some(open) = own().find(|receipt| receipt.is_unresolved()) {
            self.unresolved(open, &target.name);
            self.about(&target.environment_id);
            return;
        }
        // A later change that succeeded ran pacman to its end, with all of its hooks.
        let later = own().skip_while(|receipt| state(receipt) != Some(OutcomeState::NeedsRepair));
        let mut open: Vec<&Receipt> = Vec::new();
        for receipt in later {
            match state(receipt) {
                Some(OutcomeState::NeedsRepair) => open.push(receipt),
                Some(OutcomeState::Succeeded) => open.clear(),
                _ => {}
            }
        }
        if open.is_empty() {
            return;
        }
        let ids: Vec<_> = open
            .iter()
            .filter_map(|one| one.operation_id.as_deref())
            .collect();
        let actions = open
            .iter()
            .flat_map(|receipt| &receipt.plan.proposal.actions);
        let packages = actions.filter(|action| action.after_version_raw.is_some());
        let packages: BTreeSet<_> = packages
            .filter_map(|action| action.name.parse::<PackageName>().ok())
            .collect();
        let words: String = packages
            .iter()
            .map(|name| format!(" {}", name.as_str()))
            .collect();
        let next = match words.is_empty() {
            true => format!("scud history {}", ids.last().copied().unwrap_or_default()),
            // With `-u`, this never is a part of an update.
            false => format!("sudo pacman -Su --{words}"),
        };
        self.add(
            ConcernCode::NeedsRepair,
            format!(
                "{} did not end as planned: operation {}. Installing the packages again also runs \
                 their hooks, and pacman then calls those that were not installed before explicitly \
                 installed. Scud does not see that, so this goes away with the next change that \
                 succeeds",
                target.name,
                ids.join(", ")
            ),
            next,
        );
        self.about(&target.environment_id);
    }

    fn lock(&mut self, lock: &NativeLock) {
        let path = lock.path.display();
        if !lock.processes.is_empty() {
            let ids: Vec<_> = lock.processes.iter().map(ToString::to_string).collect();
            let ids = ids.join(",");
            self.add(
                ConcernCode::NativeLockHeld,
                format!("pacman is changing the packages or waits for an answer: process {ids}"),
                format!("ps -o pid,user,etime,args -p {ids}"),
            );
            return;
        }
        let age = match lock.predates_boot {
            true => " It is older than the last start of this machine.",
            false => "",
        };
        self.add(
            ConcernCode::NativeLockLeft,
            format!(
                "pacman's lock {path} exists, and no process that you can see is named pacman.{age} \
                 Another program may hold it. Only if nothing has it open, somebody left it \
                 behind, and it can be deleted"
            ),
            format!("sudo fuser --verbose {path}"),
        );
    }

    fn runtime(&mut self, report: &RuntimeReport) {
        for problem in &report.problems {
            if let ("storage-bytes-low" | "storage-inodes-low", Some(storage)) =
                (problem.code.as_str(), &report.storage)
            {
                let device = device(Path::new(&storage.path));
                if device.is_none_or(|device| self.full.insert(device)) {
                    self.add(ConcernCode::RoomLow, &problem.message, "podman system df");
                }
                continue;
            }
            let message = format!("{}: {}", problem.code, problem.message);
            let (code, next) = (ConcernCode::RuntimeNotReady, "scud env doctor");
            match report.storage {
                Some(_) => self.add(code, message, next),
                // It ended there, so nobody looked at the rest.
                None => self.unseen(code, message, next),
            }
        }
    }

    /// Measures the file systems of these places. A place that does not exist yet will be where
    /// its nearest directory is.
    fn room(&mut self, places: &[PathBuf], what: &str, next: &str) {
        for place in places {
            let mut existing = place.ancestors();
            let is_there = |path: &&Path| !matches!(path.try_exists(), Ok(false));
            let place = existing.find(is_there).unwrap_or(place);
            let room = statvfs(place);
            let (Ok(room), Some(device)) = (room, device(place)) else {
                let message = format!(
                    "the room for {what} at {} cannot be measured",
                    place.display()
                );
                self.unseen(
                    ConcernCode::RoomUnknown,
                    message,
                    format!("df -h {}", place.display()),
                );
                continue;
            };
            let bytes = room.f_bavail.saturating_mul(room.f_frsize);
            // Some file systems make inodes as they need them and report none at all.
            let has_inodes = room.f_files == 0 || room.f_favail >= NEEDED_INODES;
            if bytes >= NEEDED_BYTES && has_inodes || !self.full.insert(device) {
                continue;
            }
            let left = match has_inodes {
                true => format!("{} MiB", bytes >> 20),
                false => format!("{} more files", room.f_favail),
            };
            let next = match next {
                "df -h" => format!("df -h {}", place.display()),
                next => next.to_owned(),
            };
            let message = format!(
                "{what} at {} have room for {left} only, which may not be enough for a change",
                place.display()
            );
            self.add(ConcernCode::RoomLow, message, next);
        }
    }
}

fn state(receipt: &Receipt) -> Option<OutcomeState> {
    receipt.outcome.as_ref().map(|outcome| outcome.state)
}

/// The operations in exactly this root.
fn of_root<'r>(
    receipts: &'r [Receipt],
    target: &TargetIdentity,
) -> impl Iterator<Item = &'r Receipt> {
    let place = (target.environment_id.clone(), target.generation);
    receipts.iter().filter(move |receipt| {
        let own = &receipt.plan.target;
        (&own.environment_id, own.generation) == (&place.0, place.1)
    })
}

fn device(path: &Path) -> Option<u64> {
    fs::metadata(path).ok().map(|found| found.dev())
}

/// The text for people.
pub fn lines(diagnosis: &Diagnosis) -> Vec<String> {
    let mut lines = Vec::new();
    for finding in &diagnosis.findings {
        let place = finding.environment_id.as_ref();
        let place = place.map_or_else(String::new, |id| format!(" in {id}"));
        lines.push(format!("{}{place}: {}.", finding.code, finding.message));
        lines.push(format!("  next: {}", finding.next));
    }
    if diagnosis.findings.is_empty() {
        lines.push("Nothing needs attention.".to_owned());
    }
    lines.push(format!(
        "Looked at: Scud's records, the host's package manager, the environments of user {} with \
         their checkpoints, and the room for them. No root was started, so this says nothing about the inside of one.",
        diagnosis.owner_uid
    ));
    lines
}
