//! Reads and changes the native packages of an Arch system through pacman's command line.
//!
//! Every method but `refresh`, `verify` and `apply` only looks and takes no lock. Only the update
//! of the whole system changes pacman's own package lists. `docs/decisions/scud-nat-001.md` says
//! why it does not link libalpm, `docs/decisions/scud-nat-005.md` how it plans and applies a
//! change, and `docs/decisions/scud-nat-008.md` how it updates the system.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, ErrorKind},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use scud_core::{
    AuthorizedPlan, Backend, BackendFailure, BackendId, Capability, Completion, Ending,
    EnvironmentRecord, Evidence, Examination, InstallReason, InstalledPackage, Lookup, NativeLock,
    Owner, PackageCandidate, PackageChange, PackageDetail, PackageIndex, PackageName,
    PackageRequest, Plan, Proposal, RawRecord, Relation, RepositoryName, SourceId, Target,
};

mod change;
mod command;
mod dialogue;
mod log;
mod repair;
mod sync;

use command::{Programs, Progress, Record, malformed, read_failure, unknown};

/// The release whose replies this adapter was tested with. Another one may print other text.
const SUPPORTED_MAJOR_VERSION: &str = "7";

pub struct PacmanBackend {
    id: BackendId,
    source: SourceId,
    programs: Programs,
    /// Where the package lists for an update are kept.
    lists: PathBuf,
}

impl Default for PacmanBackend {
    /// The host's own pacman.
    fn default() -> Self {
        Self::new("/usr/bin", "/etc/pacman.conf", "/var/lib/scud/lists")
    }
}

/// One match of a search, before its details are read.
struct Match<'t> {
    repository: &'t str,
    name: &'t str,
    version: &'t str,
}

impl PacmanBackend {
    /// `programs` holds `pacman`, `pacman-conf` and `vercmp`, and `unshare` for users other than
    /// root. `lists` is a directory of Scud's own for fetched package lists.
    pub fn new(
        programs: impl Into<PathBuf>,
        config: impl Into<PathBuf>,
        lists: impl Into<PathBuf>,
    ) -> Self {
        Self {
            id: "pacman".parse().expect("a valid identifier"),
            source: "arch".parse().expect("a valid identifier"),
            programs: Programs {
                directory: programs.into(),
                config: config.into(),
            },
            lists: lists.into(),
        }
    }

    /// pacman's database directory. Every query needs it first: where the installed database is
    /// missing or has no version yet, pacman creates one, even for a search.
    fn database(&self, progress: Progress) -> Result<PathBuf, BackendFailure> {
        let path = self.programs.configuration(&["DBPath"], progress)?;
        let database = PathBuf::from(path.trim_end_matches('\n'));
        let version = database.join("local/ALPM_DB_VERSION");
        fs::metadata(version).map_err(|error| read_failure(error.kind()))?;
        Ok(database)
    }

    /// The installed packages while nobody is changing them. Half of a running transaction is not
    /// a state that anybody asked for.
    fn settled_inventory(
        &self,
        database: &Path,
        progress: Progress,
    ) -> Result<Vec<InstalledPackage>, BackendFailure> {
        let lock = database.join("db.lck");
        let packages = self.installed_packages(database, progress);
        if lock.exists() {
            progress(&match is_held(&lock) {
                Some(false) => left_behind(&lock),
                _ => format!(
                    "pacman's lock file {} exists. Another program is changing the packages, or \
                     one was interrupted.",
                    lock.display()
                ),
            });
            return Err(BackendFailure::Busy);
        }
        packages
    }

