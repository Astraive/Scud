//! Plans a change with pacman's own solver, and lets pacman carry it out.

use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
    ffi::OsStr,
    fs, io,
    os::unix::{fs::symlink, process::CommandExt},
    path::{Path, PathBuf},
    process::Command,
};

use scud_core::{
    Action, ActionCause, Artifact, AuthorizedPlan, BackendFailure, Blocker, BlockerCode,
    ChangeRequest, Completion, Component, Digest, Effect, Ending, Evidence, Impact, Inputs,
    InstallReason, InstalledPackage, Leftovers, PackageCandidate, PackageName, Plan, Proposal,
    SignatureVerdict, SourceTrust,
};
use tempfile::TempDir;

use crate::{
    PacmanBackend,
    command::{Progress, malformed, read_failure, unknown},
    dialogue::{self, Listed, Reply, Transcript},
    repair,
};

const PROCEED: [&str; 2] = [
    ":: Proceed with installation? [Y/n] ",
    ":: Do you want to remove these packages? [Y/n] ",
];
/// How the names of Scud's own temporary directories start.
const TEMPORARY_PREFIX: &str = "scud-";
const DOWNLOAD: &str = ":: Proceed with download? [Y/n] ";
const DELETE_DAMAGED: &str = "Do you want to delete it? [Y/n] ";
const PROXIES: [&str; 10] = [
    "http_proxy",
    "https_proxy",
    "ftp_proxy",
    "all_proxy",
    "no_proxy",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "FTP_PROXY",
    "ALL_PROXY",
    "NO_PROXY",
];

/// What pacman answered when it was stopped right before a change.
pub(crate) struct Rehearsal {
    pub transcript: Transcript,
    /// Absent when it did not get as far as asking whether to go on.
    listed: Option<Vec<Listed>>,
    replaced: Vec<Replaced>,
    protected: Option<String>,
}

/// A package that has to go for another one.
pub(crate) struct Replaced {
    gone: String,
    /// As pacman wrote it, with or without its version.
    successor: String,
    /// The repository names the new package as the successor of the old one, and pacman gives it
    /// the old one's reason. Otherwise the two are only in conflict.
    declared: bool,
}

/// What the path of Scud's temporary directory for this operation has, and so pacman's log too.
pub(crate) fn mark(operation_id: &str) -> String {
    format!("{TEMPORARY_PREFIX}{operation_id}-")
}

pub(crate) fn failed(error: io::Error) -> BackendFailure {
    read_failure(error.kind())
}

pub(crate) fn blocker(code: BlockerCode, message: impl Into<String>) -> Blocker {
    Blocker {
        code,
        message: message.into(),
    }
}

fn install_arguments(target: &str) -> Vec<String> {
    ["-S", "--needed", "--", target].map(str::to_owned).into()
}

fn remove_arguments(name: &str) -> Vec<String> {
    ["-R", "--", name].map(str::to_owned).into()
}

/// Lets pacman use the proxies of the user, as `sudo -E` would.
pub(crate) fn forward_proxies(command: &mut Command) {
    command.envs(
        PROXIES
            .iter()
            .filter_map(|name| Some((name, std::env::var_os(name)?))),
    );
}

/// `-Syy` and not `-Sy`, so that pacman takes over the lists whatever their dates are.
const UPDATE: [&str; 1] = ["-Syyu"];

impl PacmanBackend {
    pub(crate) fn plan_install(
        &self,
        wanted: &PackageCandidate,
        progress: Progress,
    ) -> Result<Proposal, BackendFailure> {
        let database = self.database(progress)?;
        let lists = database.join("sync");
        let installed = self.settled_inventory(&database, progress)?;
        let mut proposal = self.proposal(&installed, Some(&lists), progress)?;
        let target = format!("{}/{}", wanted.repository, wanted.name);
        let view = view(&database, &lists)?;
        let rehearsal = self.rehearse(view.path(), &install_arguments(&target), progress)?;
        if rehearsal.transcript.has_nothing_to_do() {
            if installed.iter().any(|package| {
                package.name == wanted.name && package.reason == InstallReason::Dependency
            }) {
                progress(&format!(
                    "{} is installed as a dependency and stays one. `pacman -D --asexplicit {0}` \
                     marks it as wanted.",
                    wanted.name
                ));
            }
            proposal.nothing_to_do = true;
            return Ok(proposal);
        }
        let selection = ["-Sp", "--needed", "--", &target];
        self.select(
            &mut proposal,
            &installed,
            rehearsal,
            (view.path(), &selection),
            Some(wanted),
            progress,
        )?;
        if proposal.actions.is_empty() {
            return Ok(proposal);
        }
        proposal
            .blockers
            .extend(self.partial_upgrade(&proposal.actions, progress)?);
        self.settled(&database, &proposal.inputs, Some(&lists), progress)?;
        Ok(proposal)
    }

