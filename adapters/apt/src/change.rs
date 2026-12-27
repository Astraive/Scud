//! Plans a change with APT's solver, and lets APT carry it out.

use std::collections::{BTreeMap, BTreeSet};

use scud_core::{
    Action, ActionCause, Artifact, AuthorizedPlan, BackendFailure, Blocker, BlockerCode,
    ChangeRequest, Completion, Component, Digest, Effect, Ending, Evidence, Impact, Inputs,
    InstallReason, InstalledPackage, Leftovers, PackageChange, Plan, Proposal, SignatureVerdict,
    TargetIdentity,
};
use scud_runtime::Finished;

use crate::{
    AptBackend,
    index::Index,
    query::Record,
    repair,
    root::{Progress, Root, has_ended, installed, malformed, unknown},
    solve::{OPTIONS, Selected, Simulation},
};

type Result<T> = std::result::Result<T, BackendFailure>;

/// Prints the versions and the digest of the whole effective configuration.
const AUTHORITY: &str = "dpkg-query --show --showformat '${Version}\\n' apt dpkg &&
    text=$(apt-config dump) && printf '%s\\n' \"$text\" | sha256sum | cut -d ' ' -f 1";

/// Prints the size and name of every downloaded package. Debian's image has no place for them yet.
const CACHED: &str = r#"eval "$(apt-config shell cache Dir::Cache::archives/d)"
    cd "$cache" 2> /dev/null || exit 0; find . -maxdepth 1 -name '*.deb' -printf '%s %f\n'"#;

/// Prints the digest of each downloaded file.
const DOWNLOADED: &str = r#"eval "$(apt-config shell cache Dir::Cache::archives/d)"
    cd "$cache" && for file; do sha256sum < "$file" | cut -d ' ' -f 1; done"#;

/// APT runs this while it holds dpkg's lock, right before it starts dpkg, and gives it everything
/// that dpkg is going to do. If that is not exactly the plan, or a file has another content, the
/// script fails and APT stops without a change. It has to stay one line, because APT's log
/// contains it. The first word also names it in the option that asks for the third version of
/// this protocol.
const GUARD: &str = r#"sed '1,/^$/d' | while read -r name old oldarch x x new newarch x what; do case $what in '**CONFIGURE**') ;; '**REMOVE**') echo "$name $old $oldarch - - - -" ;; *) echo "$name $old $oldarch $new $newarch ${what##*/} $(sha256sum < "$what" | cut -d ' ' -f 1)" ;; esac; done | LC_ALL=C sort | sha256sum | grep -q "^@PLAN@ " || { echo scud-refuses-another-plan >&2; exit 1; }"#;
const REFUSED: &str = "scud-refuses-another-plan";

/// Prints the name of each package, given with two versions, whose first version is the newer one.
const NEWER: &str = r#"while test $# -gt 0; do
    dpkg --compare-versions "$2" gt "$3" && echo "$1"
    shift 3
done"#;

/// How an operation gets into APT's log.
fn mark(operation_id: &str) -> String {
    format!("Scud::Operation={operation_id}")
}

fn blocker(code: BlockerCode, message: impl Into<String>) -> Blocker {
    Blocker {
        code,
        message: message.into(),
    }
}

/// What to ask APT for, from a plan that it has answered.
fn request(plan: &Plan, installed: &[InstalledPackage]) -> Result<Vec<String>> {
    if plan.change == ChangeRequest::Update {
        return Ok(UPGRADE.map(str::to_owned).into());
    }
    if plan.change == ChangeRequest::Repair {
        return Ok(repair::request(&plan.proposal.actions, installed));
    }
    let mut actions = plan.proposal.actions.iter();
    let requested = actions
        .find(|action| action.cause == ActionCause::Requested)
        .ok_or_else(|| unknown("no-requested-package"))?;
    Ok(match &requested.after_version_raw {
        Some(version) => install(&requested.name, version),
        None => vec!["remove".to_owned(), requested.name.clone()],
    })
}

/// It never removes a package, and never downgrades one.
const UPGRADE: [&str; 2] = ["upgrade", "--with-new-pkgs"];

