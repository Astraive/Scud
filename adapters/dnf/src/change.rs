//! Plans a change with DNF's solver, and lets DNF carry it out.

use std::collections::BTreeSet;

use scud_core::{
    ActionCause, AuthorizedPlan, BackendFailure, Blocker, BlockerCode, ChangeRequest, Completion,
    Component, Digest, Effect, Ending, Evidence, Impact, Inputs, InstalledPackage, Leftovers,
    PackageChange, Plan, Proposal, Receipt, Repository, SignatureVerdict, SourceId, SourceTrust,
    TargetIdentity,
};
use scud_runtime::Finished;
use serde::Deserialize;

use crate::{
    DnfBackend, Staged,
    repair::{self, Repair},
    root::{Progress, Root, installed, malformed, unknown},
    solve::{KEPT, NO_SPACE, Solution, Wanted, nevra},
};

type Result<T> = std::result::Result<T, BackendFailure>;

/// Prints the versions, the digest of the effective options of DNF and that of its repositories.
/// A part that DNF did not print completely must not look like a changed configuration, nor must
/// another order: DNF prints the repositories sometimes in one and sometimes in another.
const AUTHORITY: &str = r#"dump() {
    text=$(dnf5 "$1") || { echo "dnf5 $1 ended with $?" >&2; exit 1; }
    printf '%s\n' "$text" | while IFS= read -r line; do
        case $line in '======== '*) section=$line ;; esac
        printf '%s %s\n' "$section" "$line"
    done | LC_ALL=C sort | sha256sum | cut -d ' ' -f 1
}
rpm --query --queryformat '%{EVR}\n' dnf5 rpm && dump --dump-main-config && dump '--dump-repo-config=*'"#;

/// Checks package files with the keys of one keyring and nothing else, whatever RPM trusts
/// otherwise. Prints for each file, on lines of their own, what RPM says and how it ended.
const SIGNATURES: &str = r#"keys=$(mktemp -d) && cd "$1" || exit
rpmkeys --dbpath "$keys" --import "$2" || exit
shift 2
for file; do
    rpmkeys --dbpath "$keys" --checksig --verbose "$file"
    printf '\036%s\036' $?
done
rm -r "$keys""#;

/// Prints the digest and the name of each file of a stored transaction.
const MEASURE: &str =
    r#"cd "$1" && find . -type f -printf '%P\n' | LC_ALL=C sort | xargs -d '\n' sha256sum"#;

/// Runs a command if a stored transaction still has exactly the files that were checked. Nothing
/// of RPM can start before that. Whatever is exchanged later still needs a trusted signature.
const REPLAY: &str = r#"directory=$1; expected=$2; shift 2
found=$(cd "$directory" && find . -type f -printf '%P\n' | LC_ALL=C sort | xargs -d '\n' sha256sum | sha256sum)
test "${found%% *}" = "$expected" || exit 66
exec "$@""#;
const EXCHANGED: i32 = 66;

/// It never removes a package except one that a new one replaces.
const UPGRADE: [&str; 1] = ["upgrade"];

/// How an operation gets into DNF's history.
fn mark(operation_id: &str) -> String {
    format!("--comment=Scud::Operation={operation_id}")
}

fn blocker(code: BlockerCode, message: impl Into<String>) -> Blocker {
    Blocker {
        code,
        message: message.into(),
    }
}

/// What to ask DNF for, from a plan that it has answered.
fn request(plan: &Plan) -> Result<Vec<String>> {
    if plan.change == ChangeRequest::Update {
        return Ok(UPGRADE.map(str::to_owned).into());
    }
    if plan.change == ChangeRequest::Repair {
        return Ok(repair::again(&plan.proposal.actions));
    }
    let mut actions = plan.proposal.actions.iter();
    let requested = actions
        .find(|action| action.cause == ActionCause::Requested)
        .ok_or_else(|| unknown("no-requested-package"))?;
    Ok(match &requested.after_version_raw {
        Some(version) => install(&requested.name, version, &requested.arch),
        None => remove(&requested.name),
    })
}