    /// The whole system with the fetched lists. pacman has not seen them yet.
    pub(crate) fn plan_update(&self, progress: Progress) -> Result<Proposal, BackendFailure> {
        let database = self.database(progress)?;
        let (native, lists) = (database.join("sync"), self.fetched_lists());
        let installed = self.settled_inventory(&database, progress)?;
        let mut proposal = self.proposal(&installed, Some(&lists), progress)?;
        if let Some(blocker) = self.unusable_lists(&native, progress)? {
            proposal.blockers.push(blocker);
            return Ok(proposal);
        }
        let view = view(&database, &lists)?;
        let rehearsal = self.rehearse(view.path(), &["-Su".to_owned()], progress)?;
        // Packages that the configuration holds back are the administrator's own decision, and
        // still something to know.
        proposal.remarks = rehearsal.transcript.messages();
        proposal.synchronizes =
            self.package_lists(&native, progress)? != proposal.inputs.package_lists;
        if rehearsal.transcript.has_nothing_to_do() {
            proposal.nothing_to_do = !proposal.synchronizes;
        } else {
            self.select(
                &mut proposal,
                &installed,
                rehearsal,
                (view.path(), &["-Sup"]),
                None,
                progress,
            )?;
            // Without a complete set of changes nothing happens at all.
            proposal.synchronizes &= !proposal.actions.is_empty();
        }
        self.settled(&database, &proposal.inputs, Some(&lists), progress)?;
        Ok(proposal)
    }

    /// Fills in what pacman selected: every action with its file, or why there is none.
    pub(crate) fn select(
        &self,
        proposal: &mut Proposal,
        installed: &[InstalledPackage],
        rehearsal: Rehearsal,
        (view, selection): (&Path, &[&str]),
        wanted: Option<&PackageCandidate>,
        progress: Progress,
    ) -> Result<(), BackendFailure> {
        let choices = dialogue::provider_choices(&rehearsal.transcript.text);
        if !choices.is_empty() {
            proposal.blockers = choices
                .into_iter()
                .map(|choice| {
                    let message = format!(
                        "there are {} Install one of them first.",
                        choice.replace(':', ".")
                    );
                    blocker(BlockerCode::ProviderChoice, message)
                })
                .collect();
            return Ok(());
        }
        let Some(listed) = &rehearsal.listed else {
            proposal.blockers = rehearsal.blockers(progress)?;
            return Ok(());
        };

        let known: BTreeMap<_, _> = installed
            .iter()
            .map(|package| (package.name.as_str(), package))
            .collect();
        let artifacts = self.artifacts(view, selection, progress)?;
        // pacman leaves the word out when the new packages have no size.
        let additions: BTreeSet<_> = artifacts.iter().map(|found| found.identity()).collect();
        let expected: BTreeSet<_> = listed
            .iter()
            .filter(|package| !package.removal)
            .map(|package| (package.name.as_str(), package.version.as_str()))
            .collect();
        if additions != expected || additions.len() != artifacts.len() {
            return Err(unknown("inconsistent-transaction"));
        }
        for found in &artifacts {
            let before = known.get(found.name.as_str()).copied();
            let requested = wanted.is_some_and(|wanted| found.name == wanted.name);
            if requested && wanted.is_some_and(|wanted| found.version != wanted.version_raw) {
                return Err(unknown("inconsistent-transaction"));
            }
            let predecessors: Vec<_> = rehearsal
                .replaced
                .iter()
                .filter(|replaced| replaced.declared && found.is_called(&replaced.successor))
                .filter_map(|replaced| known.get(replaced.gone.as_str()))
                .collect();
            let effect = match before {
                None => Effect::Install,
                Some(before) => {
                    let order = self
                        .programs
                        .compare_versions(&before.version_raw, &found.version)?;
                    match order {
                        Ordering::Greater => Effect::Downgrade,
                        Ordering::Equal => Effect::Reinstall,
                        Ordering::Less => Effect::Upgrade,
                    }
                }
            };
            proposal.actions.push(Action {
                effect,
                cause: if requested {
                    ActionCause::Requested
                } else if wanted.is_none() && (before.is_some() || !predecessors.is_empty()) {
                    ActionCause::Update
                } else {
                    ActionCause::Dependency
                },
                name: found.name.clone(),
                arch: found.arch.clone(),
                before_version_raw: before.map(|before| before.version_raw.clone()),
                after_version_raw: Some(found.version.clone()),
                reason: if requested {
                    InstallReason::Explicit
                } else if let Some(before) = before {
                    before.reason
                } else if predecessors
                    .iter()
                    .any(|old| old.reason == InstallReason::Explicit)
                {
                    InstallReason::Explicit
                } else {
                    InstallReason::Dependency
                },
                artifact: Some(Artifact {
                    source_id: self.source.clone(),
                    repository: found.repository.clone(),
                    file_name: found.file_name.clone(),
                    sha256: found.sha256.clone(),
                }),
            });
        }
        for gone in listed.iter().filter(|package| package.removal) {
            let before = known
                .get(gone.name.as_str())
                .filter(|before| before.version_raw == gone.version)
                .ok_or_else(|| unknown("inconsistent-transaction"))?;
            let successor = rehearsal
                .replaced
                .iter()
                .find(|replaced| replaced.gone == gone.name)
                .and_then(|replaced| {
                    artifacts
                        .iter()
                        .find(|found| found.is_called(&replaced.successor))
                })
                .ok_or_else(|| unknown("unexplained-removal"))?;
            let cause = ActionCause::ReplacedBy {
                name: successor.name.clone(),
            };
            proposal.actions.push(removal(before, cause));
        }

        let repositories: BTreeSet<_> = artifacts
            .iter()
            .map(|found| found.repository.as_str())
            .collect();
        for repository in repositories {
            let trust = self.trust(repository, progress)?;
            if !trust.signature_required {
                proposal.blockers.push(blocker(
                    BlockerCode::UnsignedSource,
                    format!("pacman does not require trusted signatures for `{repository}`"),
                ));
            }
            proposal.trust.push(trust);
        }
        proposal.impact = Impact {
            download_bytes: Some(artifacts.iter().map(|found| found.download).sum()),
            cached: artifacts
                .iter()
                .filter(|found| found.download == 0)
                .map(|found| found.name.clone())
                .collect(),
            installed_change_raw: size_change(&rehearsal.transcript.text),
            // Package metadata says neither. pacman runs whatever hooks and scripts it finds.
            services: None,
            restart_required: None,
        };
        Ok(())
    }