fn install(name: &str, version: &str) -> Vec<String> {
    // The version is part of the request, so APT cannot take another candidate.
    vec!["install".to_owned(), format!("{name}={version}")]
}

/// The name that APT gives to a downloaded package.
fn file_name(package: &Selected) -> String {
    let version = package.after.replace(':', "%3a");
    format!("{}_{version}_{}.deb", package.name, package.arch)
}

impl AptBackend<'_> {
    pub(crate) fn propose(
        &self,
        root: &Root,
        change: &PackageChange,
        progress: Progress,
    ) -> Result<Proposal> {
        let before = root.fingerprint(progress)?;
        let installed = root.inventory(progress)?;
        let takes_packages = !matches!(change, PackageChange::Remove(_));
        let (index, problems) = match takes_packages {
            true => self.index(root, progress)?,
            false => (Index::default(), Vec::new()),
        };
        let text = root.script(AUTHORITY, &[], progress)?;
        let [apt, dpkg, configuration] = text.lines().collect::<Vec<_>>()[..] else {
            return Err(malformed());
        };
        let mut proposal = Proposal {
            inputs: Inputs {
                authority: [
                    ("apt", apt),
                    ("dpkg", dpkg),
                    ("configuration", configuration),
                    ("root", &root.record.root),
                ]
                .map(|(name, value)| (name.to_owned(), value.to_owned()))
                .into(),
                installed: Digest::of_inventory(&installed),
                package_lists: index.digests(),
            },
            nothing_to_do: false,
            actions: Vec::new(),
            trust: Vec::new(),
            blockers: Vec::new(),
            // The user is root in the environment.
            requires_root: false,
            impact: Impact::default(),
            leftovers: None,
            synchronizes: false,
            remarks: Vec::new(),
            left_open: Vec::new(),
            indexes: index.described(&root.record.distribution),
        };
        let is_repair = matches!(change, PackageChange::Repair(_));
        if !root.state.is_usable() && !is_repair {
            proposal.blockers.push(blocker(
                BlockerCode::Incomplete,
                "an earlier change of this environment was not finished; run `scud reconcile` and \
                 then `scud repair`",
            ));
        }
        let incomplete = installed.iter().filter(|one| one.incomplete.is_some());
        let incomplete = incomplete.filter(|_| !is_repair);
        proposal.blockers.extend(incomplete.map(|package| {
            let message = format!("{package}; `scud repair` shows what would finish it");
            blocker(BlockerCode::Incomplete, message)
        }));
        let unapproved = problems.into_iter();
        proposal
            .blockers
            .extend(unapproved.map(|problem| blocker(BlockerCode::UnapprovedSource, problem)));
        let missing = index.missing.iter().map(|suite| {
            format!("there is no package list of `{suite}`; `scud sources refresh` gets it")
        });
        let lists: Vec<_> = index
            .problems
            .iter()
            .cloned()
            .chain(missing)
            .map(|problem| blocker(BlockerCode::PackageLists, problem))
            .collect();
        if !is_repair {
            proposal.blockers.extend(lists.iter().cloned());
        }
        if proposal.blockers.is_empty() {
            match change {
                PackageChange::Install(wanted) => {
                    let request = install(&wanted.name, &wanted.version_raw);
                    let request: Vec<_> = request.iter().map(String::as_str).collect();
                    let cause = |name: &str| match name == wanted.name {
                        true => ActionCause::Requested,
                        false => ActionCause::Dependency,
                    };
                    let simulation = root.simulate(&request, progress)?;
                    if simulation.is_empty()
                        && installed.iter().any(|package| {
                            package.name == wanted.name
                                && package.reason == InstallReason::Dependency
                        })
                    {
                        progress(&format!(
                            "{0} is installed as a dependency and stays one. `apt-mark manual {0}` \
                             marks it as wanted.",
                            wanted.name
                        ));
                    }
                    additions(
                        root,
                        &mut proposal,
                        simulation,
                        &installed,
                        &index,
                        cause,
                        progress,
                    )?;
                }
                PackageChange::Update => {
                    let simulation = root.simulate(&UPGRADE, progress)?;
                    if !simulation.kept_back.is_empty() {
                        proposal.remarks.push(format!(
                            "not updated, because they are on hold, are given out in steps or would \
                             remove something: {}",
                            simulation.kept_back.join(", ")
                        ));
                    }
                    let cause = |_: &str| ActionCause::Update;
                    additions(
                        root,
                        &mut proposal,
                        simulation,
                        &installed,
                        &index,
                        cause,
                        progress,
                    )?;
                }
                PackageChange::Repair(open) => {
                    let list = repair::Lists {
                        index: &index,
                        problems: lists,
                    };
                    repair::plan(root, &mut proposal, open, &installed, list, progress)?;
                }
                PackageChange::Remove(name) => {
                    removal(root, &mut proposal, name.as_str(), &installed, progress)?;
                }
            }
        }
        // Everything has to be about one state.
        if root.fingerprint(progress)? != before {
            return Err(BackendFailure::Busy);
        }
        Ok(proposal)
    }

    /// Lets APT download the planned files and check them against its lists, and measures them.
    pub(crate) fn stage(
        &self,
        root: &Root,
        plan: &Plan,
        progress: Progress,
    ) -> Result<Vec<Evidence>> {
        let is_repair = plan.change == ChangeRequest::Repair;
        let before = match is_repair {
            true => installed(root, progress)?,
            false => Vec::new(),
        };
        let request = request(plan, &before)?;
        progress("Downloading the packages");
        let stuck = plan.proposal.actions.iter();
        let stuck = stuck.filter(|action| repair::is_stuck(action, &before));
        let stuck: Vec<_> = stuck.filter_map(repair::versioned).collect();
        let stuck = stuck.join(" ");
        let first: &[&str] = match is_repair {
            true => &["/usr/bin/sh", "-c", repair::FETCHED, "sh", &stuck],
            false => &[],
        };
        let words = [
            "/usr/bin/apt-get",
            "-y",
            "--download-only",
            "--allow-downgrades",
        ]
        .into_iter();
        let words = first.iter().copied().chain(words);
        let words = words
            .chain(OPTIONS)
            .chain(request.iter().map(String::as_str));
        let done = root.execute(words, progress)?;
        let artifacts: Vec<_> = plan
            .proposal
            .actions
            .iter()
            .filter_map(|action| action.artifact.as_ref())
            .collect();
        let names: Vec<_> = artifacts.iter().map(|one| one.file_name.as_str()).collect();
        if done.code != 0 {
            let failure = refusal(&done, progress);
            if failure != BackendFailure::Unavailable {
                return Err(failure);
            }
            let cached = root.script(CACHED, &[], progress)?;
            let cached = cached.lines().filter_map(|line| line.split_once(' '));
            let cached: BTreeSet<_> = cached.map(|(_, name)| name).collect();
            let missing = names.iter().filter(|name| !cached.contains(*name));
            return Err(BackendFailure::NotFetched(
                missing.map(|name| (*name).to_owned()).collect(),
            ));
        }
        let digests = root.script(DOWNLOADED, &names, progress)?;
        if digests.lines().count() != names.len() {
            return Err(BackendFailure::VerificationFailed);
        }
        artifacts
            .iter()
            .zip(digests.lines())
            .map(|(artifact, digest)| {
                let mut trust = plan.proposal.trust.iter();
                let signed =
                    trust.any(|one| one.repository == artifact.repository && one.release_signed);
                Ok(Evidence {
                    file_name: artifact.file_name.clone(),
                    sha256: digest.to_owned().try_into().map_err(|_| malformed())?,
                    signature: match signed {
                        true => SignatureVerdict::TrustedRelease,
                        false => SignatureVerdict::Missing,
                    },
                })
            })
            .collect()
    }

    /// Lets APT make the change, unless it is about to do anything else than the plan says.
    pub(crate) fn commit(
        &self,
        target: &TargetIdentity,
        authorized: &AuthorizedPlan,
        operation_id: &str,
        progress: Progress,
    ) -> Result<Completion> {
        let plan = authorized.plan();
        let run = |root: &scud_runtime::Root, before: &[InstalledPackage], progress: Progress| {
            let request = request(plan, before)?;
            let guard = GUARD.replace("@PLAN@", Digest::of(expected(plan, before)?).as_str());
            let (mark, guard) = (
                mark(operation_id),
                format!("DPkg::Pre-Install-Pkgs::={guard}"),
            );
            let own = [
                "/usr/bin/apt-get",
                "-o",
                &mark,
                "-y",
                // The files were downloaded and measured before.
                "--no-download",
                "--allow-downgrades",
                // Keep a changed configuration file and put the new one beside it.
                "-o",
                "Dpkg::Options::=--force-confdef",
                "-o",
                "Dpkg::Options::=--force-confold",
                "-o",
                "DPkg::Tools::Options::sed::Version=3",
                "-o",
                &guard,
                // Scud reads this log, wherever the root's own configuration would put it.
                "-o",
                "Dir::Log=/var/log/apt",
                "-o",
                "Dir::Log::History=history.log",
            ];
            let actions = &plan.proposal.actions;
            let marks = repair::dependencies(actions);
            let stuck = actions.iter();
            let stuck = stuck.filter(|action| repair::is_stuck(action, before));
            let stuck: String = stuck
                .filter_map(|action| action.artifact.as_ref())
                .map(|file| format!("{}  {}\n", file.sha256, file.file_name))
                .collect();
            let script = repair::FINISHED;
            let first: &[&str] = match plan.change {
                ChangeRequest::Repair => &["/usr/bin/sh", "-c", script, "sh", &stuck, &marks],
                _ => &[],
            };
            let words = first.iter().copied().chain(own).chain(OPTIONS);
            root.execute(words.chain(request.iter().map(String::as_str)), progress)
        };
        let changed = self
            .roots
            .change(target, plan, progress, installed, has_ended, run)?;
        let (root, done) = (Root(changed.root), changed.done);
        // A script of a package can print anything. But APT opens an entry in its log right before
        // it starts dpkg, so without one no script has run.
        if done.code != 0
            && changed.after == changed.before
            && entry(&root.log(progress)?, operation_id).is_none()
        {
            if done.stderr.contains(REFUSED) {
                return Err(BackendFailure::Stale(vec![Component::Proposal]));
            }
            if is_busy(&done) {
                return Err(BackendFailure::Busy);
            }
        }
        Ok(Completion {
            succeeded: done.code == 0,
            messages: messages(&done),
            // dpkg reports a script that failed as an error of the whole run.
            failed_steps: Vec::new(),
            new_configuration: new_configuration(&done.stdout),
        })
    }

    pub(crate) fn logged_ending(
        &self,
        root: &Root,
        operation_id: &str,
        progress: Progress,
    ) -> Result<Ending> {
        let log = root.log(progress)?;
        let ending = ending(&log, operation_id);
        if ending != Ending::Started || !has_ended(root, progress)? {
            return Ok(ending);
        }
        // APT opens its entry before it starts dpkg, and dpkg writes down that it begins with a
        // package before it runs a script or changes a file. After a script that failed it puts the
        // package back and calls it complete, so the packages alone do not show that it began.
        let own = root.script(DPKG_LOG, &[], progress)?;
        Ok(match entry(&log, operation_id).and_then(started_at) {
            Some(since) if !has_begun(&own, &since) => Ending::Missing,
            _ => ending,
        })
    }
}

