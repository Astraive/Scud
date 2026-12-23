//! The packages of configured sources, as their own signed metadata lists them.
//!
//! Looking something up reads only what an earlier refresh left: it starts no program, connects
//! to nothing and creates no environment. `docs/decisions/scud-cat-001.md` has the reasons.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, Permissions},
    io::{self, Read},
    os::unix::fs::PermissionsExt,
    path::Path,
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant, SystemTime},
};

use flate2::read::MultiGzDecoder;
use scud_core::{
    Attempt, Cause, ConfiguredSource, Digest, Ecosystem, EffectiveSettings, Freshness, Layer,
    Origin, PackageDetail, PackageSelector, Page, RepositoryName, Snapshot, SourceApproval,
    SourceDescriptor, SourceFailure, SourceId, SourcePolicy, SourceProblem, SourceReport,
    Timestamp, Trust,
};

mod apt;
mod fetch;
mod log;
mod record;
mod rpm;
mod version;

use fetch::Tools;
use log::{Event, SourceLog, State};
use record::{Checksum, NamedFile, Record};

/// How many sources are fetched at the same time.
const WORKERS: usize = 2;

/// How far ahead of this machine's clock a release may be dated. Clocks differ a little.
const CLOCK_TOLERANCE: Duration = Duration::from_secs(300);

/// More than any distribution has in one list, and less than would fill the memory.
const LARGEST_LIST: u64 = 1 << 30;

pub struct Catalog<'a> {
    sources: &'a [ConfiguredSource],
    settings: &'a EffectiveSettings,
    /// Has one directory for each source.
    directory: &'a Path,
    /// Holds `curl`, `gpgv` and `gpg`.
    programs: &'a Path,
    now: SystemTime,
}

/// A candidate of a configured source.
pub struct Found {
    pub detail: PackageDetail,
    /// `None` when the list names its file by another digest.
    pub sha256: Option<Digest>,
}

/// What one source says about a request.
pub struct Looked {
    pub report: SourceReport,
    /// The matches in the last complete set, also when `problem` forbids to use them: then they
    /// only show that the source has the package.
    pub found: Vec<Found>,
    /// Why nothing of this source may be used, or why its set cannot be read.
    pub problem: Option<SourceFailure>,
}

/// How a refresh of one source ended.
pub struct Refreshed {
    pub report: SourceReport,
    pub failure: Option<SourceFailure>,
    /// Mirrors that were tried in vain before another one worked.
    pub remarks: Vec<String>,
}

/// What a person has to look at before trusting a source.
pub struct Review {
    pub policy: SourcePolicy,
    pub fingerprints: Vec<String>,
}

impl<'a> Catalog<'a> {
    /// `taken` are the IDs that environments use for something else than a configured source with
    /// that ID. An ID belongs to one authority, so nothing is used while two of them claim it.
    pub fn new(
        settings: &'a EffectiveSettings,
        taken: &BTreeSet<SourceId>,
        directory: &'a Path,
        programs: &'a Path,
        now: SystemTime,
    ) -> Result<Self, Cause> {
        let sources = settings.configured_sources.as_slice();
        for (index, source) in sources.iter().enumerate() {
            let id = &source.descriptor.id;
            let earlier = sources[..index]
                .iter()
                .find(|earlier| earlier.descriptor.id == *id);
            let first = match earlier {
                Some(earlier) => earlier.configured_by.to_string(),
                None if taken.contains(id) => "an environment".to_owned(),
                None => continue,
            };
            return Err(Cause::SourceIdReused {
                source_id: id.clone(),
                first,
                second: source.configured_by.to_string(),
            });
        }
        Ok(Self {
            sources,
            settings,
            directory,
            programs,
            now,
        })
    }