    pub(crate) fn plan_removal(
        &self,
        name: &PackageName,
        progress: Progress,
    ) -> Result<Proposal, BackendFailure> {
        let database = self.database(progress)?;
        let installed = self.settled_inventory(&database, progress)?;
        let mut proposal = self.proposal(&installed, None, progress)?;
        let Some(package) = installed
            .iter()
            .find(|package| package.name == name.as_str())
        else {
            proposal.nothing_to_do = true;
            return Ok(proposal);
        };
        let view = view(&database, &database.join("sync"))?;
        let rehearsal = self.rehearse(view.path(), &remove_arguments(&package.name), progress)?;
        if let Some(protected) = &rehearsal.protected {
            let message = protected.clone();
            proposal
                .blockers
                .push(blocker(BlockerCode::Protected, message));
            return Ok(proposal);
        }
        let Some(listed) = &rehearsal.listed else {
            proposal.blockers = rehearsal.blockers(progress)?;
            return Ok(proposal);
        };
        let only = listed.len() == 1
            && listed[0].name == package.name
            && listed[0].version == package.version_raw;
        if !only {
            return Err(unknown("unexpected-removal"));
        }
        proposal.actions = vec![removal(package, ActionCause::Requested)];
        proposal.leftovers = Some(Leftovers {
            unneeded: self.unneeded_after(&package.name)?,
            kept_configuration: self.changed_configuration(&package.name)?,
        });
        proposal.impact.installed_change_raw = size_change(&rehearsal.transcript.text);
        proposal.impact.download_bytes = Some(0);
        self.settled(&database, &proposal.inputs, None, progress)?;
        Ok(proposal)
    }

