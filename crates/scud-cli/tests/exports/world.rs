//! A package manager for the roots of the stand-in runtime. It knows a few packages, who needs
//! whom, and which files they have. The programs are real scripts of this machine.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs, iter,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::{
        Arc, RwLock,
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
    },
};

use scud_core::{
    Action, ActionCause, Artifact, AuthorizedPlan, Backend, BackendFailure, BackendId, Blocker,
    BlockerCode, Capability, ChangeRequest, CheckpointId, Completion, Component, Digest, Effect,
    Ending, EntryPoints, EnvironmentRecord, EnvironmentState, Evidence, Impact, Inputs,
    InstallReason, InstalledPackage, Leftovers, Lookup, Owner, PackageCandidate, PackageChange,
    PackageDetail, PackageIndex, PackageRequest, Plan, Proposal, Recovery, SignatureVerdict,
    Target, Timestamp, Userland, UserlandRepository,
};
use scud_runtime::{PackageManager, Roots};
use scud_store::EnvironmentRegistry;

use crate::{Packages, StandIn};

type Result<T> = std::result::Result<T, BackendFailure>;
type Progress<'p> = &'p mut dyn FnMut(&str);

/// What goes wrong in a change that has begun.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Accident {
    /// Scud is killed before a package changes.
    Killed,
    /// The machine stops after the first package.
    Halfway,
    /// The package manager ends with an error when the packages are there.
    Failed,
    /// Scud is killed while it brings its own records up to date afterwards.
    KilledLater,
}