    pub fn ids(&self) -> impl Iterator<Item = &'a SourceId> {
        self.sources.iter().map(|source| &source.descriptor.id)
    }

    fn source(&self, id: &SourceId) -> Option<&'a SourceDescriptor> {
        self.sources
            .iter()
            .map(|source| &source.descriptor)
            .find(|source| source.id == *id)
    }

    /// `None` when no such source is configured.
    pub fn report(&self, id: &SourceId) -> Option<Result<SourceReport, SourceFailure>> {
        let source = self.source(id)?;
        let log = log_of(self.directory, id);
        let read = || {
            let _lock = log.read_lock()?;
            Ok(self.checked(source, &log, log.state()?))
        };
        Some(read().map_err(local))
    }

    /// Like `judge`, and a set whose files are not the ones that were checked is none. The
    /// caller holds a lock.
    fn checked(&self, source: &SourceDescriptor, log: &SourceLog, state: State) -> SourceReport {
        let mut report = self.judge(source, state);
        if let Some(snapshot) = &report.snapshot
            && !is_intact(&log.snapshot(snapshot), snapshot)
        {
            report.freshness = Some(Freshness::Unavailable);
        }
        report
    }

    /// Everything that `state` means under the policy and time of now.
    fn judge(&self, source: &SourceDescriptor, state: State) -> SourceReport {
        let policy = keyring_digest(source)
            .ok()
            .map(|keyring| SourcePolicy::new(source, keyring));
        let revision = policy.as_ref().map(SourcePolicy::revision);
        let (approval, replaced) = match state.approval {
            Some(approval) if Some(&approval.policy) == policy.as_ref() => (Some(approval), None),
            other => (None, other),
        };
        let trust = if self.settings.exclusion(&source.id).is_some() && !state.disabled {
            Trust::Excluded
        } else if state.disabled {
            Trust::Disabled
        } else if policy.is_none() {
            Trust::NoKeys
        } else if approval.is_some() {
            Trust::Approved
        } else if replaced.is_some() {
            Trust::Changed
        } else {
            Trust::NotApproved
        };
        let now = Timestamp::from(self.now);
        let (fetched_at, snapshot) = state.fetched.unzip();
        // A set that was checked under another policy says nothing about this one.
        let current = snapshot
            .as_ref()
            .filter(|snapshot| Some(&snapshot.policy_revision) == revision.as_ref());
        let freshness = match (&fetched_at, current) {
            (Some(at), Some(snapshot)) => {
                let days = u64::from(source.max_age_days);
                let oldest = self.now.checked_sub(Duration::from_secs(days * 86_400));
                let is_old = oldest.is_some_and(|oldest| *at < Timestamp::from(oldest));
                let ended = |until: &Timestamp| *until < now;
                if is_old || snapshot.valid_until.as_ref().is_some_and(ended) {
                    Freshness::Expired
                } else if matches!(
                    &state.last_attempt,
                    Some(Attempt {
                        failure: Some(_),
                        ..
                    })
                ) {
                    Freshness::Retained
                } else {
                    Freshness::Fetched
                }
            }
            _ => Freshness::Unavailable,
        };
        SourceReport {
            source_id: source.id.clone(),
            ecosystem: source.ecosystem.to_string(),
            distribution: Some(source.distribution.clone()),
            release: Some(source.release.clone()),
            trust,
            policy_revision: revision,
            approval,
            replaced,
            freshness: Some(freshness),
            fetched_at,
            snapshot,
            last_attempt: state.last_attempt,
            environments: Vec::new(),
        }
    }

    /// Looks through what the last successful refresh left. `exact` compares the name alone.
    /// Nothing is fetched.
    pub fn look(
        &self,
        id: &SourceId,
        selector: &PackageSelector,
        exact: bool,
    ) -> Option<Result<Looked, SourceFailure>> {
        let source = self.source(id)?;
        let log = log_of(self.directory, id);
        let read = || {
            // Until it is released, no refresh takes the files away.
            let _lock = log.read_lock().map_err(local)?;
            let report = self.judge(source, log.state().map_err(local)?);
            let mut looked = Looked {
                problem: refusal(&report),
                report,
                found: Vec::new(),
            };
            let Some(snapshot) = &looked.report.snapshot else {
                return Ok(looked);
            };
            match find(source, &log.snapshot(snapshot), snapshot, selector, exact) {
                Ok(found) => looked.found = found,
                Err(problem) => {
                    looked.report.freshness = Some(Freshness::Unavailable);
                    looked.problem.get_or_insert(problem);
                }
            }
            Ok(looked)
        };
        Some(read())
    }

    /// The names of all packages of a source. `None` when its set cannot say.
    pub fn names(&self, id: &SourceId) -> Option<BTreeSet<String>> {
        let source = self.source(id)?;
        let log = log_of(self.directory, id);
        let _lock = log.read_lock().ok()?;
        let report = self.checked(source, &log, log.state().ok()?);
        let set = report
            .snapshot
            .filter(|_| report.freshness != Some(Freshness::Unavailable))?;
        let mut names = BTreeSet::new();
        for page in &set.pages {
            let text = unpack(&log.snapshot(&set).join(&page.file_name)).ok()?;
            for record in records(&text, source, None) {
                names.insert(record.ok()?.name);
            }
        }
        Some(names)
    }

    /// Fetches the metadata of several sources, a few at a time. One that fails or takes too
    /// long keeps what it had, and none of the others waits for it or loses anything.
    pub fn refresh(&self, ids: &[SourceId]) -> Vec<Result<Refreshed, SourceFailure>> {
        let sources: Vec<_> = ids.iter().filter_map(|id| self.source(id)).collect();
        let next = AtomicUsize::new(0);
        let results = Mutex::new(BTreeMap::new());
        let (directory, programs, now) = (self.directory, self.programs, self.now);
        thread::scope(|scope| {
            for _ in 0..WORKERS.min(sources.len()) {
                scope.spawn(|| {
                    loop {
                        let index = next.fetch_add(1, Ordering::Relaxed);
                        let Some(source) = sources.get(index) else {
                            break;
                        };
                        let result = self.refresh_one(source, directory, programs, now);
                        results
                            .lock()
                            .expect("no worker panics while it holds this")
                            .insert(index, result);
                    }
                });
            }
        });
        let results = results.into_inner().expect("no worker is left");
        results.into_values().collect()
    }

    fn refresh_one(
        &self,
        source: &SourceDescriptor,
        directory: &Path,
        programs: &Path,
        now: SystemTime,
    ) -> Result<Refreshed, SourceFailure> {
        let log = log_of(directory, &source.id);
        let refused = |report, failure| {
            Ok(Refreshed {
                report,
                failure: Some(failure),
                remarks: Vec::new(),
            })
        };
        let current = || {
            let _lock = log.read_lock().map_err(local)?;
            let state = log.state().map_err(local)?;
            let newest = state.newest().cloned();
            Ok((self.checked(source, &log, state), newest))
        };
        let (report, _) = current()?;
        // Nobody asks an address that the user has not approved.
        if let (Some(failure), true) = (refusal(&report), report.trust != Trust::Approved) {
            return refused(report, failure);
        }
        let Some(_fetching) = log.fetch_lock().map_err(local)? else {
            let busy = "another Scud process is fetching this source".to_owned();
            return refused(report, failure(SourceProblem::Busy, busy));
        };
        // Another process may have changed something before this one had the lock.
        let (report, newest) = current()?;
        if let (Some(failure), true) = (refusal(&report), report.trust != Trust::Approved) {
            return refused(report, failure);
        }
        let tools = Tools {
            directory: programs,
            deadline: Instant::now() + Duration::from_secs(source.timeout_seconds.into()),
        };
        let mut remarks = Vec::new();
        let mut first = None;
        let mut fetched = None;
        for (mirror, left) in source.mirrors.iter().zip((1..=source.mirrors.len()).rev()) {
            // One that hangs takes its own share of the time, and not that of the next ones.
            let share = tools.left() / u32::try_from(left).unwrap_or(u32::MAX);
            let tools = tools.until(Instant::now() + share);
            // Left behind only by a crash, and then the next refresh removes it.
            let staging = tempfile::Builder::new()
                .prefix("set-new-")
                .permissions(Permissions::from_mode(0o700))
                .tempdir_in(&log.directory)
                .map_err(local)?;
            match fetch_set(
                source,
                mirror,
                &report,
                newest.as_ref(),
                &tools,
                staging.path(),
                now,
            ) {
                Ok(snapshot) => {
                    fetched = Some((staging, snapshot));
                    break;
                }
                Err(failure) => {
                    remarks.push(format!("{}: {mirror}: {failure}", source.id));
                    first.get_or_insert(failure);
                }
            }
        }

        let _lock = log.write_lock().map_err(local)?;
        let at = Timestamp::from(now);
        let failure = match fetched {
            Some((staging, snapshot)) => {
                let set = log.snapshot(&snapshot);
                // The same metadata as before stays the same set, unless its files were damaged.
                if !is_intact(&set, &snapshot) {
                    if set.exists() {
                        fs::remove_dir_all(&set).map_err(local)?;
                    }
                    fs::rename(staging.keep(), &set).map_err(local)?;
                }
                log.add(&Event::Fetched { at, snapshot }).map_err(local)?;
                log.clean(&set).map_err(local)?;
                None
            }
            None => {
                let mut failure = first.expect("a source has a mirror, and each one failed");
                failure.message = remarks.join("; ");
                remarks.clear();
                let attempt = Attempt {
                    at,
                    failure: Some(failure.clone()),
                };
                log.add(&Event::Failed(attempt)).map_err(local)?;
                Some(failure)
            }
        };
        Ok(Refreshed {
            report: self.checked(source, &log, log.state().map_err(local)?),
            failure,
            remarks,
        })
    }

    /// What approving a source would be about.
    pub fn review(&self, id: &SourceId) -> Option<Result<Review, SourceFailure>> {
        let source = self.source(id)?;
        let review = || {
            let keyring = keyring_digest(source).map_err(local)?;
            let tools = Tools {
                directory: self.programs,
                deadline: Instant::now() + Duration::from_secs(30),
            };
            Ok(Review {
                fingerprints: tools.fingerprints(&source.keyring)?,
                policy: SourcePolicy::new(source, keyring),
            })
        };
        Some(review())
    }

    /// Records that the user trusts exactly `policy`.
    pub fn approve(&self, policy: SourcePolicy, actor_uid: u32) -> Result<(), SourceFailure> {
        let log = log_of(self.directory, &policy.source_id);
        let approval = SourceApproval {
            policy,
            actor_uid,
            approved_at: self.now.into(),
        };
        let _lock = log.write_lock().map_err(local)?;
        log.add(&Event::Approved(approval)).map_err(local)
    }
}