    /// Lets pacman download and check the planned files, and measures the result.
    pub(crate) fn stage(
        &self,
        plan: &Plan,
        progress: Progress,
    ) -> Result<Vec<Evidence>, BackendFailure> {
        let database = self.database(progress)?;
        let artifacts: Vec<_> = plan
            .proposal
            .actions
            .iter()
            .filter_map(|action| Some((action, action.artifact.as_ref()?)))
            .collect();
        let directory = private_directory(TEMPORARY_PREFIX)?;
        let mut command = self.programs.command("pacman");
        command.arg("--config").arg(&self.programs.config);
        // pacman does not know the lists of an update yet.
        let view = match plan.change {
            ChangeRequest::Update => Some(view(&database, &self.fetched_lists())?),
            _ => None,
        };
        if let Some(view) = &view {
            command.arg("--dbpath").arg(view.path());
        }
        command.args(["--color", "never", "-Sw", "--"]).args(
            artifacts
                .iter()
                .map(|(action, artifact)| format!("{}/{}", artifact.repository, action.name)),
        );
        forward_proxies(&mut command);
        let mut download = || {
            let mut has_deleted = false;
            let transcript = dialogue::hold(&mut command, directory.path(), |_, question| {
                // A damaged file would otherwise stay in the cache and fail every later attempt.
                has_deleted |= question == DELETE_DAMAGED;
                if [DOWNLOAD, DELETE_DAMAGED].contains(&question) {
                    Reply::Yes
                } else {
                    Reply::Stop
                }
            });
            Ok((transcript?, has_deleted))
        };
        let (mut transcript, has_deleted) = download()?;
        // It may have been damaged in the cache, for example by a power cut. What the mirror
        // delivers is checked in the same way, and only gets this one chance.
        if !transcript.succeeded() && has_deleted {
            progress("pacman found a damaged file and deleted it. Downloading it again");
            (transcript, _) = download()?;
        }
        if !transcript.succeeded() {
            let mut missing = Vec::new();
            for (_, artifact) in &artifacts {
                if self.cached(&artifact.file_name, progress)?.is_none() {
                    missing.push(artifact.file_name.clone());
                }
            }
            return Err(if transcript.found_the_lock_held() {
                BackendFailure::Busy
            } else {
                match transcript.failure(progress) {
                    BackendFailure::Unknown(_)
                        if transcript.lacks_files() && !missing.is_empty() =>
                    {
                        BackendFailure::NotFetched(missing)
                    }
                    failure => failure,
                }
            });
        }
        artifacts
            .iter()
            .map(|(_, artifact)| {
                let file = self.cached(&artifact.file_name, progress)?;
                let file = file.ok_or(BackendFailure::VerificationFailed)?;
                let required = plan
                    .proposal
                    .trust
                    .iter()
                    .any(|t| t.repository == artifact.repository && t.signature_required);
                Ok(Evidence {
                    file_name: artifact.file_name.clone(),
                    sha256: Digest::of_file(&file).map_err(failed)?,
                    // pacman has just accepted the files under this policy.
                    signature: if required {
                        SignatureVerdict::Trusted
                    } else {
                        SignatureVerdict::Missing
                    },
                })
            })
            .collect()
    }

    /// Where pacman has a downloaded file.
    pub(crate) fn cached(
        &self,
        file_name: &str,
        progress: Progress,
    ) -> Result<Option<PathBuf>, BackendFailure> {
        let caches = self.programs.configuration(&["CacheDir"], progress)?;
        let mut files = caches.lines().map(|cache| Path::new(cache).join(file_name));
        Ok(files.find(|file| file.is_file()))
    }

    /// Starts the real transaction and agrees to it only if, while pacman holds its lock, it is
    /// exactly the authorized one.
    pub(crate) fn commit(
        &self,
        authorized: &AuthorizedPlan,
        operation_id: &str,
        progress: Progress,
    ) -> Result<Completion, BackendFailure> {
        let plan = authorized.plan();
        let actions = &plan.proposal.actions;
        let requested = actions
            .iter()
            .find(|action| action.cause == ActionCause::Requested);
        let arguments = match (plan.change, requested) {
            (ChangeRequest::Update, None) => UPDATE.map(str::to_owned).into(),
            (ChangeRequest::Repair, None) => repair::arguments(&repair::named(actions)),
            (ChangeRequest::Install | ChangeRequest::Remove, Some(requested)) => {
                match &requested.artifact {
                    Some(found) => {
                        install_arguments(&format!("{}/{}", found.repository, requested.name))
                    }
                    None => remove_arguments(&requested.name),
                }
            }
            _ => return Err(unknown("no-requested-package")),
        };
        let removed: BTreeSet<_> = actions
            .iter()
            .filter(|action| action.effect == Effect::Remove)
            .map(|action| action.name.as_str())
            .collect();
        let database = self.database(progress)?;

        // pacman logs its own command line, and with this path the ID of the operation.
        let directory = private_directory(&mark(operation_id))?;
        let config = directory.path().join("pacman.conf");
        if plan.change == ChangeRequest::Update {
            self.configure_fetched_lists(&config, progress)?;
        } else {
            let include = format!("Include = {}\n", self.programs.config.display());
            fs::write(&config, include).map_err(failed)?;
        }
        let mut command = self.programs.command("pacman");
        command.arg("--config").arg(&config);
        command.args(["--color", "never"]).args(arguments);
        self.keep_list_format(&mut command, progress)?;
        // An interrupt at the terminal ends Scud, and pacman still finishes what it has begun.
        command.process_group(0);

        // How much pacman had printed when Scud said yes.
        let mut agreed = None;
        let mut stopped = None;
        let transcript = dialogue::hold(&mut command, directory.path(), |text, question| {
            let goes = dialogue::conflict(question).or_else(|| dialogue::replacement(question));
            if goes.is_some_and(|(_, gone)| removed.contains(gone)) {
                return Reply::Yes;
            }
            if !PROCEED.contains(&question) {
                stopped = Some(BackendFailure::Stale(vec![Component::Proposal]));
                return Reply::Stop;
            }
            match self.still_planned(plan, &database, text, progress) {
                Ok(()) => {
                    agreed = Some(text.len());
                    Reply::LastYes
                }
                Err(failure) => {
                    stopped = Some(failure);
                    Reply::Stop
                }
            }
        })?;
        if let Some(failure) = stopped {
            return Err(failure);
        }
        let mut completion = Completion {
            succeeded: transcript.succeeded(),
            messages: transcript.messages(),
            failed_steps: agreed.map_or_else(Vec::new, |agreed| transcript.failed_steps(agreed)),
            new_configuration: transcript.new_configuration(),
        };
        // pacman only took over the lists, and that needs no question.
        if agreed.is_none() && actions.is_empty() && transcript.has_nothing_to_do() {
            let native = database.join("sync");
            self.settled(&database, &plan.proposal.inputs, Some(&native), progress)?;
            return Ok(completion);
        }
        if agreed.is_none() {
            // It ended before the question, so nothing has changed.
            return Err(if transcript.found_the_lock_held() {
                BackendFailure::Busy
            } else {
                transcript.failure(progress);
                BackendFailure::Stale(vec![Component::Proposal])
            });
        }
        // From here on no failure may say that nothing has changed. Only a look can.
        if completion.succeeded && plan.change == ChangeRequest::Repair {
            let reasons = self.restore_reasons(actions, progress)?;
            completion.failed_steps.extend(reasons);
            completion.failed_steps.extend(self.missing_files(actions)?);
        }
        if transcript.has_ended() {
            Ok(completion)
        } else {
            Err(transcript.failure(progress))
        }
    }