/// One package that every root can install.
#[derive(Clone, Default)]
pub struct Offer {
    pub needs: Vec<&'static str>,
    /// The commands, each with the script that it is.
    pub commands: Vec<(&'static str, String)>,
    pub desktop_files: Vec<(&'static str, String)>,
    pub icons: Vec<(&'static str, Vec<u8>)>,
}

pub struct World {
    id: BackendId,
    /// Holds the files of every root.
    pub directory: PathBuf,
    registry: EnvironmentRegistry,
    pub offers: RwLock<BTreeMap<&'static str, Offer>>,
    runtime: Arc<StandIn>,
    records: PathBuf,
    uid: u32,
    /// The packages of each root beside dpkg.
    installed: Packages,
    pub version: RwLock<String>,
    pub applied: Arc<AtomicUsize>,
    /// How often somebody has asked for the packages between the check of the files and the
    /// change.
    pub looks: Arc<AtomicUsize>,
    is_verified: AtomicBool,
    /// The next change ends with an error and changes nothing.
    pub fails: AtomicBool,
    /// The next change begins and ends like this, and leaves its environment unfinished.
    pub accident: RwLock<Option<Accident>>,
    /// The operations that a repair does not finish.
    pub leaves_open: RwLock<Vec<String>>,
    /// The operations in this directory cannot be written any more after the next change.
    pub full: RwLock<Option<PathBuf>>,
    /// The step, `verify` or `apply`, that is refused before anything is changed.
    pub refuses: RwLock<Option<&'static str>>,
    /// It does not say who needs whom.
    pub is_silent: AtomicBool,
    /// The digest of the keyring that every root trusts for its suite `noble`.
    pub keys: RwLock<Option<Digest>>,
}

fn registry(records: &Path, uid: u32) -> EnvironmentRegistry {
    EnvironmentRegistry::new(records, Owner::User { uid }, "test")
}

impl World {
    /// What the package backends of real roots use.
    fn roots(&self) -> Roots<'_> {
        Roots::new(
            &*self.runtime,
            registry(&self.records, self.uid),
            PackageManager::Apt,
        )
    }

    /// `directory` holds the files of the roots, and `records` what Scud knows about them.
    pub fn new(directory: PathBuf, records: PathBuf, uid: u32, runtime: Arc<StandIn>) -> Self {
        let installed = runtime.held().packages.clone();
        Self {
            id: "apt".parse().unwrap(),
            directory,
            registry: registry(&records, uid),
            offers: RwLock::default(),
            installed,
            runtime,
            records,
            uid,
            version: "1.0-1".to_owned().into(),
            applied: Arc::default(),
            looks: Arc::default(),
            is_verified: AtomicBool::new(false),
            fails: AtomicBool::new(false),
            accident: RwLock::default(),
            leaves_open: RwLock::default(),
            full: RwLock::default(),
            refuses: RwLock::default(),
            is_silent: AtomicBool::new(false),
            keys: RwLock::default(),
        }
    }

    pub fn offer(&self, name: &'static str, offer: Offer) {
        self.offers.write().unwrap().insert(name, offer);
    }

    fn key(target: &Target) -> String {
        let identity = target.identity();
        let generation = identity.generation.map_or(0, |generation| generation.0);
        let id = identity.environment_id.as_str();
        format!("scud-{}-g{generation}", id.trim_start_matches("env-"))
    }

    fn package(&self, name: &str, reason: InstallReason) -> InstalledPackage {
        InstalledPackage {
            name: name.to_owned(),
            arch: "amd64".to_owned(),
            version_raw: self.version.read().unwrap().clone(),
            reason,
            incomplete: None,
        }
    }

    /// The place of a file on this machine. It is the same for every generation, as in a root.
    fn place(&self, target: &Target, path: &str) -> String {
        let root = self
            .directory
            .join(target.identity().environment_id.as_str());
        format!("{}{path}", root.display())
    }

    /// Changes the packages without Scud.
    pub fn outside(&self, key: &str, name: &str, install: bool) {
        let mut all = self.installed.write().unwrap();
        let packages = all.entry(key.replace("env-", "scud-")).or_default();
        packages.retain(|package| package.name != name);
        if install {
            packages.push(self.package(name, InstallReason::Explicit));
        }
    }

    fn write(&self, target: &Target, name: &str) {
        let offers = self.offers.read().unwrap();
        let offer = &offers[name];
        for (path, text) in offer.commands.iter().chain(&offer.desktop_files) {
            let place = PathBuf::from(self.place(target, path));
            fs::create_dir_all(place.parent().unwrap()).unwrap();
            fs::write(&place, text).unwrap();
            fs::set_permissions(&place, fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
}

impl Backend for World {
    fn id(&self) -> &BackendId {
        &self.id
    }

    fn environments(&self) -> Result<Vec<EnvironmentRecord>> {
        let snapshot = self.registry.read();
        let views = snapshot.map_err(|_| BackendFailure::Unavailable)?.views();
        let views = views.into_iter();
        let usable = views.filter(|view| view.environment.current.is_some() && view.name.is_some());
        Ok(usable
            .map(|view| {
                let identity = view.identity();
                EnvironmentRecord {
                    environment_id: identity.environment_id,
                    name: identity.name,
                    owner: identity.owner,
                    generation: identity.generation,
                    sources: BTreeSet::from(["ubuntu".parse().unwrap()]),
                    userland: Some(Userland {
                        distribution: "ubuntu".to_owned(),
                        release: "24.04".to_owned(),
                        arch: "amd64".to_owned(),
                        repositories: vec![UserlandRepository {
                            suites: vec!["noble".to_owned()],
                            components: vec!["main".to_owned()],
                            keyring_sha256: self.keys.read().unwrap().clone(),
                        }],
                    }),
                    state: Some(view.state),
                    shares: view.environment.root().shares.clone(),
                }
            })
            .collect())
    }

    fn capabilities(&self, _target: &Target) -> Result<BTreeSet<Capability>> {
        let mut all = BTreeSet::from([
            Capability::Inventory,
            Capability::Info,
            Capability::Prepare,
            Capability::Verify,
            Capability::Apply,
            Capability::EntryPoints,
            Capability::Refresh,
            Capability::Recovery,
            Capability::Reconcile,
        ]);
        if !self.is_silent.load(Relaxed) {
            all.insert(Capability::Dependents);
        }
        Ok(all)
    }

    fn inventory(&self, target: &Target, _: Progress) -> Result<Vec<InstalledPackage>> {
        self.looks
            .fetch_add(self.is_verified.load(Relaxed).into(), Relaxed);
        let all = self.installed.read().unwrap();
        let base = vec![InstalledPackage {
            version_raw: "1.22.6ubuntu6.5".to_owned(),
            ..self.package("dpkg", InstallReason::Explicit)
        }];
        let own = all.get(&Self::key(target)).cloned().unwrap_or_default();
        Ok(base.into_iter().chain(own).collect())
    }

    fn dependents(&self, target: &Target, _: Progress) -> Result<BTreeMap<String, Vec<String>>> {
        let installed = self.inventory(target, &mut |_| {})?;
        let offers = self.offers.read().unwrap();
        let needs = |package: &InstalledPackage, name: &str| {
            let offer = offers.get(package.name.as_str());
            offer.is_some_and(|offer| offer.needs.contains(&name))
        };
        Ok(installed
            .iter()
            .map(|one| {
                let own = installed.iter().filter(|other| needs(other, &one.name));
                (one.name.clone(), own.map(|own| own.name.clone()).collect())
            })
            .collect())
    }

    fn entry_points(
        &self,
        target: &Target,
        package: &InstalledPackage,
        _: Progress,
    ) -> Result<EntryPoints> {
        let is_now = |now: &mut Accident| *now == Accident::KilledLater;
        let accident = self.accident.write().unwrap().take_if(is_now);
        assert!(accident.is_none(), "Scud was killed");
        let offers = self.offers.read().unwrap();
        let offer = &offers[package.name.as_str()];
        let places = |paths: Vec<&'static str>| -> Vec<String> {
            paths.iter().map(|path| self.place(target, path)).collect()
        };
        Ok(EntryPoints {
            commands: places(offer.commands.iter().map(|(path, _)| *path).collect()),
            desktop_files: places(offer.desktop_files.iter().map(|(path, _)| *path).collect()),
            icons: offer
                .icons
                .iter()
                .map(|(path, _)| (*path).to_owned())
                .collect(),
        })
    }

    fn read_entry(&self, _: &Target, path: &str, limit: u32, _: Progress) -> Result<Vec<u8>> {
        let offers = self.offers.read().unwrap();
        let mut icons = offers.values().flat_map(|offer| &offer.icons);
        let bytes = match icons.find(|(icon, _)| *icon == path) {
            Some((_, bytes)) => bytes.clone(),
            None => fs::read(path).unwrap(),
        };
        match bytes.len() <= limit as usize {
            true => Ok(bytes),
            false => Err(BackendFailure::Unsupported),
        }
    }

    fn search(
        &self,
        _: &Target,
        _: &PackageRequest,
        _: Progress,
    ) -> Result<Lookup<PackageCandidate>> {
        Err(BackendFailure::Unsupported)
    }

    fn info(
        &self,
        _: &Target,
        request: &PackageRequest,
        _: Progress,
    ) -> Result<Lookup<PackageDetail>> {
        let offers = self.offers.read().unwrap();
        let found = offers.contains_key(request.name.as_str());
        let detail = PackageDetail {
            candidate: PackageCandidate {
                name: request.name.to_string(),
                source_id: "ubuntu".parse().unwrap(),
                repository: "noble".to_owned(),
                version_raw: self.version.read().unwrap().clone(),
                arch: "amd64".to_owned(),
                description: None,
            },
            url: None,
            licenses: None,
            download_size_raw: None,
            installed_size_raw: None,
            raw: None,
        };
        Ok(Lookup {
            found: found.then_some(detail).into_iter().collect(),
            indexes: Vec::new(),
        })
    }

    fn refresh(&self, _: &Target, _: Progress) -> Result<Vec<PackageIndex>> {
        Ok(Vec::new())
    }

    fn prepare(&self, target: &Target, change: &PackageChange, _: Progress) -> Result<Proposal> {
        let installed = self.inventory(target, &mut |_| {})?;
        let has = |name: &str| installed.iter().find(|package| package.name == name);
        let offers = self.offers.read().unwrap();
        let version = self.version.read().unwrap().clone();
        let mut proposal = Proposal {
            inputs: Inputs {
                authority: BTreeMap::new(),
                installed: Digest::of_inventory(&installed),
                package_lists: BTreeMap::new(),
            },
            nothing_to_do: false,
            actions: Vec::new(),
            trust: Vec::new(),
            blockers: Vec::new(),
            requires_root: false,
            impact: Impact::default(),
            leftovers: None,
            synchronizes: false,
            remarks: Vec::new(),
            left_open: Vec::new(),
            indexes: Vec::new(),
        };
        let mut add = |name: &str, cause: ActionCause| {
            let before = has(name).map(|package| package.version_raw.clone());
            if before.as_ref() == Some(&version) {
                return;
            }
            let requested = cause != ActionCause::Dependency;
            proposal.actions.push(Action {
                effect: match before {
                    Some(_) => Effect::Upgrade,
                    None => Effect::Install,
                },
                cause,
                name: name.to_owned(),
                arch: "amd64".to_owned(),
                before_version_raw: before,
                after_version_raw: Some(version.clone()),
                reason: has(name).map_or(InstallReason::of_new(requested), |known| known.reason),
                artifact: Some(Artifact {
                    source_id: "ubuntu".parse().unwrap(),
                    repository: "noble".to_owned(),
                    file_name: format!("{name}.deb"),
                    sha256: Digest::of(name),
                }),
            });
        };
        match change {
            PackageChange::Install(wanted) => {
                for name in &offers[wanted.name.as_str()].needs {
                    add(name, ActionCause::Dependency);
                }
                add(&wanted.name, ActionCause::Requested);
            }
            PackageChange::Update => {
                for package in installed.iter().filter(|one| one.name != "dpkg") {
                    add(&package.name, ActionCause::Update);
                }
            }
            PackageChange::Repair(open) => {
                let left = self.leaves_open.read().unwrap();
                proposal.left_open.clone_from(&left);
                let planned = open.iter().flat_map(|one| &one.plan.proposal.actions);
                proposal.actions = planned
                    .map(|action| Action {
                        effect: match has(&action.name) {
                            Some(package) if package.version_raw == version => Effect::Reinstall,
                            Some(_) => Effect::Upgrade,
                            None => Effect::Install,
                        },
                        cause: ActionCause::Repair,
                        before_version_raw: has(&action.name).map(|one| one.version_raw.clone()),
                        ..action.clone()
                    })
                    .map(|action| (action.name.clone(), action))
                    .collect::<BTreeMap<_, _>>()
                    .into_values()
                    .collect();
            }
            PackageChange::Remove(name) => {
                let found = has(name.as_str()).ok_or(BackendFailure::Unsupported)?;
                let graph = self.dependents(target, &mut |_| {})?;
                for other in &graph[name.as_str()] {
                    proposal.blockers.push(Blocker {
                        code: BlockerCode::RequiredBy,
                        message: format!("{other} needs {name}"),
                    });
                }
                proposal.actions.push(Action {
                    effect: Effect::Remove,
                    cause: ActionCause::Requested,
                    name: name.to_string(),
                    arch: "amd64".to_owned(),
                    before_version_raw: Some(found.version_raw.clone()),
                    after_version_raw: None,
                    reason: found.reason,
                    artifact: None,
                });
                proposal.leftovers = Some(Leftovers {
                    unneeded: Some(Vec::new()),
                    kept_configuration: Some(vec![format!("/etc/{name}.conf")]),
                });
            }
        }
        proposal.nothing_to_do = proposal.actions.is_empty();
        Ok(proposal)
    }

    fn ending(&self, _: &Target, _: &str) -> Result<Ending> {
        Ok(Ending::Started)
    }

    fn settle(&self, progress: Progress) -> Result<()> {
        let installed = |root: &scud_runtime::Root, _: Progress| {
            let all = self.installed.read().unwrap();
            Ok(all.get(&root.record.root).cloned().unwrap_or_default())
        };
        self.roots().settle(progress, installed, |_, _| Ok(true))
    }

    fn recovery(&self, target: &Target, progress: Progress) -> Result<Recovery> {
        self.roots().recovery(target.identity(), progress)
    }

    fn checkpoint(
        &self,
        target: &Target,
        plan: &Plan,
        taken_at: Timestamp,
        progress: Progress,
    ) -> Result<Recovery> {
        let roots = self.roots();
        roots.checkpoint(target.identity(), plan, taken_at, progress)
    }

    fn settle_checkpoint(
        &self,
        target: &Target,
        id: &CheckpointId,
        used: bool,
    ) -> Result<Vec<String>> {
        let roots = self.roots();
        roots.settle_checkpoint(target.identity(), id, used)
    }

    fn verify(&self, _: &Target, plan: &Plan, _: Progress) -> Result<Vec<Evidence>> {
        if *self.refuses.read().unwrap() == Some("verify") {
            return Err(BackendFailure::VerificationFailed);
        }
        self.is_verified.store(true, Relaxed);
        self.looks.store(0, Relaxed);
        let actions = plan.proposal.actions.iter();
        Ok(actions
            .filter_map(|action| action.artifact.as_ref())
            .map(|artifact| Evidence {
                file_name: artifact.file_name.clone(),
                sha256: artifact.sha256.clone(),
                signature: SignatureVerdict::TrustedRelease,
            })
            .collect())
    }

    fn apply(
        &self,
        target: &Target,
        plan: &AuthorizedPlan,
        operation: &str,
        _: Progress,
    ) -> Result<Completion> {
        if *self.refuses.read().unwrap() == Some("apply") {
            return Err(BackendFailure::Stale(vec![Component::Proposal]));
        }
        self.is_verified.store(false, Relaxed);
        self.applied.fetch_add(1, Relaxed);
        if self.fails.swap(false, Relaxed) {
            return Err(BackendFailure::Unknown(scud_core::StateCode::new("failed")));
        }
        let accident = match *self.accident.read().unwrap() {
            Some(Accident::KilledLater) => None,
            now => now,
        };
        let is_repair = plan.plan().change == ChangeRequest::Repair;
        if accident.is_some() || is_repair {
            *self.accident.write().unwrap() = None;
            let snapshot = self.registry.read().unwrap();
            let id = &target.identity().environment_id;
            let mut views = snapshot.views().into_iter();
            let view = views.find(|view| view.environment.environment_id == *id);
            let lock = self.registry.claim(&view.unwrap().identity()).unwrap();
            let end = match accident {
                Some(Accident::Killed | Accident::Halfway) => None,
                Some(_) => Some(EnvironmentState::NeedsRepair),
                None => Some(EnvironmentState::Ready),
            };
            for state in iter::once(EnvironmentState::Updating).chain(end) {
                self.registry.advance(&lock, state).unwrap();
            }
        }
        if accident == Some(Accident::Killed) {
            // Unwinding drops every lock, as the end of a process does.
            panic!("Scud was killed");
        }
        for action in &plan.plan().proposal.actions {
            let mut all = self.installed.write().unwrap();
            let packages = all.entry(Self::key(target)).or_default();
            packages.retain(|package| package.name != action.name);
            if action.after_version_raw.is_some() {
                packages.push(self.package(&action.name, action.reason));
                drop(all);
                self.write(target, &action.name);
            }
            assert!(accident != Some(Accident::Halfway), "the power failed");
        }
        if let Some(records) = self.full.write().unwrap().take() {
            // Nobody can make this file any more.
            fs::create_dir(records.join(format!("{operation}.json.new"))).unwrap();
        }
        if accident == Some(Accident::Failed) {
            return Err(BackendFailure::Unknown(scud_core::StateCode::new("failed")));
        }
        Ok(Completion {
            succeeded: true,
            messages: Vec::new(),
            failed_steps: Vec::new(),
            new_configuration: Vec::new(),
        })
    }
}