fn install(name: &str, version: &str, arch: &str) -> Vec<String> {
    // The whole name of one package, so DNF cannot take another candidate.
    vec![
        "install".to_owned(),
        "--allow-downgrade".to_owned(),
        nevra(name, version, arch),
    ]
}

fn remove(name: &str) -> Vec<String> {
    vec![
        "remove".to_owned(),
        "--no-autoremove".to_owned(),
        name.to_owned(),
    ]
}

impl DnfBackend<'_> {
    pub(crate) fn propose(
        &self,
        root: &Root,
        change: &PackageChange,
        progress: Progress,
    ) -> Result<Proposal> {
        let installed = installed(root, progress)?;
        let takes_packages = !matches!(change, PackageChange::Remove(_));
        let (used, problems) = match takes_packages {
            true => root.repositories(progress)?,
            false => (Vec::new(), Vec::new()),
        };
        let ids: Vec<_> = used.iter().flat_map(|one| one.suites.clone()).collect();
        let indexes = root.indexes(&ids, progress)?;
        let text = root.script(AUTHORITY, &[], progress)?;
        let [dnf, rpm, options, repositories] = text.lines().collect::<Vec<_>>()[..] else {
            return Err(malformed());
        };
        let lists = indexes.iter();
        let mut proposal = Proposal {
            inputs: Inputs {
                authority: [
                    ("dnf", dnf),
                    ("rpm", rpm),
                    ("options", options),
                    ("repositories", repositories),
                    ("root", &root.record.root),
                ]
                .map(|(name, value)| (name.to_owned(), value.to_owned()))
                .into(),
                installed: Digest::of_inventory(&installed),
                package_lists: lists
                    .filter_map(|index| Some((index.repository.clone(), index.digest.clone()?)))
                    .collect(),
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
            indexes: indexes
                .iter()
                .map(|index| index.described(&root.record.distribution))
                .collect(),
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
        if proposal.blockers.is_empty() {
            let lists = indexes.iter().filter_map(|index| {
                let missing = || {
                    let repository = &index.repository;
                    format!(
                        "there is no package list of `{repository}`; `scud sources refresh` gets it"
                    )
                };
                let problem = index.problem.clone();
                problem.or_else(|| index.digest.is_none().then(missing))
            });
            proposal
                .blockers
                .extend(lists.map(|problem| blocker(BlockerCode::PackageLists, problem)));
        }
        if proposal.blockers.is_empty() {
            match change {
                PackageChange::Install(wanted) => {
                    let words = install(&wanted.name, &wanted.version_raw, &wanted.arch);
                    let asked = Asked::Package(&wanted.name);
                    let solution = self.solve(root, &words, asked, &installed, progress)?;
                    fill(&mut proposal, solution, &used);
                }
                PackageChange::Update => {
                    let words = UPGRADE.map(str::to_owned);
                    let solution = self.solve(root, &words, Asked::Update, &installed, progress)?;
                    fill(&mut proposal, solution, &used);
                }
                PackageChange::Repair(open) => {
                    let history = history(root, progress)?;
                    let removals = removals(root, &history, open, progress)?;
                    let is_removed_since =
                        |id: &str, name: &str| is_removed_since(&history, &removals, id, name);
                    let has_ended = last_has_ended(&history);
                    match repair::request(open, &installed, has_ended, &is_removed_since) {
                        Repair::Nothing => proposal.nothing_to_do = true,
                        Repair::NoWay(reason) => {
                            let code = BlockerCode::Incomplete;
                            proposal.blockers.push(blocker(code, reason));
                        }
                        Repair::Again(wanted) => {
                            let names: Vec<_> = wanted.names.iter().map(String::as_str).collect();
                            let asked = Asked::Repair(&names, wanted.is_update);
                            let words = wanted.words;
                            let solution = self.solve(root, &words, asked, &installed, progress)?;
                            fill(&mut proposal, solution, &used);
                            proposal.remarks.extend(wanted.remarks);
                            proposal.left_open = wanted.left_open;
                        }
                    }
                }
                PackageChange::Remove(name) => {
                    self.removal(root, &mut proposal, name.as_str(), &installed, progress)?;
                }
            }
        }
        // Everything has to be about one state.
        if root.indexes(&ids, progress)? != indexes
            || crate::root::installed(root, progress)? != installed
        {
            return Err(BackendFailure::Busy);
        }
        Ok(proposal)
    }

    fn solve(
        &self,
        root: &Root,
        request: &[String],
        asked: Asked,
        installed: &[InstalledPackage],
        progress: Progress,
    ) -> Result<Solution> {
        let request: Vec<_> = request.iter().map(String::as_str).collect();
        let wanted = asked.wanted(&root.record.distribution, installed);
        // Not the directory of `stage`, because a plan is made once more after that.
        let directory = format!("{}-plan", self.directory);
        let solution = root.solve(&directory, &request, wanted, progress);
        root.script(r#"rm -rf "$1""#, &[&directory], progress)?;
        solution
    }

    fn removal(
        &self,
        root: &Root,
        proposal: &mut Proposal,
        name: &str,
        installed: &[InstalledPackage],
        progress: Progress,
    ) -> Result<()> {
        if !installed.iter().any(|package| package.name == name) {
            proposal.nothing_to_do = true;
            return Ok(());
        }
        let asked = Asked::Package(name);
        let solution = self.solve(root, &remove(name), asked, installed, progress)?;
        proposal.blockers = solution.blockers;
        let others: Vec<_> = solution
            .actions
            .iter()
            .filter(|action| action.cause != ActionCause::Requested)
            .map(|action| action.name.as_str())
            .collect();
        if !others.is_empty() {
            let message = format!("{name} is needed by {}", others.join(", "));
            proposal
                .blockers
                .push(blocker(BlockerCode::RequiredBy, message));
        }
        if !proposal.blockers.is_empty() {
            return Ok(());
        }
        if !matches!(&solution.actions[..], [only] if only.effect == Effect::Remove) {
            return Err(unknown("unexpected-removal"));
        }
        proposal.actions = solution.actions;
        // What DNF would take along if Scud let it.
        let more = ["remove".to_owned(), name.to_owned()];
        let more = self.solve(root, &more, asked, installed, progress)?;
        let unneeded = more.actions.into_iter().map(|action| action.name);
        // RPM renames a changed configuration file and deletes an unchanged one.
        let changed = r#"rpm --verify "$1" | sed -n 's/^..5......  c \(.*\)$/\1.rpmsave/p'"#;
        let kept = root.script(changed, &[name], progress)?;
        proposal.leftovers = Some(Leftovers {
            unneeded: Some(unneeded.filter(|one| one != name).collect()),
            kept_configuration: Some(kept.lines().map(str::to_owned).collect()),
        });
        proposal.impact.download_bytes = Some(0);
        Ok(())
    }

    /// Stores the planned transaction again, requires that it is the planned one, and checks the
    /// signature of every file in it.
    pub(crate) fn stage(
        &self,
        root: &Root,
        plan: &Plan,
        progress: Progress,
    ) -> Result<Vec<Evidence>> {
        if !plan.proposal.trust.is_empty() {
            progress("Getting the packages");
        }
        let installed = installed(root, progress)?;
        let request = request(plan)?;
        let request: Vec<_> = request.iter().map(String::as_str).collect();
        let actions = plan.proposal.actions.iter();
        let mut requested = actions
            .filter(|action| action.cause == ActionCause::Requested)
            .map(|action| action.name.as_str());
        let named = plan.proposal.actions.iter();
        let named = named.filter(|action| action.cause == ActionCause::Repair);
        let named: Vec<_> = named.map(|action| action.name.as_str()).collect();
        let asked = match (plan.change, requested.next()) {
            (ChangeRequest::Repair, _) => {
                Asked::Repair(&named, repair::is_update(&plan.proposal.actions))
            }
            (_, Some(name)) => Asked::Package(name),
            (_, None) => Asked::Update,
        };
        let wanted = asked.wanted(&root.record.distribution, &installed);
        let solution = root.solve(&self.directory, &request, wanted, progress)?;
        if solution.actions != plan.proposal.actions {
            return Err(BackendFailure::Stale(vec![Component::Proposal]));
        }
        let (repositories, _) = root.repositories(progress)?;
        let mut evidence = Vec::new();
        for repository in &repositories {
            let own: Vec<_> = plan
                .proposal
                .actions
                .iter()
                .filter_map(|action| action.artifact.as_ref())
                .filter(|artifact| repository.suites.contains(&artifact.repository))
                .collect();
            if own.is_empty() {
                continue;
            }
            let packages = format!("{}/packages", self.directory);
            let mut words = vec![packages.as_str(), repository.signed_by.as_str()];
            words.extend(own.iter().map(|artifact| artifact.file_name.as_str()));
            let verdicts = verdicts(&root.script(SIGNATURES, &words, progress)?);
            if verdicts.len() != own.len() {
                return Err(malformed());
            }
            for (artifact, verdict) in own.into_iter().zip(verdicts) {
                if verdict.is_err() {
                    progress(&format!(
                        "{} has no signature that {} accepts",
                        artifact.file_name, repository.signed_by
                    ));
                }
                evidence.push(Evidence {
                    file_name: artifact.file_name.clone(),
                    sha256: artifact.sha256.clone(),
                    signature: match verdict {
                        Ok(()) => SignatureVerdict::Trusted,
                        Err(()) => return Err(BackendFailure::VerificationFailed),
                    },
                });
            }
        }
        let measured = root.script(MEASURE, &[&self.directory], progress)?;
        for proof in &mut evidence {
            // Measured after the signature was checked, so that both are about the same content.
            let end = format!("  packages/{}", proof.file_name);
            let line = measured.lines().find_map(|line| line.strip_suffix(&end));
            let digest = line.ok_or_else(malformed)?;
            proof.sha256 = digest.to_owned().try_into().map_err(|_| malformed())?;
        }
        *self.staged.borrow_mut() = Some(Staged {
            plan: plan.id.clone(),
            files: Digest::of(measured),
        });
        Ok(evidence)
    }

    /// Lets DNF replay the stored transaction, unless it has other files than the checked ones.
    pub(crate) fn commit(
        &self,
        target: &TargetIdentity,
        authorized: &AuthorizedPlan,
        operation_id: &str,
        progress: Progress,
    ) -> Result<Completion> {
        let plan = authorized.plan();
        if plan.proposal.trust.is_empty() {
            // Nothing had to be fetched and checked, so nothing is stored yet.
            let is_repair = plan.change == ChangeRequest::Repair;
            self.stage(&self.open(target, is_repair, progress)?, plan, progress)?;
        }
        let staged = self.staged.borrow_mut().take();
        let staged = staged.filter(|staged| staged.plan == plan.id);
        let files = staged.ok_or_else(|| unknown("not-staged"))?.files;
        let run = |root: &scud_runtime::Root, _: &[InstalledPackage], progress: Progress| {
            let mark = mark(operation_id);
            let fixed = ["/usr/bin/sh", "-c", REPLAY, "sh", &self.directory];
            let command = [files.as_str(), crate::root::DNF].into_iter();
            let command = command.chain(crate::root::OPTIONS).chain([
                mark.as_str(),
                "replay",
                &self.directory,
            ]);
            root.execute(fixed.into_iter().chain(command), progress)
        };
        let changed = self
            .roots
            .change(target, plan, progress, installed, has_ended, run)?;
        let (root, done) = (Root(changed.root), changed.done);
        let mut over = vec![self.directory.as_str()];
        over.extend((done.code == 0).then_some(KEPT));
        root.script(r#"rm -rf "$@""#, &over, progress)?;
        let printed = format!("{}\n{}", done.stdout, done.stderr);
        // DNF adds an entry to its history right before it starts RPM, so without one no script
        // has run.
        if done.code != 0
            && changed.after == changed.before
            && entry(&history(&root, progress)?, operation_id).is_none()
            && (done.code == EXCHANGED || printed.contains("Failed to resolve the transaction"))
        {
            for line in printed.lines().filter(|line| !line.trim().is_empty()) {
                progress(&format!("dnf: {line}"));
            }
            return Err(BackendFailure::Stale(vec![Component::Proposal]));
        }
        Ok(completion(&done, &printed))
    }

    pub(crate) fn logged_ending(
        &self,
        root: &Root,
        operation_id: &str,
        progress: Progress,
    ) -> Result<Ending> {
        let history = history(root, progress)?;
        // DNF writes this only after RPM has run every script and trigger.
        Ok(match entry(&history, operation_id) {
            Some(entry) if entry.status == "Ok" => Ending::Ended,
            Some(_) => Ending::Started,
            None => Ending::Missing,
        })
    }
}

/// What a transaction is for.
#[derive(Clone, Copy)]
enum Asked<'a> {
    Package(&'a str),
    Update,
    /// These packages, and whether everything else is updated too.
    Repair(&'a [&'a str], bool),
}

impl<'a> Asked<'a> {
    fn wanted(self, source: &'a SourceId, installed: &'a [InstalledPackage]) -> Wanted<'a> {
        let (name, repairs, is_update) = match self {
            Self::Package(name) => (Some(name), &[] as &[_], false),
            Self::Update => (None, &[] as &[_], true),
            Self::Repair(names, is_update) => (None, names, is_update),
        };
        Wanted {
            name,
            repairs,
            is_update,
            source,
            installed,
        }
    }
}

/// What DNF would add, change and replace.
fn fill(proposal: &mut Proposal, solution: Solution, used: &[Repository]) {
    if !solution.skipped.is_empty() {
        proposal.remarks.push(format!(
            "not updated, because something would not fit: {}",
            solution.skipped.join(", ")
        ));
    }
    proposal.blockers = solution.blockers;
    proposal.nothing_to_do = proposal.blockers.is_empty() && solution.actions.is_empty();
    let artifacts = solution.actions.iter();
    let artifacts: Vec<_> = artifacts
        .filter_map(|action| Some((&action.name, action.artifact.as_ref()?)))
        .collect();
    let repositories: BTreeSet<_> = artifacts.iter().map(|(_, one)| &one.repository).collect();
    proposal.trust = repositories
        .into_iter()
        .map(|id| {
            let mut own = used.iter().filter(|one| one.suites.contains(id));
            let keyring = own.next().map_or("", |one| one.signed_by.as_str());
            SourceTrust {
                repository: id.clone(),
                // Two checks that do not stand in for each other. The first one is only about
                // the lists and has no signature.
                checks: vec![
                    "lists: SHA256 of repomd.xml in the metalink, over TLS".to_owned(),
                    format!("packages: OpenPGP signature by a key of {keyring}"),
                ],
                signature_required: true,
                release_signed: false,
            }
        })
        .collect();
    // DNF gets the files to plan with them.
    proposal.impact.download_bytes = Some(0);
    proposal.impact.cached = artifacts.iter().map(|(name, _)| (*name).clone()).collect();
    if solution.bytes > 0 {
        proposal.remarks.push(format!(
            "{} bytes are already in the cache of the environment, because DNF plans with the \
             package files",
            solution.bytes
        ));
    }
    // DNF was not allowed to remove anything for this.
    let removed = solution.actions.iter();
    let removed = removed.filter(|action| {
        action.effect == Effect::Remove && !matches!(action.cause, ActionCause::ReplacedBy { .. })
    });
    proposal.blockers.extend(removed.map(|action| {
        blocker(
            BlockerCode::Conflict,
            format!("{} would have to go", action.name),
        )
    }));
    proposal.actions = solution.actions;
}

/// Whether RPM accepted each file, and because of a signature. A digest alone is no reason.
fn verdicts(text: &str) -> Vec<std::result::Result<(), ()>> {
    let parts: Vec<_> = text.split('\u{1e}').collect();
    parts
        .chunks_exact(2)
        .map(|pair| {
            let mut lines = pair[0].lines().map(str::trim);
            let is_signed = lines.any(|line| {
                line.starts_with("Header OpenPGP")
                    && line.contains("key fingerprint: ")
                    && line.ends_with(": OK")
            });
            (is_signed && pair[1] == "0").then_some(()).ok_or(())
        })
        .collect()
}

#[derive(Debug, Deserialize)]
struct Entry {
    id: u64,
    command_line: String,
    status: String,
}

/// What DNF's history says about one operation.
fn entry<'h>(history: &'h [Entry], operation_id: &str) -> Option<&'h Entry> {
    let mark = mark(operation_id);
    history.iter().find(|entry| {
        let mut words = entry.command_line.split_whitespace();
        words.any(|word| word == mark)
    })
}