    /// pacman's own log.
    pub(crate) fn log(&self) -> Result<String, BackendFailure> {
        let file = self.programs.configuration(&["LogFile"], &mut |_| {})?;
        let log = fs::read(file.trim_end_matches('\n')).map_err(failed)?;
        Ok(String::from_utf8_lossy(&log).into_owned())
    }

    /// Looks for the end of the transaction that a command line with this operation started.
    /// pacman runs its last hooks after it has logged that, and logs only their start.
    pub(crate) fn logged_ending(&self, operation_id: &str) -> Result<Ending, BackendFailure> {
        let log = self.log()?;
        let mark = mark(operation_id);
        let starts = |line: &&str| line.contains(" [PACMAN] Running '");
        // Without that command line, Scud ended before it could start pacman.
        let lines = log
            .lines()
            .skip_while(|line| !(starts(line) && line.contains(&mark)))
            .skip(1)
            .take_while(|line| !starts(line));
        let mut ending = Ending::Missing;
        for line in lines {
            let hook = line.split_once(" [ALPM] running '");
            if line.ends_with(" [ALPM] transaction started") {
                ending = Ending::Started;
            } else if line.ends_with(" [ALPM] transaction completed") {
                ending = Ending::Logged { hooks: Vec::new() };
            } else if let Some(hook) = hook.and_then(|(_, hook)| hook.strip_suffix("'...")) {
                match &mut ending {
                    Ending::Logged { hooks } => hooks.push(hook.to_owned()),
                    Ending::Missing => ending = Ending::Prepared,
                    _ => {}
                }
            }
        }
        Ok(ending)
    }

    /// Compares the prepared transaction and everything it depends on with the plan.
    fn still_planned(
        &self,
        plan: &Plan,
        database: &Path,
        text: &str,
        progress: Progress,
    ) -> Result<(), BackendFailure> {
        // Only with the lock is the answer still the same when pacman acts on it.
        if !database.join("db.lck").exists() {
            return Err(unknown("unlocked-transaction"));
        }
        // By now pacman has the fetched lists of an update as its own.
        let native = database.join("sync");
        let lists = (plan.change != ChangeRequest::Remove).then_some(&*native);
        self.settled(database, &plan.proposal.inputs, lists, progress)?;
        let mut now = dialogue::listed(text).ok_or_else(malformed)?;
        for package in &mut now {
            // A plain removal has no mark, because it has nothing else.
            package.removal |= plan.change == ChangeRequest::Remove;
        }
        let mut planned: Vec<_> = plan
            .proposal
            .actions
            .iter()
            .filter_map(|action| {
                let removal = action.effect == Effect::Remove;
                let version = if removal {
                    &action.before_version_raw
                } else {
                    &action.after_version_raw
                };
                Some(Listed {
                    name: action.name.clone(),
                    version: version.clone()?,
                    removal,
                })
            })
            .collect();
        now.sort();
        planned.sort();
        if now == planned {
            Ok(())
        } else {
            Err(BackendFailure::Stale(vec![Component::Proposal]))
        }
    }