/// What APT's log says about one operation.
fn entry<'l>(log: &'l str, operation_id: &str) -> Option<&'l str> {
    let mark = mark(operation_id);
    log.split("\n\n").find(|entry| {
        let mut words = entry.split_whitespace();
        words.any(|word| word == mark)
    })
}

/// The time in an entry of APT, as dpkg writes it.
fn started_at(entry: &str) -> Option<String> {
    let mut lines = entry.lines();
    let time = lines.find_map(|line| line.strip_prefix("Start-Date: "))?;
    Some(time.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// The end of dpkg's own log, or a word if its configuration has none.
const DPKG_LOG: &str = "grep -qsx 'log /var/log/dpkg.log' /etc/dpkg/dpkg.cfg || echo unlogged
    tail -n 20000 /var/log/dpkg.log 2> /dev/null; true";

/// Whether dpkg has begun with a package at this time or later. Both programs write down the local
/// time of the root.
fn has_begun(log: &str, since: &str) -> bool {
    const STEPS: [&str; 7] = [
        "install",
        "upgrade",
        "configure",
        "trigproc",
        "remove",
        "purge",
        "disappear",
    ];
    log.lines().any(|line| {
        let mut words = line.split(' ');
        match (words.next(), words.next(), words.next()) {
            (Some("unlogged"), None, None) => true,
            (Some(day), Some(time), Some(step)) => {
                STEPS.contains(&step) && *format!("{day} {time}") >= *since
            }
            _ => false,
        }
    })
}

/// APT begins an entry right before it starts dpkg. It writes the end only after dpkg has run every
/// script and trigger, and an error before it.
fn ending(log: &str, operation_id: &str) -> Ending {
    let Some(entry) = entry(log, operation_id) else {
        return Ending::Missing;
    };
    let has = |start: &str| entry.lines().any(|line| line.starts_with(start));
    match has("End-Date:") && !has("Error:") {
        true => Ending::Ended,
        false => Ending::Started,
    }
}

impl Simulation {
    fn is_empty(&self) -> bool {
        self.refusal.is_none() && self.selected.is_empty() && self.removed.is_empty()
    }
}

/// Fills in what APT would add and what has to go for it.
pub(crate) fn additions(
    root: &Root,
    proposal: &mut Proposal,
    simulation: Simulation,
    installed: &[InstalledPackage],
    index: &Index,
    cause: impl Fn(&str) -> ActionCause,
    progress: Progress,
) -> Result<()> {
    if simulation.is_empty() {
        proposal.nothing_to_do = true;
        return Ok(());
    }
    proposal.blockers = simulation.blockers(&root.holds(progress)?);
    let wanted: Vec<_> = simulation
        .selected
        .iter()
        .map(|package| format!("{}={}", package.name, package.after))
        .collect();
    let records = root.records(&wanted, progress)?;
    let cached = root.script(CACHED, &[], progress)?;
    let cached: BTreeSet<_> = cached.lines().collect();
    let known: BTreeMap<_, _> = installed
        .iter()
        .map(|package| (package.name.as_str(), package))
        .collect();
    let downgrades = root.downgrades(&simulation.selected, progress)?;
    let mut download = 0;
    for package in &simulation.selected {
        let same = |record: &&Record| {
            record.get("Package") == Some(&package.name)
                && record.get("Version") == Some(&package.after)
                && record.get("Architecture") == Some(&package.arch)
        };
        let record = records.iter().find(same).ok_or_else(malformed)?;
        let before = known.get(package.name.as_str());
        if before.map(|before| &before.version_raw) != package.before.as_ref() {
            return Err(unknown("inconsistent-transaction"));
        }
        // APT found the package in a list whose release Scud did not check.
        let release = index
            .release(&package.origin)
            .ok_or_else(|| unknown("unchecked-release"))?;
        let file_name = file_name(package);
        let size: u64 = record.required("Size")?.parse().map_err(|_| malformed())?;
        if cached.contains(format!("{size} {file_name}").as_str()) {
            proposal.impact.cached.push(package.name.clone());
        } else {
            download += size;
        }
        let cause = cause(&package.name);
        proposal.actions.push(Action {
            effect: match &package.before {
                None => Effect::Install,
                Some(before) if *before == package.after => Effect::Reinstall,
                Some(_) if downgrades.contains(package.name.as_str()) => Effect::Downgrade,
                Some(_) => Effect::Upgrade,
            },
            reason: match before {
                _ if cause == ActionCause::Requested => InstallReason::Explicit,
                Some(before) => before.reason,
                None => InstallReason::Dependency,
            },
            cause,
            name: package.name.clone(),
            arch: package.arch.clone(),
            before_version_raw: package.before.clone(),
            after_version_raw: Some(package.after.clone()),
            artifact: Some(Artifact {
                source_id: root.record.distribution.clone(),
                repository: release.suite.clone(),
                file_name,
                sha256: record
                    .required("SHA256")?
                    .to_owned()
                    .try_into()
                    .map_err(|_| malformed())?,
            }),
        });
    }
    for (name, version) in &simulation.removed {
        let before = known
            .get(name.as_str())
            .filter(|before| before.version_raw == *version)
            .ok_or_else(|| unknown("inconsistent-transaction"))?;
        // APT does not say which of the new packages it is.
        let message = format!("{name} would have to go; remove it first if that is what you want");
        proposal
            .blockers
            .push(blocker(BlockerCode::Conflict, message));
        proposal.actions.push(gone(before, ActionCause::Dependency));
    }
    let artifacts = proposal.actions.iter();
    let suites: BTreeSet<_> = artifacts
        .filter_map(|action| Some(action.artifact.as_ref()?.repository.clone()))
        .collect();
    proposal
        .trust
        .extend(suites.iter().filter_map(|suite| index.trust(suite)));
    proposal.impact.download_bytes = Some(download);
    Ok(())
}

fn removal(
    root: &Root,
    proposal: &mut Proposal,
    name: &str,
    installed: &[InstalledPackage],
    progress: Progress,
) -> Result<()> {
    let Some(package) = installed.iter().find(|package| package.name == name) else {
        proposal.nothing_to_do = true;
        return Ok(());
    };
    // dpkg would let nobody start it again, or refuse only after the approval.
    let essential = ["${Essential}", "${Protected}"].join("");
    let query = [
        "/usr/bin/dpkg-query",
        "--show",
        "--showformat",
        &essential,
        name,
    ];
    if root.execute(query, progress)?.stdout.contains("yes") {
        let message = format!("{name} is essential for the environment");
        proposal
            .blockers
            .push(blocker(BlockerCode::Protected, message));
        return Ok(());
    }
    let simulation = root.simulate(&["remove", name], progress)?;
    if let Some(unmet) = &simulation.refusal {
        let mut others: Vec<_> = unmet.iter().map(|one| one.package.as_str()).collect();
        others.dedup();
        let message = format!("{name} is needed by {}", others.join(", "));
        proposal
            .blockers
            .push(blocker(BlockerCode::RequiredBy, message));
        return Ok(());
    }
    proposal.blockers = simulation.blockers(&[]);
    // It would take a replacement for something that others need.
    if !simulation.selected.is_empty() || !simulation.removed.iter().any(|(one, _)| one == name) {
        return Err(unknown("unexpected-removal"));
    }
    let others = simulation.removed.iter().filter(|(one, _)| one != name);
    let others: Vec<_> = others.map(|(one, _)| one.as_str()).collect();
    if !others.is_empty() {
        let message = format!("{name} is needed by {}", others.join(", "));
        proposal
            .blockers
            .push(blocker(BlockerCode::RequiredBy, message));
        return Ok(());
    }
    proposal.actions = vec![gone(package, ActionCause::Requested)];
    let mut unneeded = |request: &[&str]| -> Result<BTreeSet<String>> {
        let removed = root.simulate(request, progress)?.removed;
        Ok(removed.into_iter().map(|(name, _)| name).collect())
    };
    let already = unneeded(&["autoremove"])?;
    let mut after = unneeded(&["autoremove", name])?;
    after.retain(|one| one != name && !already.contains(one));
    let query = "dpkg-query --show --showformat '${Conffiles}\\n' \"$1\" | sed -n 's/^ \\(.*\\) [0-9a-f]\\{32\\}$/\\1/p'";
    let kept = root.script(query, &[name], progress)?;
    proposal.leftovers = Some(Leftovers {
        unneeded: Some(after.into_iter().collect()),
        kept_configuration: Some(kept.lines().map(str::to_owned).collect()),
    });
    proposal.impact.download_bytes = Some(0);
    Ok(())
}

fn gone(package: &InstalledPackage, cause: ActionCause) -> Action {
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

/// What the guard has to see, in its own words. A package can have another architecture than the
/// one that it replaces, when it changes between `all` and the root's own.
fn expected(plan: &Plan, installed: &[InstalledPackage]) -> Result<String> {
    let actions = plan.proposal.actions.iter();
    let mut lines = actions
        .filter(|action| action.effect != Effect::Configure && !repair::is_stuck(action, installed))
        .map(|action| {
            let mut before = installed.iter().filter(|one| one.name == action.name);
            let (old, old_arch) = before.next().map_or(("-", "-"), |old| {
                (old.version_raw.as_str(), old.arch.as_str())
            });
            Ok(match (&action.after_version_raw, &action.artifact) {
                (Some(new), Some(file)) => format!(
                    "{} {old} {old_arch} {new} {} {} {}\n",
                    action.name, action.arch, file.file_name, file.sha256
                ),
                (None, None) => format!("{} {old} {old_arch} - - - -\n", action.name),
                _ => return Err(unknown("inconsistent-transaction")),
            })
        })
        .collect::<Result<Vec<_>>>()?;
    lines.sort();
    Ok(lines.concat())
}

fn is_busy(done: &Finished) -> bool {
    done.stderr.contains("Could not get lock") || done.stderr.contains("Unable to acquire the dpkg")
}

/// How the system calls a full disk.
const NO_SPACE: &str = "No space left on device";

/// The errors of APT and dpkg, and what anybody else says about a full disk. dpkg gives its reason
/// on the line after the package.
fn messages(done: &Finished) -> Vec<String> {
    let wanted = ["E: ", "W: ", "dpkg: "];
    let mut found: Vec<String> = Vec::new();
    let mut goes_on = false;
    for line in done.stderr.lines() {
        if wanted.iter().any(|start| line.starts_with(start)) {
            found.push(line.to_owned());
            goes_on = line.ends_with(':');
        } else if let Some(last) = found.last_mut().filter(|_| goes_on) {
            last.push_str(&format!(" {}", line.trim()));
            goes_on = false;
        } else if line.contains(NO_SPACE) {
            found.push(line.to_owned());
        }
    }
    let printed = done.stdout.lines().filter(|line| line.contains(NO_SPACE));
    found.extend(printed.map(str::to_owned));
    found
}

/// Why nothing could be downloaded.
fn refusal(done: &Finished, progress: Progress) -> BackendFailure {
    for message in messages(done) {
        progress(&format!("apt: {message}"));
    }
    if is_busy(done) {
        BackendFailure::Busy
    } else if ["Hash Sum mismatch", "unexpected size"]
        .iter()
        .any(|text| done.stderr.contains(text))
    {
        BackendFailure::VerificationFailed
    } else if [NO_SPACE, "You don't have enough free space in"]
        .iter()
        .any(|text| done.stderr.contains(text))
    {
        BackendFailure::NoSpace
    } else if done.stderr.contains("Failed to fetch") {
        BackendFailure::Unavailable
    } else {
        unknown("apt-error")
    }
}

/// dpkg names a changed file and then says that it keeps it. The new one gets another name.
fn new_configuration(output: &str) -> Vec<String> {
    let mut current = None;
    let mut found = Vec::new();
    for line in output.lines() {
        if let Some(rest) = line.strip_prefix("Configuration file '") {
            current = rest.split('\'').next();
        } else if line.contains("==> Keeping old config file") {
            found.extend(current.take().map(|path| format!("{path}.dpkg-dist")));
        }
    }
    found
}

impl Root<'_> {
    /// Replaces the package lists. APT keeps the old one of every list that it cannot verify.
    pub fn refresh(&self, progress: Progress) -> Result<()> {
        let words = [
            "/usr/bin/apt-get",
            "update",
            "-o",
            "APT::Update::Error-Mode=any",
        ];
        let done = self.execute(words.into_iter().chain(OPTIONS), progress)?;
        if done.code == 0 {
            return Ok(());
        }
        let unsigned = [
            "NO_PUBKEY",
            "BADSIG",
            "is not signed",
            "signatures were invalid",
        ];
        let failure = refusal(&done, progress);
        match unsigned.iter().any(|text| done.stderr.contains(text)) {
            true => Err(BackendFailure::VerificationFailed),
            false => Err(failure),
        }
    }

    fn log(&self, progress: Progress) -> Result<String> {
        let read = "cat /var/log/apt/history.log 2> /dev/null; true";
        self.script(read, &[], progress)
    }

    /// The packages whose installed version is newer than the selected one.
    fn downgrades<'s>(
        &self,
        selected: &'s [Selected],
        progress: Progress,
    ) -> Result<BTreeSet<&'s str>> {
        let changed = selected.iter().filter_map(|package| {
            let before = package.before.as_deref()?;
            Some([package.name.as_str(), before, package.after.as_str()])
        });
        let words: Vec<_> = changed.flatten().collect();
        let newer = self.script(NEWER, &words, progress)?;
        let newer: BTreeSet<_> = newer.lines().collect();
        let names = selected.iter().map(|package| package.name.as_str());
        Ok(names.filter(|name| newer.contains(name)).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_clean_end_in_the_log_is_an_end() {
        let entry = |id: &str, rest: &str| {
            format!("\nStart-Date: 1\nCommandline: apt-get -o Scud::Operation={id} -y\n{rest}\n")
        };
        let log = entry("a-1", "Install: jq\nEnd-Date: 2")
            + &entry(
                "a-2",
                "Install: jq\nError: Sub-process dpkg returned an error code (1)\nEnd-Date: 2",
            )
            + &entry("a-3", "Install: jq")
            + &entry("a-10", "End-Date: 2");
        for (id, expected) in [
            ("a-1", Ending::Ended),
            ("a-2", Ending::Started),
            ("a-3", Ending::Started),
            ("a-4", Ending::Missing),
            ("a-10", Ending::Ended),
        ] {
            assert_eq!(ending(&log, id), expected, "{id}");
        }
    }

    #[test]
    fn dpkg_has_begun_once_it_names_a_package() {
        let entry = "\nStart-Date: 2026-12-27  09:30:05\nCommandline: apt-get\n";
        let since = started_at(entry).unwrap();
        assert_eq!(since, "2026-12-27 09:30:05");
        let earlier = "2026-12-27 09:30:04 remove jq:amd64 1.7 <none>\n";
        let started = "2026-12-27 09:30:05 startup packages remove\n\
                       2026-12-27 09:30:05 status installed jq:amd64 1.7\n";
        let begun = "2026-12-27 09:30:06 remove jq:amd64 1.7 <none>\n";
        for (log, expected) in [
            (String::new(), false),
            (format!("{earlier}{started}"), false),
            (format!("{earlier}{started}{begun}"), true),
            // Without a log nobody can say that it did not.
            ("unlogged\n".to_owned(), true),
        ] {
            assert_eq!(has_begun(&log, &since), expected, "{log}");
        }
    }

    #[test]
    fn a_full_disk_is_named_with_the_package() {
        let done = Finished {
            code: 100,
            stdout: "Setting up a ...\ncp: error writing 'b': No space left on device\n".to_owned(),
            stderr: "dpkg: error processing archive /var/cache/a.deb (--unpack):\n cannot copy \
                extracted data for './b': failed to write (No space left on device)\nE: Sub-process\n"
                .to_owned(),
        };
        let found = messages(&done);
        assert_eq!(found.len(), 3, "{found:?}");
        assert!(found[0].starts_with("dpkg: error processing archive /var/cache/a.deb"));
        assert!(found[0].ends_with("(No space left on device)"));
        assert_eq!(refusal(&done, &mut |_| {}), BackendFailure::NoSpace);
    }

    #[test]
    fn a_kept_configuration_file_names_its_new_version() {
        let output = "Setting up a ...\n\nConfiguration file '/etc/a.conf'\n ==> Modified (by you).\n\
            \x20==> Keeping old config file as default.\nConfiguration file '/etc/b.conf'\n\
            \x20==> Using new file as you requested.\n";
        assert_eq!(new_configuration(output), ["/etc/a.conf.dpkg-dist"]);
    }

    #[test]
    fn a_version_with_an_epoch_gets_the_name_that_apt_gives_it() {
        let package = Selected {
            name: "tzdata".to_owned(),
            before: None,
            after: "1:2026a-0ubuntu0.24.04".to_owned(),
            origin: "Ubuntu:24.04/noble".to_owned(),
            arch: "all".to_owned(),
        };
        assert_eq!(
            file_name(&package),
            "tzdata_1%3a2026a-0ubuntu0.24.04_all.deb"
        );
    }
}