fn history(root: &scud_runtime::Root, progress: Progress) -> Result<Vec<Entry>> {
    let text = root.script("dnf5 --quiet history list --json", &[], progress)?;
    serde_json::from_str(&text).map_err(|_| malformed())
}

/// What DNF says about the packages of one transaction.
#[derive(Debug, Deserialize)]
struct Details {
    id: u64,
    packages: Vec<Change>,
}

#[derive(Debug, Deserialize)]
struct Change {
    nevra: String,
    action: String,
}

/// The transactions after this one that have come to their end. DNF says `Ok` only if RPM came to
/// the last script.
fn ended_after(history: &[Entry], id: u64) -> impl Iterator<Item = u64> {
    let ended = history
        .iter()
        .filter(move |entry| entry.id > id && entry.status == "Ok");
    ended.map(|entry| entry.id)
}

/// Whether one of these removals is a later one than the operation, and has come to its end.
fn is_removed_since(
    history: &[Entry],
    removals: &[(u64, String)],
    operation_id: &str,
    name: &str,
) -> bool {
    let own = entry(history, operation_id);
    own.is_some_and(|own| {
        ended_after(history, own.id)
            .any(|later| removals.iter().any(|(id, one)| *id == later && one == name))
    })
}

/// The packages that transactions with an end have removed, each with the number of the
/// transaction, as far back as the oldest of these operations.
fn removals(
    root: &Root,
    history: &[Entry],
    open: &[Receipt],
    progress: Progress,
) -> Result<Vec<(u64, String)>> {
    let is_removal = |receipt: &&Receipt| {
        let mut actions = receipt.plan.proposal.actions.iter();
        actions.any(|action| action.effect == Effect::Remove)
    };
    let ids = open.iter().filter(is_removal);
    let ids = ids.filter_map(|receipt| receipt.operation_id.as_deref());
    let Some(oldest) = ids.filter_map(|id| Some(entry(history, id)?.id)).min() else {
        return Ok(Vec::new());
    };
    let ended: Vec<_> = ended_after(history, oldest)
        .map(|id| id.to_string())
        .collect();
    if ended.is_empty() {
        return Ok(Vec::new());
    }
    let ended: Vec<_> = ended.iter().map(String::as_str).collect();
    let question = r#"dnf5 --quiet history info --json "$@""#;
    removed(&root.script(question, &ended, progress)?)
}