    /// A proposal without any answer yet.
    pub(crate) fn proposal(
        &self,
        installed: &[InstalledPackage],
        lists: Option<&Path>,
        progress: Progress,
    ) -> Result<Proposal, BackendFailure> {
        Ok(Proposal {
            inputs: self.inputs(installed, lists, progress)?,
            nothing_to_do: false,
            actions: Vec::new(),
            trust: Vec::new(),
            blockers: Vec::new(),
            requires_root: true,
            impact: Impact::default(),
            leftovers: None,
            synchronizes: false,
            remarks: Vec::new(),
            indexes: match lists {
                Some(lists) => self.described(lists, progress)?,
                None => Vec::new(),
            },
        })
    }

    fn inputs(
        &self,
        installed: &[InstalledPackage],
        lists: Option<&Path>,
        progress: Progress,
    ) -> Result<Inputs, BackendFailure> {
        let configuration = self.programs.configuration(&[], progress)?;
        let package_lists = match lists {
            Some(lists) => self.package_lists(lists, progress)?,
            None => BTreeMap::new(),
        };
        Ok(Inputs {
            authority: BTreeMap::from([
                ("pacman".to_owned(), self.programs.version()?),
                (
                    "configurationSha256".to_owned(),
                    Digest::of(configuration).into(),
                ),
            ]),
            installed: Digest::of_inventory(installed),
            package_lists,
        })
    }