/// Records that the user does not want new packages from a source any more, or wants them again.
/// It works for a native source too. No package, approval or metadata goes away.
pub fn switch(
    directory: &Path,
    id: &SourceId,
    enabled: bool,
    actor_uid: u32,
    now: SystemTime,
) -> Result<(), SourceFailure> {
    let log = log_of(directory, id);
    let at = now.into();
    let event = if enabled {
        Event::Enabled { actor_uid, at }
    } else {
        Event::Disabled { actor_uid, at }
    };
    let _lock = log.write_lock().map_err(local)?;
    log.add(&event).map_err(local)
}

/// The sources that the user disabled, each with the record of it. A record that cannot be read
/// is an error, because it may hold such a decision.
pub fn disabled(directory: &Path) -> Result<BTreeMap<SourceId, Origin>, SourceFailure> {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(error) => return Err(local(error)),
    };
    let mut disabled = BTreeMap::new();
    for entry in entries {
        let name = entry.map_err(local)?.file_name();
        let Some(id) = name.to_str().and_then(|name| name.parse().ok()) else {
            continue;
        };
        let log = log_of(directory, &id);
        let _lock = log.read_lock().map_err(local)?;
        if log.state().map_err(local)?.disabled {
            let origin = Origin {
                layer: Layer::User,
                file: Some(log.path().display().to_string()),
                field: "scud sources disable".to_owned(),
            };
            disabled.insert(id, origin);
        }
    }
    Ok(disabled)
}