fn removed(text: &str) -> Result<Vec<(u64, String)>> {
    let details: Vec<Details> = serde_json::from_str(text).map_err(|_| malformed())?;
    let mut found = Vec::new();
    for Details { id, packages } in details {
        let removed = packages.iter().filter(|change| change.action == "Remove");
        // The version, with its release and architecture, has no hyphen but the one between them.
        let names = removed.filter_map(|change| change.nevra.rsplitn(3, '-').nth(2));
        found.extend(names.map(|name| (id, name.to_owned())));
    }
    Ok(found)
}

/// RPM adds a package to its database after its files, so what stopped in the middle can look
/// complete there. DNF writes that it starts before RPM does, and how it ended after the last
/// script. A later transaction that ended is a repair.
pub fn has_ended(root: &scud_runtime::Root, progress: Progress) -> Result<bool> {
    Ok(last_has_ended(&history(root, progress)?))
}

fn last_has_ended(history: &[Entry]) -> bool {
    let last = history.iter().max_by_key(|entry| entry.id);
    last.is_none_or(|entry| entry.status != "Started")
}

fn completion(done: &Finished, printed: &str) -> Completion {
    let lines = || printed.lines().map(str::trim);
    let failed = lines().filter(|line| line.contains("scriptlet failed"));
    let wanted = [
        "Error",
        "Failed",
        "Transaction failed",
        "Warning",
        ">>> [RPM]",
    ];
    Completion {
        succeeded: done.code == 0,
        messages: lines()
            .filter(|line| {
                wanted.iter().any(|start| line.starts_with(start)) || line.contains(NO_SPACE)
            })
            .map(str::to_owned)
            .collect(),
        failed_steps: failed
            .map(|line| line.trim_start_matches(">>> [RPM] ").to_owned())
            .collect(),
        new_configuration: lines()
            .filter_map(|line| line.split_once(" created as "))
            .map(|(_, path)| path.to_owned())
            .filter(|path| path.ends_with(".rpmnew"))
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use std::{env, fs, os::unix::fs::PermissionsExt, process::Command};

    use super::*;

    #[test]
    fn a_configuration_that_was_not_printed_is_no_other_one() {
        let programs = tempfile::tempdir().unwrap();
        let program = |name: &str, script: &str| {
            let path = programs.path().join(name);
            fs::write(&path, format!("#!/bin/sh\n{script}\n")).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        };
        let run = || {
            let path = env::var("PATH").unwrap();
            let done = Command::new("/bin/sh")
                .args(["-c", AUTHORITY])
                .env("PATH", format!("{}:{path}", programs.path().display()))
                .output()
                .unwrap();
            let text = |bytes| String::from_utf8(bytes).unwrap();
            (done.status.code(), text(done.stdout), text(done.stderr))
        };
        program("rpm", "printf '5.2-1\\n4.20-1\\n'");
        program("dnf5", "echo \"$1\"");
        let (code, text, _) = run();
        let lines: Vec<_> = text.lines().collect();
        assert_eq!((code, lines.len()), (Some(0), 4), "{text}");
        assert_ne!(lines[2], lines[3]);
        let repositories = |[first, second]: [(&str, u8); 2]| {
            let section = |(id, is_checked)| {
                format!("echo '======== \"{id}\"'; echo 'pkg_gpgcheck = {is_checked}'")
            };
            program("dnf5", &format!("{}; {}", section(first), section(second)));
            run().1.lines().last().unwrap().to_owned()
        };
        let one = repositories([("fedora", 1), ("updates", 0)]);
        assert_eq!(one, repositories([("updates", 0), ("fedora", 1)]));
        assert_ne!(one, repositories([("fedora", 0), ("updates", 1)]));
        for broken in ["--dump-main-config", "--dump-repo-config=*"] {
            program(
                "dnf5",
                &format!("echo half; test \"$1\" != '{broken}' || {{ echo no lock >&2; exit 3; }}"),
            );
            let (code, _, errors) = run();
            assert_eq!(code, Some(1), "{broken}");
            assert_eq!(errors, format!("no lock\ndnf5 {broken} ended with 3\n"));
        }
    }

    #[test]
    fn a_digest_alone_is_no_signature() {
        let signed = "a.rpm:\n    Header OpenPGP V4 RSA/SHA256 signature, key fingerprint: 4f50: OK\n\
            \x20   Header SHA256 digest: OK\n\u{1e}0\u{1e}";
        let unsigned = "a.rpm:\n    Header OpenPGP signature: NOTFOUND\n    Header SHA256 digest: OK\n\u{1e}0\u{1e}";
        let damaged = signed.replace("\u{1e}0", "\u{1e}1");
        let text = format!("{signed}{unsigned}{damaged}");
        assert_eq!(verdicts(&text), [Ok(()), Err(()), Err(())]);
    }

    #[test]
    fn only_a_clean_end_in_the_history_is_an_end() {
        let text = r#"[{"id":3,"command_line":"dnf5 -y --comment=Scud::Operation=a-10 replay d","status":"Ok"},
            {"id":2,"command_line":"dnf5 -y --comment=Scud::Operation=a-1 replay d","status":"Started"}]"#;
        let history: Vec<Entry> = serde_json::from_str(text).unwrap();
        assert_eq!(entry(&history, "a-10").unwrap().status, "Ok");
        assert_eq!(entry(&history, "a-1").unwrap().status, "Started");
        assert!(entry(&history, "a").is_none());
    }

    #[test]
    fn only_what_a_transaction_has_removed_is_gone_because_of_it() {
        let text = r#"[{"id":7,"status":"Ok","packages":[
            {"nevra":"python3-foo-0:1.0-2.fc45.noarch","action":"Remove","reason":"User","repository":"@System"},
            {"nevra":"nano-0:8.5-1.fc45.x86_64","action":"Install","reason":"User","repository":"fedora"}]},
            {"id":9,"packages":[]}]"#;
        assert_eq!(removed(text).unwrap(), [(7, "python3-foo".to_owned())]);
        assert!(removed("{}").is_err());
    }

    /// Two operations did not finish. Between them and after them somebody used DNF alone.
    #[test]
    fn only_a_later_removal_with_an_end_settles_an_operation() {
        let entry = |id, operation: &str, status: &str| Entry {
            id,
            command_line: format!("dnf5 -y --comment=Scud::Operation={operation} replay d"),
            status: status.to_owned(),
        };
        let history = [
            entry(8, "own", "Ok"),
            entry(7, "", "Ok"),
            entry(6, "", "Started"),
            entry(5, "", "Error"),
            entry(4, "second", "Started"),
            entry(3, "", "Ok"),
            entry(2, "first", "Started"),
            entry(1, "", "Ok"),
        ];
        let names = [
            "before", "first", "between", "second", "error", "stopped", "after", "own",
        ];
        let removals: Vec<_> = (1..).zip(names.map(str::to_owned)).collect();
        let settled = |operation: &str| -> Vec<_> {
            let is_removed = |name: &&str| is_removed_since(&history, &removals, operation, name);
            names.into_iter().filter(is_removed).collect()
        };
        assert_eq!(settled("first"), ["between", "after", "own"]);
        assert_eq!(settled("second"), ["after", "own"]);
        assert!(settled("own").is_empty() && settled("unknown").is_empty());
    }

    #[test]
    fn a_transaction_that_stopped_counts_until_a_later_one_ended() {
        let entry = |id, status: &str| Entry {
            id,
            command_line: String::new(),
            status: status.to_owned(),
        };
        assert!(last_has_ended(&[]));
        assert!(!last_has_ended(&[entry(2, "Started"), entry(1, "Ok")]));
        // DNF had an answer from RPM, whatever it was.
        assert!(last_has_ended(&[entry(2, "Error"), entry(1, "Ok")]));
        assert!(last_has_ended(&[entry(3, "Ok"), entry(2, "Started")]));
    }

    #[test]
    fn the_output_names_failed_scripts_and_new_files() {
        let printed = ">>> [RPM] %post(bad-1-1.noarch) scriptlet failed, exit status 1\n\
            >>> [RPM] /etc/nanorc created as /etc/nanorc.rpmnew\nTransaction failed: Rpm transaction failed.\n";
        let done = Finished {
            code: 1,
            stdout: String::new(),
            stderr: String::new(),
        };
        let found = completion(&done, printed);
        assert!(!found.succeeded && found.messages.len() == 3);
        assert_eq!(
            found.failed_steps,
            ["%post(bad-1-1.noarch) scriptlet failed, exit status 1"]
        );
        assert_eq!(found.new_configuration, ["/etc/nanorc.rpmnew"]);
    }
}