    /// The digest of each repository's list in a directory.
    fn package_lists(
        &self,
        directory: &Path,
        progress: Progress,
    ) -> Result<BTreeMap<String, Digest>, BackendFailure> {
        let names = self.programs.configuration(&["--repo-list"], progress)?;
        let mut lists = BTreeMap::new();
        for name in names.lines() {
            match Digest::of_file(&directory.join(format!("{name}.db"))) {
                Ok(digest) => {
                    lists.insert(name.to_owned(), digest);
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(failed(error)),
            }
        }
        Ok(lists)
    }

    /// Fails when anything that `before` names is not the same now.
    pub(crate) fn settled(
        &self,
        database: &Path,
        before: &Inputs,
        lists: Option<&Path>,
        progress: Progress,
    ) -> Result<(), BackendFailure> {
        let installed = self.installed_packages(database, progress)?;
        let now = self.inputs(&installed, lists, progress)?;
        let changed: Vec<_> = [
            (Component::Authority, now.authority != before.authority),
            (Component::Installed, now.installed != before.installed),
            (
                Component::PackageLists,
                now.package_lists != before.package_lists,
            ),
        ]
        .into_iter()
        .filter_map(|(component, changed)| changed.then_some(component))
        .collect();
        if changed.is_empty() {
            Ok(())
        } else {
            Err(BackendFailure::Stale(changed))
        }
    }

    /// Lets pacman prepare the real transaction with a [`view`] of the databases, and hangs up
    /// when it asks whether to go on. `checkupdates` works the same way.
    pub(crate) fn rehearse(
        &self,
        view: &Path,
        arguments: &[String],
        progress: Progress,
    ) -> Result<Rehearsal, BackendFailure> {
        let mut command = if rustix::process::geteuid().is_root() {
            self.programs.command("pacman")
        } else {
            // pacman insists on root to prepare a transaction. In a user namespace it believes to
            // be root and still has only the rights of the caller.
            let mut command = self.programs.command("unshare");
            command
                .args(["--map-root-user", "--"])
                .arg(self.programs.directory.join("pacman"));
            command
        };
        command.arg("--config").arg(&self.programs.config);
        command.arg("--dbpath").arg(view);
        command.arg("--logfile").arg(view.join("log"));
        command.args(["--color", "never"]).args(arguments);
        self.keep_list_format(&mut command, progress)?;

        let (mut listed, mut unexpected) = (None, None);
        let (mut replaced, mut protected) = (Vec::new(), None);
        let transcript = dialogue::hold(&mut command, view, |text, question| {
            let conflict = dialogue::conflict(question);
            if PROCEED.contains(&question) {
                listed = Some(dialogue::listed(text));
            } else if let Some((new, gone)) = conflict.or_else(|| dialogue::replacement(question)) {
                replaced.push(Replaced {
                    gone: gone.to_owned(),
                    successor: new.to_owned(),
                    declared: conflict.is_none(),
                });
                return Reply::Yes;
            } else if question.starts_with(":: HoldPkg was found in target list.") {
                protected = Some("pacman.conf protects this package with HoldPkg".to_owned());
            } else if let Some(name) = question
                .strip_prefix(":: ")
                .and_then(|text| text.split_once(" is in IgnorePkg/IgnoreGroup."))
            {
                protected = Some(format!(
                    "pacman.conf keeps {} as it is with IgnorePkg",
                    name.0
                ));
            } else if question.starts_with(":: Do you want to skip the above package") {
                return Reply::No;
            } else if !question.starts_with("Enter a number") {
                unexpected = Some(question.to_owned());
            }
            Reply::Stop
        })?;
        if let Some(question) = unexpected {
            progress(&format!("pacman asked something unexpected: {question}"));
            return Err(unknown("unexpected-question"));
        }
        let listed = match listed {
            Some(None) => return Err(malformed()),
            Some(packages) => packages,
            None => None,
        };
        Ok(Rehearsal {
            transcript,
            listed,
            replaced,
            protected,
        })
    }

    /// The exact files that pacman selects, in the order in which it installs them.
    fn artifacts(
        &self,
        view: &Path,
        selection: &[&str],
        progress: Progress,
    ) -> Result<Vec<Found>, BackendFailure> {
        let mut arguments: Vec<&OsStr> = vec![
            "--dbpath".as_ref(),
            view.as_ref(),
            "--print-format".as_ref(),
            "%r\t%n\t%v\t%a\t%f\t%h\t%s".as_ref(),
        ];
        arguments.extend(selection.iter().map(OsStr::new));
        let text = self.programs.pacman(arguments)?.complete(progress)?;
        text.lines()
            .map(|line| {
                let fields: Vec<_> = line.split('\t').collect();
                let [repository, name, version, arch, file_name, sha256, size] = fields[..] else {
                    return Err(malformed());
                };
                let complete = [repository, name, version, arch, file_name]
                    .iter()
                    .all(|field| !field.is_empty() && !field.contains('/'));
                if !complete {
                    return Err(malformed());
                }
                Ok(Found {
                    repository: repository.to_owned(),
                    name: name.to_owned(),
                    version: version.to_owned(),
                    arch: arch.to_owned(),
                    file_name: file_name.to_owned(),
                    sha256: sha256.to_owned().try_into().map_err(|_| malformed())?,
                    download: size.parse().map_err(|_| malformed())?,
                })
            })
            .collect()
    }

    fn trust(&self, repository: &str, progress: Progress) -> Result<SourceTrust, BackendFailure> {
        let own = self
            .programs
            .configuration(&["--repo", repository, "SigLevel"], progress)?;
        // Without its own level a repository has the general one.
        let level = if own.trim().is_empty() {
            self.programs.configuration(&["SigLevel"], progress)?
        } else {
            own
        };
        let checks: Vec<_> = level.lines().map(str::to_owned).collect();
        let has = |name: &str| checks.iter().any(|check| check == name);
        Ok(SourceTrust {
            repository: repository.to_owned(),
            signature_required: has("PackageRequired") && has("PackageTrustedOnly"),
            release_signed: false,
            checks,
        })
    }

    /// Arch supports an installation only on a system that is as new as its package lists.
    fn partial_upgrade(
        &self,
        actions: &[Action],
        progress: Progress,
    ) -> Result<Option<Blocker>, BackendFailure> {
        // Exits with 1 when nothing is outdated, like a search without a match.
        let text = self.programs.pacman(["-Qu"])?.matches(progress)?;
        let outdated: Vec<_> = text
            .lines()
            .filter(|line| !line.ends_with(" [ignored]"))
            .filter_map(|line| line.split(' ').next())
            .collect();
        let isolated = actions
            .iter()
            .find(|action| matches!(action.effect, Effect::Upgrade | Effect::Downgrade));
        let reason = match (outdated.as_slice(), isolated) {
            ([], None) => return Ok(None),
            ([], Some(action)) => format!("this would {} {} alone", action.effect, action.name),
            ([name], _) => format!("{name} is older than the package lists"),
            ([name, others @ ..], _) => format!(
                "{name} and {} other packages are older than the package lists",
                others.len()
            ),
        };
        Ok(Some(blocker(
            BlockerCode::PartialUpgrade,
            format!(
                "{reason}. Arch does not support partial upgrades: update the whole system with \
                 `scud sources refresh` and `scud update`, then ask for a new plan"
            ),
        )))
    }

    /// What a recursive removal would take in addition.
    fn unneeded_after(&self, name: &str) -> Result<Option<Vec<String>>, BackendFailure> {
        let reply = self
            .programs
            .pacman(["-Rsp", "--print-format", "%n", "--", name])?;
        // For example because one of them is protected. Then nothing is suggested.
        let Ok(text) = reply.complete(&mut |_| {}) else {
            return Ok(None);
        };
        Ok(Some(
            text.lines()
                .filter(|other| *other != name)
                .map(str::to_owned)
                .collect(),
        ))
    }

    /// The configuration files of a package that differ from the packaged ones. pacman keeps them
    /// as `.pacsave`.
    fn changed_configuration(&self, name: &str) -> Result<Option<Vec<String>>, BackendFailure> {
        let reply = self.programs.pacman(["-Qii", "--", name])?;
        let Ok(text) = reply.complete(&mut |_| {}) else {
            return Ok(None);
        };
        let mut files = Vec::new();
        let mut listing = false;
        for line in text.lines() {
            let entries = match line.split_once(" : ") {
                Some((label, first)) if !line.starts_with(' ') => {
                    listing = label.trim_end() == "Backup Files";
                    first
                }
                _ => line,
            };
            if !listing {
                continue;
            }
            for entry in entries.split("  ").map(str::trim) {
                if entry.ends_with(" [unreadable]") {
                    return Ok(None);
                }
                files.extend(entry.strip_suffix(" [modified]").map(str::to_owned));
            }
        }
        Ok(Some(files))
    }

    /// With `VerbosePkgLists` pacman prints a table, except where the terminal is too narrow.
    fn keep_list_format(
        &self,
        command: &mut Command,
        progress: Progress,
    ) -> Result<(), BackendFailure> {
        let verbose = self
            .programs
            .configuration(&["VerbosePkgLists"], progress)?;
        if !verbose.trim().is_empty() {
            command.env("COLUMNS", "1");
        }
        Ok(())
    }
}

impl Rehearsal {
    fn blockers(&self, progress: Progress) -> Result<Vec<Blocker>, BackendFailure> {
        if let Some(message) = &self.protected {
            return Ok(vec![blocker(BlockerCode::Protected, message)]);
        }
        let reasons = self.transcript.unprepared();
        let blockers: Option<Vec<_>> = reasons
            .iter()
            .map(|reason| {
                let code = if reason.starts_with("unable to satisfy dependency ") {
                    BlockerCode::UnsatisfiedDependency
                } else if reason.contains(" breaks dependency ") {
                    BlockerCode::RequiredBy
                } else if reason.contains(" are in conflict") {
                    BlockerCode::Conflict
                } else {
                    return None;
                };
                Some(blocker(code, *reason))
            })
            .collect();
        match blockers {
            Some(blockers) if !blockers.is_empty() => Ok(blockers),
            _ => Err(self.transcript.failure(progress)),
        }
    }
}

struct Found {
    repository: String,
    name: String,
    version: String,
    arch: String,
    file_name: String,
    sha256: Digest,
    /// What is still to be downloaded.
    download: u64,
}

impl Found {
    fn identity(&self) -> (&str, &str) {
        (&self.name, &self.version)
    }