fn log_of(directory: &Path, id: &SourceId) -> SourceLog {
    // An ID holds no `/` and does not start with a dot.
    SourceLog {
        directory: directory.join(id.as_str()),
    }
}

/// Why nothing of a source may be used, if that is so.
fn refusal(report: &SourceReport) -> Option<SourceFailure> {
    let id = &report.source_id;
    let (code, message) = match (report.trust, report.freshness) {
        (Trust::Excluded, _) => (
            SourceProblem::Excluded,
            format!("source `{id}` is excluded by `policy.allowed_sources`"),
        ),
        (Trust::Disabled, _) => (
            SourceProblem::Disabled,
            format!("source `{id}` is disabled; `scud sources enable {id}` takes that back"),
        ),
        (Trust::NoKeys, _) => (
            SourceProblem::Local,
            format!("the keyring of source `{id}` cannot be read"),
        ),
        (Trust::NotApproved, _) => (
            SourceProblem::NotApproved,
            format!(
                "nobody approved source `{id}` yet; look at it with `scud sources approve {id}`"
            ),
        ),
        (Trust::Changed, _) => (
            SourceProblem::PolicyChanged,
            format!(
                "source `{id}` or its keys changed since it was approved; look at it again with \
                 `scud sources approve {id}`"
            ),
        ),
        (Trust::Approved | Trust::Native, Some(Freshness::Unavailable)) => (
            SourceProblem::Unreachable,
            format!(
                "there is no metadata of source `{id}` that was checked under its current policy; \
                 run `scud sources refresh --source {id}`"
            ),
        ),
        (Trust::Approved | Trust::Native, _) => return None,
    };
    Some(failure(code, message))
}

/// Signed metadata, as far as every package system has the same.
struct Release {
    /// Where the files that it names are.
    base: String,
    revision: Digest,
    signed_by: Vec<String>,
    published_at: Timestamp,
    valid_until: Option<Timestamp>,
    /// One list for each repository of the source, in the same order.
    pages: Vec<NamedFile>,
}