    /// The installed packages, whoever holds the lock.
    fn installed_packages(
        &self,
        database: &Path,
        progress: Progress,
    ) -> Result<Vec<InstalledPackage>, BackendFailure> {
        let before = installed_state(database)?;
        let damaged = damaged(database)?;
        if !damaged.is_empty() {
            return Err(BackendFailure::Damaged(damaged));
        }
        let reply = self.programs.pacman(["-Qi"])?;
        if installed_state(database)? != before {
            progress("Another program changed the installed packages in the meantime.");
            return Err(BackendFailure::Busy);
        }
        // The record itself has the reason `Unknown` then.
        let text = reply
            .ignoring("error: unknown install reason for package ")
            .complete(progress)?;
        let packages = Record::parse_all(&text)?
            .iter()
            .map(|record| {
                Ok(InstalledPackage {
                    name: record.required("Name")?.to_owned(),
                    arch: record.required("Architecture")?.to_owned(),
                    version_raw: record.required("Version")?.to_owned(),
                    reason: match record.known("Install Reason") {
                        Some("Explicitly installed") => InstallReason::Explicit,
                        Some("Installed as a dependency for another package") => {
                            InstallReason::Dependency
                        }
                        _ => InstallReason::Unknown,
                    },
                    incomplete: None,
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        // pacman is a package itself, so a database without packages is not a real host's.
        if packages.is_empty() || packages.len() != before.1 {
            return Err(unknown("incomplete-installed-database"));
        }
        Ok(packages)
    }

    /// The local package lists that pacman searches for the request, in its own order. pacman
    /// gives a downloaded list the date at which the server published it.
    fn indexes(
        &self,
        request: &PackageRequest,
        progress: Progress,
    ) -> Result<Vec<PackageIndex>, BackendFailure> {
        let database = self.database(progress)?;
        let mut indexes = Vec::new();
        let names = self.programs.configuration(&["--repo-list"], progress)?;
        let mut unsearched = false;
        for name in names.lines() {
            let repository: RepositoryName = name.parse().map_err(|_| malformed())?;
            if request
                .repository
                .as_ref()
                .is_some_and(|wanted| *wanted != repository)
            {
                continue;
            }
            let usage = self
                .programs
                .configuration(&["--repo", name, "Usage"], progress)?;
            if !usage.lines().any(|use_| matches!(use_, "All" | "Search")) {
                progress(&format!(
                    "pacman's configuration excludes `{name}` from searches."
                ));
                unsearched = true;
                continue;
            }
            let list = database.join("sync").join(format!("{repository}.db"));
            let published_at = match fs::metadata(list).and_then(|list| list.modified()) {
                Ok(time) => Some(time.into()),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                Err(error) => return Err(read_failure(error.kind())),
            };
            indexes.push(PackageIndex {
                source_id: self.source.clone(),
                repository: repository.into(),
                published_at,
            });
        }
        // Nothing is known about a repository that pacman skips, so it has no "not found".
        if indexes.is_empty() && unsearched {
            return Err(BackendFailure::Unsupported);
        }
        if !indexes.is_empty() && indexes.iter().all(|index| index.published_at.is_none()) {
            progress(
                "pacman has no package lists yet. `scud sources refresh` and `scud update` \
                 bring them.",
            );
            return Err(BackendFailure::Unavailable);
        }
        Ok(indexes)
    }

    /// Finds candidates with pacman's search and reads the full record of each.
    fn lookup(
        &self,
        request: &PackageRequest,
        pattern: &str,
        fits: impl Fn(&Match) -> bool,
        progress: Progress,
    ) -> Result<Lookup<PackageDetail>, BackendFailure> {
        let indexes = self.indexes(request, progress)?;
        let text = self
            .programs
            .pacman(["-Ss", "--", pattern])?
            .matches(progress)?;
        let mut matches = Vec::new();
        // Each match has a header and an indented description.
        for header in text.lines().filter(|line| !line.starts_with(' ')) {
            let found = parse_header(header).ok_or_else(malformed)?;
            let wanted = indexes
                .iter()
                .any(|index| index.repository == found.repository)
                && fits(&found);
            if wanted && self.satisfies(found.version, request)? {
                matches.push(found);
            }
        }
        if matches.is_empty() {
            return Ok(Lookup {
                found: Vec::new(),
                indexes,
            });
        }

        let targets = matches
            .iter()
            .map(|found| format!("{}/{}", found.repository, found.name));
        let options = ["-Si", "--"].map(str::to_owned);
        let text = self
            .programs
            .pacman(options.into_iter().chain(targets))?
            .complete(progress)?;
        let records = Record::parse_all(&text)?;
        if records.len() != matches.len() {
            return Err(unknown("incomplete-package-records"));
        }
        let mut found = Vec::new();
        for (wanted, record) in matches.iter().zip(&records) {
            let candidate = PackageCandidate {
                name: record.required("Name")?.to_owned(),
                source_id: self.source.clone(),
                repository: record.required("Repository")?.to_owned(),
                version_raw: record.required("Version")?.to_owned(),
                arch: record.required("Architecture")?.to_owned(),
                description: record.known("Description").map(str::to_owned),
            };
            // The lists may have been replaced between the two queries.
            if (wanted.name, wanted.repository, wanted.version)
                != (
                    &candidate.name,
                    &candidate.repository,
                    &candidate.version_raw,
                )
            {
                return Err(unknown("inconsistent-package-records"));
            }
            found.push(PackageDetail {
                candidate,
                url: record.known("URL").map(str::to_owned),
                licenses: record
                    .known("Licenses")
                    .map(|names| names.split("  ").map(str::to_owned).collect()),
                download_size_raw: record.size("Download Size"),
                installed_size_raw: record.size("Installed Size"),
                raw: Some(RawRecord {
                    adapter: self.id.clone(),
                    format: "pacman-si-7".to_owned(),
                    text: record.text.to_owned(),
                }),
            });
        }
        Ok(Lookup { found, indexes })
    }

    fn satisfies(&self, version: &str, request: &PackageRequest) -> Result<bool, BackendFailure> {
        let Some(constraint) = &request.version else {
            return Ok(true);
        };
        let order = self
            .programs
            .compare_versions(version, &constraint.version)?;
        Ok(match constraint.relation {
            Relation::Equal => order.is_eq(),
            Relation::AtLeast => order.is_ge(),
            Relation::AtMost => order.is_le(),
            Relation::Newer => order.is_gt(),
            Relation::Older => order.is_lt(),
        })
    }
}

/// Splits `extra/jq 1.8.1-1 (group) [installed]`. What follows the version is for people.
fn parse_header(line: &str) -> Option<Match<'_>> {
    let mut words = line.split(' ');
    let (repository, name) = words.next()?.split_once('/')?;
    repository.parse::<RepositoryName>().ok()?;
    name.parse::<PackageName>().ok()?;
    let version = words.next().filter(|version| !version.is_empty())?;
    Some(Match {
        repository,
        name,
        version,
    })
}

/// A regular expression that matches the name literally. Only `.` and `+` are special in it.
fn literal(name: &PackageName) -> String {
    name.as_str().replace('.', "[.]").replace('+', "[+]")
}

/// The records of installed packages that have nothing in them. pacman makes the directory of a
/// package before its files and writes down what it is only after them, and synchronizes neither.
/// It then lists such a package without an architecture, as if nothing had happened.
fn damaged(database: &Path) -> Result<Vec<String>, BackendFailure> {
    let read = || {
        let mut found = Vec::new();
        for entry in fs::read_dir(database.join("local"))? {
            let entry = entry?;
            let has_contents = |file: &str| {
                let file = fs::metadata(entry.path().join(file));
                file.is_ok_and(|file| file.len() > 0)
            };
            if entry.file_type()?.is_dir() && !has_contents("desc") {
                found.push(entry.file_name().to_string_lossy().into_owned());
            }
        }
        found.sort();
        Ok(found)
    };
    read().map_err(|error: io::Error| read_failure(error.kind()))
}

/// Whether a running program has pacman's lock file open, as every program with libalpm does while
/// it holds the lock. `None` when one of them could not be asked, which needs root.
fn is_held(lock: &Path) -> Option<bool> {
    let lock = fs::metadata(lock).ok()?;
    let mut all_asked = true;
    for process in fs::read_dir("/proc").ok()?.flatten() {
        let name = process.file_name();
        if !name.as_encoded_bytes().iter().all(u8::is_ascii_digit) {
            continue;
        }
        match fs::read_dir(process.path().join("fd")) {
            Ok(files) => {
                let mut files = files
                    .flatten()
                    .filter_map(|file| fs::metadata(file.path()).ok());
                if files.any(|file| (file.dev(), file.ino()) == (lock.dev(), lock.ino())) {
                    return Some(true);
                }
            }
            // It has ended in the meantime.
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(_) => all_asked = false,
        }
    }
    all_asked.then_some(false)
}

/// What to do about a lock that nobody has. That is for people: another machine or container may
/// share these packages.
fn left_behind(lock: &Path) -> String {
    format!(
        "pacman's lock file {} was left behind: no running program has it. Scud never removes it. \
         Make sure that nothing changes the packages, then remove it as an administrator",
        lock.display()
    )
}

/// The state of the installed database that every transaction changes.
fn installed_state(database: &Path) -> Result<(SystemTime, usize), BackendFailure> {
    let local = database.join("local");
    let read = || {
        let modified = fs::metadata(&local)?.modified()?;
        let mut entries = 0;
        for entry in fs::read_dir(&local)? {
            entries += usize::from(entry?.file_type()?.is_dir());
        }
        Ok((modified, entries))
    };
    read().map_err(|error: std::io::Error| read_failure(error.kind()))
}

/// The processes of a program that this user can see.
fn processes(name: &str) -> io::Result<Vec<u32>> {
    let mut found = Vec::new();
    for entry in fs::read_dir("/proc")? {
        let entry = entry?;
        let Some(id) = entry.file_name().to_str().and_then(|id| id.parse().ok()) else {
            continue;
        };
        // One that has ended in the meantime has no name any more.
        let own = fs::read_to_string(entry.path().join("comm"));
        if own.is_ok_and(|own| own.trim_end() == name) {
            found.push(id);
        }
    }
    found.sort_unstable();
    Ok(found)
}

/// When the machine was started.
fn started_at() -> Option<SystemTime> {
    let text = fs::read_to_string("/proc/stat").ok()?;
    let seconds = text.lines().find_map(|line| line.strip_prefix("btime "))?;
    Some(UNIX_EPOCH + Duration::from_secs(seconds.trim().parse().ok()?))
}

impl Backend for PacmanBackend {
    fn id(&self) -> &BackendId {
        &self.id
    }

    fn environments(&self) -> Result<Vec<EnvironmentRecord>, BackendFailure> {
        if !self.programs.is_installed() {
            return Ok(Vec::new());
        }
        Ok(vec![EnvironmentRecord {
            userland: None,
            state: None,
            shares: Vec::new(),
            environment_id: "native".parse().expect("a valid identifier"),
            name: "Native packages".to_owned(),
            owner: Owner::System,
            // pacman keeps no counter.
            generation: None,
            sources: BTreeSet::from([self.source.clone()]),
        }])
    }

    fn capabilities(&self, _target: &Target) -> Result<BTreeSet<Capability>, BackendFailure> {
        let version = self.programs.version()?;
        if version.split('.').next() != Some(SUPPORTED_MAJOR_VERSION) {
            return Err(unknown("unsupported-pacman-version"));
        }
        Ok(BTreeSet::from([
            Capability::Inventory,
            Capability::Search,
            Capability::Info,
            Capability::Refresh,
            Capability::Prepare,
            Capability::Verify,
            Capability::Apply,
            Capability::Reconcile,
            Capability::Dependents,
        ]))
    }

    fn inventory(
        &self,
        _target: &Target,
        progress: &mut dyn FnMut(&str),
    ) -> Result<Vec<InstalledPackage>, BackendFailure> {
        let database = self.database(progress)?;
        self.settled_inventory(&database, progress)
    }

    fn dependents(
        &self,
        _target: &Target,
        progress: &mut dyn FnMut(&str),
    ) -> Result<BTreeMap<String, Vec<String>>, BackendFailure> {
        self.database(progress)?;
        let text = self.programs.pacman(["-Qi"])?.complete(progress)?;
        let records = Record::parse_all(&text)?;
        let found = records.iter().map(|record| {
            // pacman has already resolved the names that a package provides.
            let own = record.known("Required By").unwrap_or_default();
            let own = own.split_whitespace().map(str::to_owned).collect();
            Ok((record.required("Name")?.to_owned(), own))
        });
        found.collect()
    }

    /// pacman keeps no origin. It counts a package as its repositories' own while one of them has
    /// its name.
    fn installed_from(
        &self,
        _target: &Target,
        source: &SourceId,
        progress: &mut dyn FnMut(&str),
    ) -> Result<BTreeSet<String>, BackendFailure> {
        if *source != self.source {
            return Err(BackendFailure::Unsupported);
        }
        self.database(progress)?;
        // Without a match, pacman ends like a search.
        let names = self.programs.pacman(["-Qqn"])?.matches(progress)?;
        Ok(names.lines().map(str::to_owned).collect())
    }

    fn search(
        &self,
        _target: &Target,
        request: &PackageRequest,
        progress: &mut dyn FnMut(&str),
    ) -> Result<Lookup<PackageCandidate>, BackendFailure> {
        let lookup = self.lookup(request, &literal(&request.name), |_| true, progress)?;
        Ok(Lookup {
            found: lookup
                .found
                .into_iter()
                .map(|detail| detail.candidate)
                .collect(),
            indexes: lookup.indexes,
        })
    }

    fn info(
        &self,
        _target: &Target,
        request: &PackageRequest,
        progress: &mut dyn FnMut(&str),
    ) -> Result<Lookup<PackageDetail>, BackendFailure> {
        // The search also covers descriptions and provided names, so compare the name itself.
        let pattern = format!("^{}$", literal(&request.name));
        let exact = |found: &Match| found.name == request.name.as_str();
        self.lookup(request, &pattern, exact, progress)
    }

    fn refresh(
        &self,
        _target: &Target,
        progress: &mut dyn FnMut(&str),
    ) -> Result<Vec<PackageIndex>, BackendFailure> {
        self.fetch_lists(progress)
    }

    fn prepare(
        &self,
        _target: &Target,
        change: &PackageChange,
        progress: &mut dyn FnMut(&str),
    ) -> Result<Proposal, BackendFailure> {
        let planned = match change {
            PackageChange::Install(candidate) => self.plan_install(candidate, progress),
            PackageChange::Remove(name) => self.plan_removal(name, progress),
            PackageChange::Update => self.plan_update(progress),
            PackageChange::Repair(open) => self.plan_repair(open, progress),
        };
        match planned {
            // Something moved while pacman was planning. There is no plan yet that could be old.
            Err(BackendFailure::Stale(_)) => Err(BackendFailure::Busy),
            planned => planned,
        }
    }

    fn verify(
        &self,
        _target: &Target,
        plan: &Plan,
        progress: &mut dyn FnMut(&str),
    ) -> Result<Vec<Evidence>, BackendFailure> {
        self.stage(plan, progress)
    }

    fn ending(&self, _target: &Target, operation_id: &str) -> Result<Ending, BackendFailure> {
        self.logged_ending(operation_id)
    }

    fn examine(&self, _target: &Target) -> Result<Examination, BackendFailure> {
        let mut quiet = |_: &str| {};
        let mut places = Vec::new();
        for directory in ["RootDir", "DBPath", "CacheDir"] {
            let answer = self.programs.configuration(&[directory], &mut quiet)?;
            // pacman keeps new packages in the first cache.
            places.extend(answer.lines().next().map(PathBuf::from));
        }
        let path = self.database(&mut quiet)?.join("db.lck");
        let locked_at = match fs::metadata(&path).and_then(|lock| lock.modified()) {
            Ok(time) => time,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                let lock = None;
                return Ok(Examination { lock, places });
            }
            Err(error) => return Err(read_failure(error.kind())),
        };
        let lock = NativeLock {
            path,
            processes: processes("pacman").map_err(|error| read_failure(error.kind()))?,
            predates_boot: started_at().is_some_and(|start| locked_at < start),
        };
        let lock = Some(lock);
        Ok(Examination { lock, places })
    }

    fn apply(
        &self,
        _target: &Target,
        plan: &AuthorizedPlan,
        operation_id: &str,
        progress: &mut dyn FnMut(&str),
    ) -> Result<Completion, BackendFailure> {
        self.commit(plan, operation_id, progress)
    }
}