    /// Whether pacman means this package by `name` or `name-version`.
    fn is_called(&self, text: &str) -> bool {
        text == self.name || text == format!("{}-{}", self.name, self.version)
    }
}

fn removal(package: &InstalledPackage, cause: ActionCause) -> Action {
    Action {
        effect: Effect::Remove,
        cause,
        name: package.name.clone(),
        arch: package.arch.clone(),
        before_version_raw: Some(package.version_raw.clone()),
        after_version_raw: None,
        reason: package.reason,
        artifact: None,
    }
}

/// pacman's own sum, with a sign. It leaves the net size out when nothing is removed.
fn size_change(text: &str) -> Option<String> {
    let line = |label: &str| {
        let found = text.lines().find_map(|line| line.strip_prefix(label))?;
        Some(found.trim().to_owned()).filter(|size| !size.is_empty())
    };
    let signed = |size: String| {
        if size.starts_with('-') {
            size
        } else {
            format!("+{size}")
        }
    };
    line("Net Upgrade Size:")
        .or_else(|| line("Total Installed Size:"))
        .map(signed)
        .or_else(|| Some(format!("-{}", line("Total Removed Size:")?)))
}

/// A database directory with the installed packages and these lists. pacman's lock and log for it
/// are apart from the real ones.
pub(crate) fn view(database: &Path, lists: &Path) -> Result<TempDir, BackendFailure> {
    let directory = private_directory(TEMPORARY_PREFIX)?;
    symlink(database.join("local"), directory.path().join("local")).map_err(failed)?;
    symlink(lists, directory.path().join("sync")).map_err(failed)?;
    Ok(directory)
}

fn private_directory(prefix: &str) -> Result<TempDir, BackendFailure> {
    tempfile::Builder::new()
        .prefix(prefix)
        .tempdir()
        .map_err(failed)
}