/// Fetches the signed file, and believes nothing in it before its signature.
fn fetch_release(
    source: &SourceDescriptor,
    mirror: &str,
    tools: &Tools,
    keyring: &Path,
    staging: &Path,
) -> Result<Release, SourceFailure> {
    let digest = |path: &Path| Digest::of_file(path).map_err(local);
    match source.ecosystem {
        Ecosystem::Apt => {
            let suite = source.suite.as_deref().unwrap_or_default();
            let base = format!("{mirror}/dists/{suite}");
            let path = staging.join("InRelease");
            tools.download(&format!("{base}/InRelease"), &path)?;
            let signed = tools.verify(&path, None, keyring)?;
            let release = apt::Release::read(&signed.text, source)?;
            let pages = source.repositories.iter();
            Ok(Release {
                pages: pages
                    .map(|repository| release.page(repository, &source.arch))
                    .collect::<Result<_, _>>()?,
                base,
                revision: digest(&path)?,
                signed_by: signed.signers,
                published_at: release.published_at,
                valid_until: release.valid_until,
            })
        }
        Ecosystem::Rpm => {
            let path = staging.join("repomd.xml");
            let signature = staging.join("repomd.xml.asc");
            tools.download(&format!("{mirror}/repodata/repomd.xml"), &path)?;
            tools.download(&format!("{mirror}/repodata/repomd.xml.asc"), &signature)?;
            let signed = tools.verify(&path, Some(&signature), keyring)?;
            let index = rpm::Index::read(&signed.text, source)?;
            Ok(Release {
                base: mirror.to_owned(),
                revision: digest(&path)?,
                signed_by: signed.signers,
                published_at: index.published_at,
                valid_until: None,
                pages: vec![index.primary],
            })
        }
    }
}

fn records<'t>(
    text: &'t str,
    source: &'t SourceDescriptor,
    about: Option<&'t str>,
) -> Box<dyn Iterator<Item = Result<Record, SourceFailure>> + 't> {
    match source.ecosystem {
        Ecosystem::Apt => Box::new(apt::records(text, &source.arch, about)),
        Ecosystem::Rpm => Box::new(rpm::records(text, &source.arch, about)),
    }
}

/// Fetches a complete set into `staging` and checks all of it. Nothing outside changes.
fn fetch_set(
    source: &SourceDescriptor,
    mirror: &str,
    known: &SourceReport,
    newest: Option<&Timestamp>,
    tools: &Tools,
    staging: &Path,
    now: SystemTime,
) -> Result<Snapshot, SourceFailure> {
    // The keys that count are the ones that were approved, also if the file changes meanwhile.
    let keyring = staging.join("keyring.gpg");
    fs::copy(&source.keyring, &keyring).map_err(local)?;
    let policy = SourcePolicy::new(source, Digest::of_file(&keyring).map_err(local)?).revision();
    if known.policy_revision.as_ref() != Some(&policy) {
        let changed = "the keyring changed while Scud was looking at it".to_owned();
        return Err(failure(SourceProblem::PolicyChanged, changed));
    }

    let release = fetch_release(source, mirror, tools, &keyring, staging)?;
    // Nothing could ever take the place of metadata from the future.
    let soon = Timestamp::from(now + CLOCK_TOLERANCE);
    let now = Timestamp::from(now);
    if release.published_at > soon {
        return Err(failure(
            SourceProblem::NotYetValid,
            format!(
                "the metadata is dated {}, and this machine's clock says {now}",
                release.published_at
            ),
        ));
    }
    if let Some(end) = release.valid_until.as_ref().filter(|end| **end < now) {
        return Err(failure(
            SourceProblem::Expired,
            format!(
                "the metadata of {} was valid until {end}",
                release.published_at
            ),
        ));
    }
    // An older list with a valid signature could bring back a package with a known weakness.
    if let Some(newest) = newest
        && release.published_at < *newest
    {
        return Err(failure(
            SourceProblem::MirrorLags,
            format!(
                "it has the metadata of {}, and Scud already had that of {newest}",
                release.published_at
            ),
        ));
    }

    let mut pages = Vec::new();
    // Every package once, with the digest of its file.
    let mut identities: BTreeMap<[String; 4], Checksum> = BTreeMap::new();
    let mut repeated = 0;
    for (repository, file) in source.repositories.iter().zip(&release.pages) {
        let file_name = format!("list-{}.gz", pages.len());
        let path = staging.join(&file_name);
        tools.download(&format!("{}/{}", release.base, file.path), &path)?;
        let contents = fs::read(&path).map_err(local)?;
        let size = contents.len() as u64;
        if size != file.size || !file.checksum.is_of(&contents) {
            return Err(failure(
                SourceProblem::Incomplete,
                format!(
                    "the package list of `{repository}` has {size} bytes and is not the one that \
                     the signed metadata names, which has {}",
                    file.size
                ),
            ));
        }
        let text = unpack(&path)?;
        if source.ecosystem == Ecosystem::Rpm {
            rpm::check_architecture(&text, source)?;
        }
        for record in records(&text, source, None) {
            let record = record?;
            let digest = record.checksum;
            let key = [
                repository.to_string(),
                record.name,
                record.version,
                record.arch,
            ];
            match identities.insert(key.clone(), digest.clone()) {
                None => {}
                Some(earlier) if earlier == digest => repeated += 1,
                Some(_) => {
                    return Err(failure(
                        SourceProblem::Collision,
                        format!("it has two different files for {}", key.join(" ")),
                    ));
                }
            }
        }
        pages.push(Page {
            repository: repository.clone(),
            file_name,
            sha256: Digest::of(&contents),
        });
    }
    Ok(Snapshot {
        revision: release.revision,
        policy_revision: policy,
        signed_by: release.signed_by,
        published_at: release.published_at,
        valid_until: release.valid_until,
        mirror: mirror.to_owned(),
        pages,
        records: identities.len() as u64,
        repeated,
    })
}

/// The matches in a set, each identity once, in the order of repositories, names and versions.
fn find(
    source: &SourceDescriptor,
    directory: &Path,
    snapshot: &Snapshot,
    selector: &PackageSelector,
    exact: bool,
) -> Result<Vec<Found>, SourceFailure> {
    let mut found = Vec::new();
    let wanted = |repository: &RepositoryName| {
        selector
            .repository
            .as_ref()
            .is_none_or(|wanted| wanted == repository)
    };
    for page in snapshot
        .pages
        .iter()
        .filter(|page| wanted(&page.repository))
    {
        let path = directory.join(&page.file_name);
        if Digest::of_file(&path).map_err(local)? != page.sha256 {
            return Err(failure(
                SourceProblem::Incomplete,
                format!(
                    "{} was changed after it was checked; run `scud sources refresh --source {}`",
                    path.display(),
                    source.id
                ),
            ));
        }
        let name = selector.name.as_str();
        let mut matches: Vec<Found> = Vec::new();
        for record in records(&unpack(&path)?, source, Some(name)) {
            let record = record?;
            let fits = if exact {
                record.name == name
            } else {
                record.mentions(name)
            };
            if fits && record.satisfies(source.ecosystem, selector.version.as_ref()) {
                matches.push(Found {
                    sha256: record.checksum.sha256(),
                    detail: record.into_detail(source, &page.repository),
                });
            }
        }
        matches.sort_by(|one, other| one.detail.candidate.cmp(&other.detail.candidate));
        matches.dedup_by(|one, other| one.detail.candidate == other.detail.candidate);
        found.append(&mut matches);
    }
    Ok(found)
}

/// Whether the lists of a set are the ones that were checked.
fn is_intact(directory: &Path, snapshot: &Snapshot) -> bool {
    snapshot.pages.iter().all(|page| {
        let found = Digest::of_file(&directory.join(&page.file_name));
        found.is_ok_and(|found| found == page.sha256)
    })
}

fn keyring_digest(source: &SourceDescriptor) -> io::Result<Digest> {
    Digest::of_file(&source.keyring)
}

fn unpack(path: &Path) -> Result<String, SourceFailure> {
    let file = File::open(path).map_err(local)?;
    let mut text = String::new();
    let read = MultiGzDecoder::new(io::BufReader::new(file))
        .take(LARGEST_LIST + 1)
        .read_to_string(&mut text);
    match read {
        Ok(size) if size as u64 <= LARGEST_LIST => Ok(text),
        _ => Err(failure(
            SourceProblem::Incomplete,
            "a package list cannot be unpacked".to_owned(),
        )),
    }
}

fn failure(code: SourceProblem, message: String) -> SourceFailure {
    SourceFailure { code, message }
}

fn local(error: io::Error) -> SourceFailure {
    failure(
        SourceProblem::Local,
        format!("Scud cannot use its own files or programs: {error}"),
    )
}
