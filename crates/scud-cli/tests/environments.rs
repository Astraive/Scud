//! `scud env` over a stand-in for the container runtime, which records every call and can fail or
//! stop at any of them. What Podman really does is tested in `runtimes/oci-podman`.

mod exports;
mod placement;
mod repair;
mod rollback;
mod roots;

use std::{
    collections::BTreeMap,
    fs,
    os::fd::OwnedFd,
    os::unix::fs::{MetadataExt, PermissionsExt},
    panic,
    path::PathBuf,
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex, RwLock,
        atomic::{AtomicU64, Ordering::Relaxed},
    },
    thread,
    time::{Duration, UNIX_EPOCH},
};

use exports::world::World;
use scud_adapter_synthetic::SyntheticBackend;
use scud_cli::{Context, End, Foreign, Places, run};
use scud_core::{
    Backend, BaseImage, Digest, Envelope, EnvironmentError, HostKind, HostReport, IdMapping,
    ImageDigest, InstallReason, InstalledPackage, Owner, RuntimeProblem, RuntimeReport, Share,
    Status, StorageReport,
};
use scud_runtime::{
    ApprovedImages, Container, Cost, Finished, Program, RootImage, Runtime, Streams,
};
use scud_store::EnvironmentRegistry;
use serde_json::{Value, json};
use tempfile::TempDir;

const IMAGES: &str = include_str!("../../scud-runtime/images.json");

const SOURCES: &str = "Types: deb\nURIs: http://archive.ubuntu.com/ubuntu/\n\
    Suites: noble noble-updates noble-backports\nComponents: main universe restricted multiverse\n\
    Signed-By: /usr/share/keyrings/ubuntu-archive-keyring.gpg\n";

#[derive(Default)]
struct Held {
    calls: Vec<String>,
    /// Containers with their owner and state.
    containers: BTreeMap<String, (String, String)>,
    volumes: BTreeMap<String, String>,
    /// What each container sees of the user.
    shares: BTreeMap<String, Vec<Share>>,
    /// The call that fails, or stops the whole command.
    fails_at: Option<&'static str>,
    dies_at: Option<&'static str>,
    /// The only containers whose removal by force fails, and the images whose names begin so.
    stuck: Vec<String>,
    /// Somebody starts a container right before the runtime is told to remove it.
    starts_late: bool,
    /// Runs before a root is recorded as ready.
    before_promotion: Option<Box<dyn Fn() + Send>>,
    problems: Vec<RuntimeProblem>,
    /// What runs in every root.
    programs: Vec<String>,
    /// Where the directory that a root shares went, if something else has its name now.
    moved: Option<PathBuf>,
    /// Where the last program was started.
    started_in: String,
    /// What every root has at the place for the sockets of X servers.
    sockets: PathBuf,
    os_release: Option<&'static str>,
    /// The runtime does not say where it keeps its roots, or anything about them.
    is_silent: bool,
    /// Where it says that it keeps them.
    storage: Option<PathBuf>,
    sources: Option<String>,
    /// The packages of each root, which `world` changes.
    packages: Packages,
    /// Checkpoints with their owner, digest and packages.
    images: BTreeMap<String, (String, ImageDigest, Vec<InstalledPackage>)>,
    /// What there is too little of for a checkpoint.
    no_room: Option<&'static str>,
}

type Packages = Arc<RwLock<BTreeMap<String, Vec<InstalledPackage>>>>;

#[derive(Default)]
struct StandIn(Mutex<Held>);

impl Held {
    fn image(&self, digest: &ImageDigest, owner: &str) -> Option<&Vec<InstalledPackage>> {
        let found = self.images.values().find(|(_, own, _)| own == digest);
        found.map(|(found, _, packages)| {
            assert_eq!(found, owner);
            packages
        })
    }
}

impl StandIn {
    fn held(&self) -> std::sync::MutexGuard<'_, Held> {
        self.0.lock().unwrap()
    }

    fn call(&self, name: &str, detail: &str) -> Result<(), EnvironmentError> {
        let (fails, dies) = {
            let mut held = self.held();
            held.calls.push(format!("{name} {detail}"));
            (held.fails_at == Some(name), held.dies_at == Some(name))
        };
        if dies {
            // Unwinding drops every lock, as the end of a process does.
            panic::resume_unwind(Box::new("killed"));
        }
        match fails {
            true => Err(EnvironmentError::Runtime(format!("{name} failed"))),
            false => Ok(()),
        }
    }
}

impl Runtime for StandIn {
    fn backend(&self) -> scud_core::BackendId {
        "podman".parse().unwrap()
    }

    fn probe(&self) -> RuntimeReport {
        self.call("probe", "").unwrap();
        let place = self.held().storage.clone();
        let place = place.unwrap_or("/home/alice/.local/share/containers/storage".into());
        let is_silent = self.held().is_silent;
        RuntimeReport {
            backend: self.backend(),
            version: Some("4.9.3".to_owned()),
            oci_runtime: Some("crun 1.14.1".to_owned()),
            host: HostReport {
                uid: 1000,
                arch: std::env::consts::ARCH.to_owned(),
                kernel: "7.3.8".to_owned(),
                distribution: None,
                kind: HostKind::VirtualMachine,
                technology: Some("qemu".to_owned()),
            },
            mapping: Some(IdMapping {
                uids: 65_537,
                gids: 65_537,
            }),
            storage: (!is_silent).then(|| StorageReport {
                path: place.display().to_string(),
                driver: "overlay".to_owned(),
                filesystem: "extfs".to_owned(),
                available_bytes: 1 << 40,
                required_bytes: 1 << 31,
                available_inodes: Some(1_000_000),
                required_inodes: 50_000,
            }),
            problems: self.held().problems.clone(),
            cycle: None,
        }
    }

    fn acquire(
        &self,
        image: &BaseImage,
        _progress: &mut dyn FnMut(&str),
    ) -> Result<(), EnvironmentError> {
        self.call(
            "acquire",
            &format!("{}@{}", image.origin, image.manifest_digest),
        )
    }

    fn create(&self, container: &Container) -> Result<String, EnvironmentError> {
        {
            let mut held = self.held();
            let owner = container.owner.to_owned();
            if let Some(home) = container.home {
                held.volumes.insert(home.to_owned(), owner.clone());
            }
            let shares = container.shares.to_vec();
            held.shares.insert(container.name.to_owned(), shares);
            let created = (owner, "created".to_owned());
            assert_eq!(
                held.containers.insert(container.name.to_owned(), created),
                None
            );
            if let RootImage::Checkpoint(digest) = container.image {
                let packages = held.image(digest, container.owner).unwrap().clone();
                let all = held.packages.clone();
                all.write()
                    .unwrap()
                    .insert(container.name.to_owned(), packages);
            }
        }
        // Even a creation that fails can leave something behind.
        self.call("create", container.name)?;
        Ok("c0ffee".to_owned())
    }

    fn measure(&self, name: &str) -> Result<Cost, EnvironmentError> {
        self.call("measure", name)?;
        let missing = self.held().no_room.into_iter();
        Ok(Cost {
            bytes: 3_000_000,
            problems: missing.map(str::to_owned).collect(),
        })
    }

    fn store(&self, name: &str, owner: &str, image: &str) -> Result<ImageDigest, EnvironmentError> {
        let digest: ImageDigest = format!("sha256:{}", Digest::of(image)).parse().unwrap();
        {
            let mut held = self.held();
            let (found, state) = &held.containers[name];
            assert_eq!((found.as_str(), state.as_str()), (owner, "exited"));
            let packages = held.packages.read().unwrap().get(name).cloned();
            let stored = (
                owner.to_owned(),
                digest.clone(),
                packages.unwrap_or_default(),
            );
            held.images.insert(image.to_owned(), stored);
        }
        // Podman can have the image already when Scud never hears about it.
        self.call("store", name)?;
        Ok(digest)
    }

    fn holds(&self, image: &ImageDigest, owner: &str) -> Result<bool, EnvironmentError> {
        self.call("holds", image.as_str())?;
        Ok(self.held().image(image, owner).is_some())
    }

    fn remove_image(&self, image: &str, owner: &str) -> Result<(), EnvironmentError> {
        self.call("remove-image", image)?;
        let is_stuck = |stuck: &String| image.starts_with(stuck);
        if self.held().stuck.iter().any(is_stuck) {
            let reason = "image is in use by a container".to_owned();
            return Err(EnvironmentError::Runtime(reason));
        }
        if let Some((found, ..)) = self.held().images.remove(image) {
            assert_eq!(found, owner);
        }
        Ok(())
    }

    fn start(&self, name: &str, shares: &[Share]) -> Result<(), EnvironmentError> {
        assert_eq!(self.held().shares[name], shares);
        self.call("start", name)?;
        // It takes a moment, and Podman does not start a container twice.
        thread::sleep(Duration::from_millis(5));
        let mut held = self.held();
        let state = &mut held.containers.get_mut(name).unwrap().1;
        if state == "running" {
            let reason = "container state improper".to_owned();
            return Err(EnvironmentError::Runtime(reason));
        }
        *state = "running".to_owned();
        Ok(())
    }

    fn stop(&self, name: &str) -> Result<(), EnvironmentError> {
        self.call("stop", name)?;
        if let Some(act) = self.held().before_promotion.take() {
            act();
        }
        self.held().containers.get_mut(name).unwrap().1 = "exited".to_owned();
        Ok(())
    }

    fn run(&self, name: &str, command: &[&str]) -> Result<String, EnvironmentError> {
        self.call("run", &command.join(" "))?;
        let held = self.held();
        assert_eq!(held.containers[name].1, "running");
        let sources = "/etc/apt/sources.list.d/ubuntu.sources";
        Ok(match command {
            ["/usr/bin/cat", "/etc/os-release"] => held
                .os_release
                .unwrap_or("ID=ubuntu\nVERSION_ID=\"24.04\"\n")
                .to_owned(),
            ["/usr/bin/cat", "/proc/self/uid_map" | "/proc/self/gid_map"] => {
                "0 1000 1\n1 100000 65536\n".to_owned()
            }
            ["/usr/bin/cat", path] if *path == sources => {
                held.sources.clone().unwrap_or_else(|| SOURCES.to_owned())
            }
            ["/usr/bin/dpkg", "--print-architecture"] => "amd64\n".to_owned(),
            ["/usr/bin/dpkg", "--version"] => {
                "Debian 'dpkg' package management program version 1.22.6 (amd64).\n".to_owned()
            }
            ["/usr/bin/apt-get", "--version"] => "apt 2.8.3 (amd64)\n".to_owned(),
            ["/usr/bin/apt-config", "dump"] => "APT::Architecture \"amd64\";\n".to_owned(),
            ["/usr/bin/apt-config", "shell", name, setting] => {
                let place = match *setting {
                    "Dir::Etc::sourcelist/f" => "/etc/apt/sources.list",
                    "Dir::Etc::sourceparts/d" => "/etc/apt/sources.list.d/",
                    "Dir::State::lists/d" => "/var/lib/apt/lists/",
                    other => panic!("{other}"),
                };
                format!("{name}='{place}'\n")
            }
            ["/usr/bin/find", ..] => format!("{sources}\n"),
            ["/usr/bin/sha256sum", path] => format!("{}  {path}\n", "a".repeat(64)),
            ["/usr/bin/dpkg-query", ..] => {
                let all = held.packages.read().unwrap();
                let own = all.get(name).into_iter().flatten();
                let own = own.map(|package| {
                    let state = package.incomplete.as_deref().unwrap_or("installed");
                    format!(
                        "{}\t{}\t{}\t{state}\n",
                        package.name, package.version_raw, package.arch
                    )
                });
                let own: String = own.collect();
                format!("dpkg\t1.22.6ubuntu6.5\tamd64\tinstalled\n{own}")
            }
            ["/usr/bin/apt-mark", "showmanual"] => {
                let all = held.packages.read().unwrap();
                let own = all.get(name).into_iter().flatten();
                let own = own.filter(|package| package.reason == InstallReason::Explicit);
                let own: String = own.map(|package| package.name.clone() + "\n").collect();
                format!("dpkg\n{own}")
            }
            other => panic!("{other:?}"),
        })
    }

    /// Scud's own scripts are about processes, and those of a job are real ones of this machine.
    fn execute(&self, name: &str, program: &Program) -> Result<Finished, EnvironmentError> {
        self.call("execute", name)?;
        assert_eq!(self.held().containers[name].1, "running");
        // The directories that the root got when it was started.
        let shares = self.held().shares[name].clone();
        let moved = self.held().moved.clone();
        let outside = |word: &&str| {
            let place = shares.iter().find_map(|share| {
                let source = moved.clone().unwrap_or(PathBuf::from(&share.source));
                let rest = word.strip_prefix(&share.target)?;
                Some(format!("{}{rest}", source.display()))
            });
            place.unwrap_or((*word).to_owned())
        };
        let done = Command::new(program.arguments[0])
            .args(program.arguments[1..].iter().map(outside))
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .output()
            .unwrap();
        Ok(Finished {
            code: done.status.code().unwrap(),
            stdout: String::from_utf8(done.stdout).unwrap(),
            stderr: String::from_utf8(done.stderr).unwrap(),
        })
    }

    fn attach(
        &self,
        name: &str,
        program: &Program,
        streams: Streams,
    ) -> Result<Child, EnvironmentError> {
        self.call("attach", &format!("{streams:?}"))?;
        assert_eq!(self.held().containers[name].1, "running");
        self.held().started_in = program.directory.to_owned();
        let input = match streams {
            Streams::Output => Stdio::null(),
            _ => Stdio::inherit(),
        };
        // A shell on the terminal of whoever runs the tests would wait for them.
        let arguments = match streams {
            Streams::Terminal => &["/bin/true"],
            _ => &program.arguments[..],
        };
        Ok(Command::new(arguments[0])
            .args(&arguments[1..])
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .envs(program.variables.iter().copied())
            .stdin(input)
            .spawn()
            .unwrap())
    }

    fn sockets(&self, name: &str) -> Result<OwnedFd, EnvironmentError> {
        self.call("sockets", name)?;
        assert_eq!(self.held().containers[name].1, "running");
        Ok(fs::File::open(&self.held().sockets).unwrap().into())
    }

    fn processes(&self, name: &str) -> Result<Vec<String>, EnvironmentError> {
        self.call("processes", name)?;
        Ok(self.held().programs.clone())
    }

    /// All of this machine. Only those of the job have its mark.
    fn find(&self, name: &str, variable: &str) -> Result<Vec<(u32, bool)>, EnvironmentError> {
        self.call("find", name)?;
        let has = |id: u32| {
            let variables = fs::read(format!("/proc/{id}/environ")).unwrap_or_default();
            let mut variables = variables.split(|&byte| byte == 0);
            variables.any(|one| one == variable.as_bytes())
        };
        let entries = fs::read_dir("/proc").unwrap();
        let names = entries.map(|entry| entry.unwrap().file_name());
        Ok(names
            .filter_map(|name| name.to_str()?.parse().ok())
            .map(|id| (id, has(id)))
            .collect())
    }

    fn state(&self, name: &str) -> Result<String, EnvironmentError> {
        self.call("state", name)?;
        let held = self.held();
        if held.is_silent {
            return Err(EnvironmentError::Runtime("it does not answer".to_owned()));
        }
        let state = held.containers.get(name).map(|(_, state)| state.clone());
        Ok(state.unwrap_or_else(|| "absent".to_owned()))
    }

    fn remove(&self, name: &str, owner: &str) -> Result<(), EnvironmentError> {
        self.call("remove", name)?;
        let mut held = self.held();
        let late = held.starts_late;
        if let Some((found, state)) = held.containers.get_mut(name) {
            assert_eq!(found, owner);
            if late {
                *state = "running".to_owned();
            }
            // As `podman rm` without `--force` does.
            if ["running", "paused"].contains(&state.as_str()) {
                return Err(EnvironmentError::Runtime(format!("{name} is {state}")));
            }
        }
        held.containers.remove(name);
        Ok(())
    }

    fn discard(&self, name: &str, owner: &str) -> Result<(), EnvironmentError> {
        self.call("discard", name)?;
        if self.held().stuck.iter().any(|stuck| stuck == name) {
            return Err(EnvironmentError::Runtime(format!("{name} is stuck")));
        }
        if let Some((found, _)) = self.held().containers.remove(name) {
            assert_eq!(found, owner);
        }
        Ok(())
    }

    fn abandoned(&self, owner: &str) -> Result<Vec<String>, EnvironmentError> {
        let held = self.held();
        let owned = held.containers.iter().filter(|(_, (o, _))| o == owner);
        Ok(owned.map(|(name, _)| name.clone()).collect())
    }

    fn remove_volume(&self, name: &str, owner: &str) -> Result<(), EnvironmentError> {
        self.call("remove-volume", name)?;
        if let Some(found) = self.held().volumes.remove(name) {
            assert_eq!(found, owner);
        }
        Ok(())
    }
}

struct Shell {
    runtime: Arc<StandIn>,
    images: ApprovedImages,
    directory: TempDir,
    /// The package manager of the roots, for tests that need one.
    world: Option<World>,
    /// What the user answers when asked. Without one nobody can be asked.
    answer: Option<bool>,
    asked: Mutex<String>,
    uid: u32,
    /// Goes on by one with every command of a test that asks for JSON.
    seconds: AtomicU64,
    directory_of_caller: Option<PathBuf>,
    /// `DISPLAY`. The servers have their sockets in `displays`.
    display: Option<String>,
    /// The host's own package manager, as a fixture. Each command finds it as it is there.
    host: Mutex<Option<Value>>,
    /// Asked before the turn of each root whether the user has interrupted Scud.
    interrupted: Box<dyn Fn() -> bool + Sync>,
}

impl Shell {
    fn new() -> Self {
        Self {
            runtime: Arc::default(),
            images: ApprovedImages::from_json(IMAGES).unwrap(),
            directory: tempfile::tempdir().unwrap(),
            world: None,
            answer: None,
            asked: Mutex::default(),
            uid: 1000,
            seconds: 1_798_000_000.into(),
            directory_of_caller: None,
            display: None,
            host: Mutex::default(),
            interrupted: Box::new(|| false),
        }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.directory.path().join(name)
    }

    fn run(&self, line: &str) -> (Status, String, String) {
        let words: Vec<_> = ["env"].into_iter().chain(line.split_whitespace()).collect();
        match self.start(&words, false) {
            (End::Status(status), stdout, stderr) => (status, stdout, stderr),
            other => panic!("{other:?}"),
        }
    }

    /// Runs any command line. The input of the tests is never a terminal unless they say so.
    fn start(&self, words: &[&str], terminal: bool) -> (End, String, String) {
        let host = self.host.lock().unwrap().clone();
        let host = host.map(|host| SyntheticBackend::from_json(&host.to_string()).unwrap());
        let world = self.world.iter().map(|world| world as &dyn Backend);
        let host = host.iter().map(|host| host as &dyn Backend);
        let backends: Vec<_> = world.chain(host).collect();
        let ask = |question: &str| {
            question.clone_into(&mut self.asked.lock().unwrap());
            self.answer.unwrap()
        };
        let context = Context {
            backends: &backends,
            system_settings: &self.path("system.toml"),
            user_settings: None,
            state: Some(self.path("state")),
            data: Some(self.path("data")),
            programs: "/usr/bin".into(),
            now: &|| UNIX_EPOCH + Duration::from_secs(self.seconds.load(Relaxed)),
            operations: self.path("operations"),
            actor_uid: self.uid,
            ask: self.answer.map(|_| &ask as &dyn Fn(&str) -> bool),
            width: None,
            places: Some(self.places()),
            interrupted: &self.interrupted,
            foreign: Some(Foreign {
                runtime: &*self.runtime,
                images: &self.images,
                uid: self.uid,
                user_records: self.path("user"),
                home: Some(self.path("home")),
                session: None,
                system_records: self.path("system"),
                user_operations: self.path("user-operations"),
                input_is_terminal: terminal,
                output_is_terminal: terminal,
                terminal_type: Some("xterm".to_owned()),
                directory: self.directory_of_caller.clone(),
                display: self.display.clone(),
                displays: self.path("displays"),
                display_grants: None,
            }),
        };
        let line = ["scud"].iter().chain(words);
        let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
        let end = run(line.map(Into::into), &context, &mut stdout, &mut stderr).unwrap();
        let text = |bytes| String::from_utf8(bytes).unwrap();
        (end, text(stdout), text(stderr))
    }

    fn places(&self) -> Places {
        let home = |name: &str| self.path("home").join(name);
        Places {
            commands: home("bin"),
            applications: home("applications"),
            system_applications: vec![home("local/applications"), home("usr/applications")],
            icons: home("icons"),
            handlers: home("mimeapps.list"),
            system_handlers: vec![home("system-mimeapps.list")],
            search: vec![home("bin"), home("host")],
            launcher: home("scud"),
            records: home("exports"),
        }
    }

    /// Runs a program that is refused, and returns the code of the only diagnostic.
    fn refused(&self, words: &[&str], code: u8) -> String {
        let (end, stdout, _) = self.start(&[&["--json"], words].concat(), false);
        assert_eq!(end, End::Program(code), "{stdout}");
        let result = self.check(&stdout);
        assert_eq!(result["payload"], Value::Null);
        result["diagnostics"][0]["code"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    fn root(&self, name: &str) -> String {
        let found = self.json(&format!("inspect {name}"));
        let environment = &found["payload"]["environment"];
        let current = environment["current"].as_u64().unwrap();
        let root = &environment["generations"][usize::try_from(current).unwrap() - 1];
        root["root"].as_str().unwrap().to_owned()
    }

    /// Runs with `--json` and checks the result against the published schema.
    fn json(&self, line: &str) -> Value {
        let (status, stdout, _) = self.run(&format!("{line} --json"));
        let result = self.check(&stdout);
        assert_eq!(result["status"], status.name());
        result
    }

    /// Checks a result against the published schema.
    fn check(&self, stdout: &str) -> Value {
        let result: Value = serde_json::from_str(stdout).expect(stdout);
        let schema = include_str!("../../../schemas/result-envelope.schema.json");
        let validator =
            jsonschema::draft202012::new(&serde_json::from_str(schema).unwrap()).unwrap();
        let errors: Vec<_> = validator
            .iter_errors(&result)
            .map(|e| e.to_string())
            .collect();
        assert!(errors.is_empty(), "{errors:#?}\n{result:#}");
        let envelope: Envelope = serde_json::from_value(result.clone()).unwrap();
        assert_eq!(
            serde_json::to_value(&envelope).unwrap(),
            result,
            "round trip"
        );
        result
    }

    fn code(&self, line: &str) -> String {
        loop {
            let result = self.json(line);
            let code = result["diagnostics"][0]["code"].as_str();
            // A program that another test starts right now has a copy of every open lock for a
            // moment, also of one that was just dropped.
            if code != Some("environment-busy") {
                return code.unwrap_or("none").to_owned();
            }
        }
    }

    fn create(&self, name: &str) -> Value {
        self.json(&format!("create {name} --distro ubuntu --release 24.04"))
    }

    fn calls(&self) -> Vec<String> {
        std::mem::take(&mut self.runtime.held().calls)
    }
}

#[test]
fn an_environment_lives_from_creation_to_removal() {
    let shell = Shell::new();
    let created = shell.create("dev");
    let id = created["target"]["environmentId"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(created["target"]["generation"], 1);
    let environment = &created["payload"]["environment"];
    let root = &environment["generations"][0];
    assert_eq!(
        (&environment["state"], &environment["ownerUid"]),
        (&json!("ready"), &json!(1000))
    );
    // The report names where the image came from, what it is and which generation it became.
    let entry: Value = serde_json::from_str(IMAGES).unwrap();
    let entry = &entry["images"][0];
    assert_eq!(root["image"]["origin"], entry["origin"]);
    assert_eq!(root["image"]["tag"], "24.04");
    assert_eq!(root["image"]["indexDigest"], entry["indexDigest"]);
    assert_eq!(
        root["image"]["manifestDigest"],
        entry["platforms"][0]["manifestDigest"]
    );
    assert_eq!(
        (&root["release"], &root["arch"]),
        (&json!("24.04"), &json!("x86_64"))
    );
    assert_eq!(root["guest"]["packageArch"], "amd64");
    assert_eq!(
        root["guest"]["keyrings"][0]["path"],
        "/usr/share/keyrings/ubuntu-archive-keyring.gpg"
    );
    assert_eq!(root["startingInventory"].as_array().unwrap().len(), 1);
    let steps = created["payload"]["transitions"].as_array().unwrap();
    let step = |index: usize, field: &str| steps[index][field].clone();
    assert_eq!(
        (step(0, "stateBefore"), step(0, "stateAfter")),
        (Value::Null, json!("provisioning"))
    );
    assert_eq!(
        (step(1, "stateBefore"), step(1, "stateAfter")),
        (json!("provisioning"), json!("ready"))
    );
    assert_eq!(
        (step(1, "currentBefore"), step(1, "currentAfter")),
        (Value::Null, json!(1))
    );
    assert_eq!(
        (
            step(1, "registryRevisionBefore"),
            step(1, "registryRevisionAfter")
        ),
        (json!(1), json!(2))
    );

    let rebuilt = shell.json("rebuild dev --generation 1");
    assert_eq!(rebuilt["target"]["generation"], 2);
    let inspected = shell.json("inspect dev");
    let roots = inspected["payload"]["environment"]["generations"]
        .as_array()
        .unwrap();
    assert_eq!(roots[0]["state"], "superseded");
    assert_eq!(
        (&roots[0]["image"], &roots[0]["guest"]),
        (&root["image"], &root["guest"])
    );
    for late in [
        "rebuild dev --generation 1",
        "remove dev --generation 1 --yes",
        "rename dev x --generation 1",
    ] {
        shell.calls();
        assert_eq!(shell.code(late), "stale-generation", "{late}");
        assert_eq!(shell.calls(), Vec::<String>::new());
    }

    assert_eq!(
        shell.json("rename dev work")["target"]["environmentId"],
        id.as_str()
    );
    assert_eq!(shell.code("inspect dev"), "target-not-configured");
    let listed = shell.json("list");
    assert_eq!(listed["payload"]["environments"][0]["name"], "work");
    let owners: Vec<_> = listed["payload"]["storage"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| (item["kind"].as_str().unwrap(), item["owner"].as_str()))
        .collect();
    let own = Some(id.as_str());
    assert_eq!(
        owners,
        [
            ("base-image", None),
            ("root", own),
            ("root", own),
            ("data-volume", own)
        ]
    );

    shell.calls();
    let preview = shell.json("remove work");
    assert_eq!(
        shell.calls(),
        Vec::<String>::new(),
        "a preview changes nothing"
    );
    let removed = shell.json("remove work --yes");
    assert_eq!(
        preview["payload"]["retirement"],
        removed["payload"]["removed"]
    );
    let volume = &removed["payload"]["removed"]["keptVolumes"][0];
    let held = shell.runtime.held();
    assert!(held.containers.is_empty());
    assert_eq!(
        held.volumes.keys().collect::<Vec<_>>(),
        [volume.as_str().unwrap()]
    );
    drop(held);
    // The ID still means the same environment, and nothing can use it.
    let after = shell.json(&format!("inspect {id}"));
    assert_eq!(after["payload"]["environment"]["state"], "removed");
    assert_eq!(after["payload"]["environment"]["dataVolumes"][0], *volume);
    assert_eq!(
        shell.code(&format!("rebuild {id}")),
        "environment-not-ready"
    );
    assert_eq!(shell.code("remove work --yes"), "target-not-configured");
}

#[test]
fn only_an_approved_image_reaches_the_runtime() {
    let shell = Shell::new();
    for line in [
        "create dev --distro ubuntu --release 22.04",
        "create dev --distro ubuntu --release noble",
        "create dev --distro debian --release 24.04",
    ] {
        let result = shell.json(line);
        assert_eq!(result["status"], "unauthorized");
        assert_eq!(
            result["diagnostics"][0]["code"], "image-not-approved",
            "{line}"
        );
    }
    // The settings can take back what the list approves.
    fs::write(
        shell.path("system.toml"),
        "schema = 1\n[policy]\nallowed_sources = [\"arch\"]\n",
    )
    .unwrap();
    assert_eq!(
        shell.create("dev")["diagnostics"][0]["code"],
        "source-refused"
    );
    assert_eq!(shell.code("doctor --cycle"), "source-refused");
    assert_eq!(
        shell.calls(),
        ["probe "],
        "only the doctor asked the runtime anything"
    );
    assert!(!shell.path("user/registry.json").exists());
}

#[test]
fn each_architecture_has_its_own_digest_and_a_tag_has_no_say() {
    let images = ApprovedImages::from_json(IMAGES).unwrap();
    let ubuntu = "ubuntu".parse().unwrap();
    let select = |arch| images.select(&ubuntu, "24.04", arch).unwrap();
    let (here, other) = (select("x86_64").image, select("aarch64").image);
    assert_eq!(
        (&here.tag, &here.index_digest),
        (&other.tag, &other.index_digest)
    );
    assert_ne!(here.manifest_digest, other.manifest_digest);
    let list: Value = serde_json::from_str(IMAGES).unwrap();
    for (index, image) in [&here, &other].into_iter().enumerate() {
        let digest = &list["images"][0]["platforms"][index]["manifestDigest"];
        assert_eq!(digest, image.manifest_digest.as_str());
    }

    // An architecture that nobody approved is refused for every distribution, and so is the image
    // of one distribution under the name of another.
    for (distribution, release) in [
        ("ubuntu", "24.04"),
        ("debian", "13"),
        ("kali", "2026.4"),
        ("fedora", "45"),
    ] {
        let of = |name: &str, arch| images.select(&name.parse().unwrap(), release, arch);
        assert_eq!(
            of(distribution, "x86_64").unwrap().distribution.to_string(),
            distribution
        );
        for refused in [of(distribution, "s390x"), of("mint", "x86_64")] {
            assert!(matches!(
                refused,
                Err(EnvironmentError::ImageNotApproved { .. })
            ));
        }
    }

    // Whatever `ubuntu:24.04` leads to by now, both roots come from the approved digest: Scud
    // never sends a tag to the runtime.
    let shell = Shell::new();
    shell.create("dev");
    shell.json("rebuild dev");
    let asked: Vec<_> = shell
        .calls()
        .into_iter()
        .filter(|c| c.starts_with("acquire"))
        .collect();
    let expected = format!("acquire docker.io/library/ubuntu@{}", here.manifest_digest);
    assert_eq!(asked, [expected.clone(), expected]);

    let mut changed = list;
    for broken in [
        "",
        "24.04",
        "sha256:12",
        &format!("sha256:{}", "G".repeat(64)),
    ] {
        changed["images"][0]["indexDigest"] = json!(broken);
        assert!(
            ApprovedImages::from_json(&changed.to_string()).is_err(),
            "{broken}"
        );
    }
}

#[test]
fn a_machine_that_is_not_ready_allocates_nothing() {
    let shell = Shell::new();
    shell.runtime.held().problems = ["id-mapping-too-small", "storage-inodes-low"]
        .map(|code| RuntimeProblem {
            code: code.to_owned(),
            message: "no".to_owned(),
        })
        .to_vec();
    for line in [
        "doctor",
        "doctor --cycle",
        "create dev --distro ubuntu --release 24.04",
    ] {
        let result = shell.json(line);
        let codes: Vec<_> = result["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .map(|d| &d["code"])
            .collect();
        assert_eq!(codes, ["id-mapping-too-small", "storage-inodes-low"]);
        assert_eq!(result["payload"]["runtime"]["cycle"], Value::Null);
    }
    assert_eq!(shell.calls(), ["probe ", "probe ", "probe "]);
    assert!(!shell.path("user/registry.json").exists());
}

#[test]
fn a_booted_machine_is_no_proof_that_a_container_works() {
    let shell = Shell::new();
    let plain = shell.json("doctor");
    let host = &plain["payload"]["runtime"]["host"];
    assert_eq!(
        (&host["kind"], &host["technology"]),
        (&json!("virtual-machine"), &json!("qemu"))
    );
    assert_eq!(plain["payload"]["runtime"]["cycle"], Value::Null);
    let (_, text, _) = shell.run("doctor");
    assert!(text.contains("a virtual machine (qemu)"));
    assert!(text.contains("container test: not run, so nothing here says that a container works"));

    let proven = shell.json("doctor --cycle");
    let cycle = &proven["payload"]["runtime"]["cycle"];
    assert_eq!(
        cycle["states"],
        json!(["created", "running", "exited", "absent"])
    );
    assert_eq!(cycle["mapping"]["uids"], 65_537);
    shell.runtime.held().fails_at = Some("run");
    assert_eq!(shell.code("doctor --cycle"), "runtime-failed");
    assert!(shell.runtime.held().containers.is_empty());
}

#[test]
fn a_failure_at_any_step_leaves_no_root_and_no_name_that_works() {
    for step in ["acquire", "create", "start", "run", "stop"] {
        let shell = Shell::new();
        shell.create("other");
        shell.runtime.held().fails_at = Some(step);
        let failed = shell.create("dev");
        assert_eq!(failed["diagnostics"][0]["code"], "runtime-failed", "{step}");
        let found = shell.json("inspect dev");
        assert_eq!(found["payload"]["environment"]["state"], "failed");
        assert_eq!(found["payload"]["environment"]["current"], Value::Null);
        assert_eq!(found["payload"]["environment"]["dataVolumes"], json!([]));
        let held = shell.runtime.held();
        assert_eq!(
            (held.containers.len(), held.volumes.len()),
            (1, 1),
            "only the other one is left"
        );
        drop(held);

        // A failed successor changes nothing about the root that is in use.
        let before = shell.json("inspect other");
        assert_eq!(shell.code("rebuild other"), "runtime-failed");
        let after = shell.json("inspect other");
        assert_eq!(after["target"], before["target"]);
        let roots = &after["payload"]["environment"]["generations"];
        assert_eq!(
            (&roots[0]["state"], &roots[1]["state"]),
            (&json!("ready"), &json!("failed"))
        );
        assert_eq!(
            shell.runtime.held().volumes.len(),
            1,
            "its data is still there"
        );

        shell.runtime.held().fails_at = None;
        assert_eq!(shell.create("dev")["status"], "success");
        assert_eq!(shell.json("rebuild other")["target"]["generation"], 3);
    }
}

#[test]
fn another_system_with_apt_is_not_ubuntu() {
    let foreign = SOURCES.replace("archive.ubuntu.com/ubuntu", "deb.debian.org/debian");
    let trusted = SOURCES.replace("Types: deb", "Types: deb\nTrusted: yes");
    for (os_release, sources) in [
        (Some("ID=debian\nVERSION_ID=\"12\"\n"), None),
        (Some("ID=ubuntu\nVERSION_ID=\"22.04\"\n"), None),
        (Some("NAME=Ubuntu\n"), None),
        (None, Some(foreign)),
        (None, Some(trusted)),
        (None, Some(String::new())),
    ] {
        let shell = Shell::new();
        shell.runtime.held().os_release = os_release;
        shell.runtime.held().sources = sources;
        let result = shell.create("dev");
        assert_eq!(result["status"], "verification-failed", "{result:#}");
        assert_eq!(result["diagnostics"][0]["code"], "guest-mismatch");
        assert_eq!(
            shell.json("inspect dev")["payload"]["environment"]["state"],
            "failed"
        );
        assert!(shell.runtime.held().containers.is_empty());
    }
}

#[test]
fn a_command_that_was_killed_is_cleaned_up_by_the_next_one() {
    for step in ["acquire", "create", "run", "stop"] {
        let shell = Shell::new();
        shell.runtime.held().dies_at = Some(step);
        let line = "create dev --distro ubuntu --release 24.04";
        assert!(panic::catch_unwind(panic::AssertUnwindSafe(|| shell.run(line))).is_err());
        shell.runtime.held().dies_at = None;
        // Reading shows that it is not usable and changes nothing.
        assert_eq!(
            shell.json("inspect dev")["payload"]["environment"]["state"],
            "provisioning"
        );
        assert_eq!(shell.code("rebuild dev"), "environment-not-ready");
        assert_eq!(
            shell.json("inspect dev")["payload"]["environment"]["state"],
            "failed"
        );
        let held = shell.runtime.held();
        assert!(
            held.containers.is_empty() && held.volumes.is_empty(),
            "{step}"
        );
        drop(held);
        assert_eq!(shell.create("dev")["status"], "success");
    }
}

#[test]
fn an_interrupted_removal_can_be_finished() {
    let shell = Shell::new();
    let id = shell.create("dev")["target"]["environmentId"]
        .as_str()
        .unwrap()
        .to_owned();
    shell.runtime.held().fails_at = Some("remove");
    assert_eq!(shell.code("remove dev --yes"), "runtime-failed");
    let state = || shell.json(&format!("inspect {id}"))["payload"]["environment"]["state"].clone();
    assert_eq!(state(), "removing");
    assert_eq!(shell.code("rebuild dev"), "environment-not-ready");
    shell.runtime.held().fails_at = None;
    assert_eq!(shell.json("remove dev --yes")["status"], "success");
    assert_eq!(state(), "removed");
    assert!(shell.runtime.held().containers.is_empty());
}

#[test]
fn a_root_that_runs_is_not_removed() {
    let shell = Shell::new();
    let created = shell.create("dev");
    let environment = &created["payload"]["environment"];
    let root = environment["generations"][0]["root"].as_str().unwrap();
    shell.runtime.start(root, &[]).unwrap();
    // A paused root has processes too.
    for state in ["running", "paused"] {
        shell.runtime.held().containers.get_mut(root).unwrap().1 = state.to_owned();
        assert_eq!(shell.code("remove dev --yes"), "environment-not-ready");
        assert_eq!(
            shell.json("inspect dev")["payload"]["environment"],
            *environment,
            "{state}"
        );
    }
    shell.runtime.stop(root).unwrap();
    assert_eq!(shell.json("remove dev --yes")["status"], "success");
}

#[test]
fn a_root_that_is_started_at_the_last_moment_is_not_removed() {
    let shell = Shell::new();
    let created = shell.create("dev");
    let root = &created["payload"]["environment"]["generations"][0]["root"];
    let root = root.as_str().unwrap();
    shell.runtime.held().starts_late = true;
    assert_eq!(shell.code("remove dev --yes"), "environment-not-ready");
    assert_eq!(shell.runtime.held().containers[root].1, "running");
    // The removal had begun, so nothing uses the environment any more. It can be finished.
    shell.runtime.held().starts_late = false;
    shell.runtime.stop(root).unwrap();
    assert_eq!(shell.json("remove dev --yes")["status"], "success");
    assert!(shell.runtime.held().containers.is_empty());
}

#[test]
fn a_cleanup_that_fails_only_stops_its_own_environment() {
    let shell = Shell::new();
    shell.create("other");
    shell.runtime.held().dies_at = Some("start");
    let line = "create dev --distro ubuntu --release 24.04";
    assert!(panic::catch_unwind(panic::AssertUnwindSafe(|| shell.run(line))).is_err());
    shell.runtime.held().dies_at = None;
    let dev = shell.json("inspect dev")["payload"]["environment"].clone();
    let root = dev["generations"][0]["root"].as_str().unwrap().to_owned();
    shell.runtime.held().stuck.push(root.clone());

    let id = dev["environmentId"].as_str().unwrap();
    for line in [
        "create third --distro ubuntu --release 24.04",
        "rebuild other",
        "remove third --yes",
    ] {
        let result = shell.json(line);
        assert_eq!(result["status"], "success", "{line}");
        let [warning] = &result["diagnostics"].as_array().unwrap()[..] else {
            panic!("{line}: not one warning")
        };
        assert_eq!(
            (&warning["code"], &warning["severity"]),
            (&json!("cleanup-failed"), &json!("warning"))
        );
        assert!(warning["message"].as_str().unwrap().contains(id));
    }
    // A command about that environment says why it cannot go on.
    assert_eq!(
        shell.create("dev")["diagnostics"][0]["code"],
        "runtime-failed"
    );
    assert_eq!(shell.code("rebuild dev"), "runtime-failed");
    assert_eq!(
        shell.json("inspect dev")["payload"]["environment"]["state"],
        "provisioning"
    );
    assert!(shell.runtime.held().containers.contains_key(&root));

    shell.runtime.held().stuck.clear();
    assert_eq!(shell.create("dev")["status"], "success");
    assert!(!shell.runtime.held().containers.contains_key(&root));
}

/// Without the right to read a directory, `rename` in it works and syncing it does not. Root may
/// always read it, so the test needs another user.
#[test]
fn a_root_that_became_ready_is_kept_when_the_disk_does_not_confirm_it() {
    if rustix::process::geteuid().is_root() {
        println!("not run as root");
        return;
    }
    let shell = Shell::new();
    let records = shell.path("user");
    let set = |path: &std::path::Path, mode| {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    };
    let closed = records.clone();
    shell.runtime.held().before_promotion = Some(Box::new(move || set(&closed, 0o300)));
    let created = shell.create("dev");
    set(&records, 0o700);
    assert_eq!(
        created["diagnostics"][0]["code"],
        "environment-record-unusable"
    );
    let environment = &shell.json("inspect dev")["payload"]["environment"];
    assert_eq!(environment["state"], "ready");
    let root = environment["generations"][0]["root"].as_str().unwrap();
    assert_eq!(shell.runtime.held().containers[root].1, "exited");
    assert_eq!(shell.json("rebuild dev")["status"], "success");
}

#[test]
fn a_check_removes_what_an_interrupted_one_left() {
    let shell = Shell::new();
    shell.runtime.held().dies_at = Some("start");
    assert!(panic::catch_unwind(panic::AssertUnwindSafe(|| shell.run("doctor --cycle"))).is_err());
    shell.runtime.held().dies_at = None;
    assert_eq!(shell.runtime.held().containers.len(), 1);
    shell.create("dev");
    assert_eq!(shell.json("doctor --cycle")["status"], "success");
    assert_eq!(shell.runtime.held().containers.len(), 1, "only the root");
}

#[test]
fn the_same_request_builds_one_root() {
    let shell = Shell::new();
    let line = "create dev --distro ubuntu --release 24.04 --request r1";
    let results: Vec<_> = thread::scope(|scope| {
        let runs: Vec<_> = (0..4)
            .map(|_| scope.spawn(|| in_parallel(&shell, line)))
            .collect();
        runs.into_iter().map(|run| run.join().unwrap()).collect()
    });
    let count = |status| results.iter().filter(|(found, _)| *found == status).count();
    assert_eq!(
        (count("success"), count("unchanged")),
        (1, 3),
        "{results:?}"
    );
    assert!(results.iter().all(|(_, id)| *id == results[0].1));
    let created = |calls: Vec<String>| calls.iter().filter(|c| c.starts_with("create")).count();
    assert_eq!(created(shell.calls()), 1);
    assert_eq!(
        shell.json("rebuild dev --request r2 --generation 1")["status"],
        "success"
    );
    assert_eq!(
        shell.json("rebuild dev --request r2 --generation 1")["status"],
        "unchanged"
    );
    assert_eq!(created(shell.calls()), 1);
    assert_eq!(
        shell.code("create other --distro ubuntu --release 24.04 --request r1"),
        "request-already-used"
    );

    shell.runtime.held().fails_at = Some("start");
    let line = "create third --distro ubuntu --release 24.04 --request r3";
    assert_eq!(shell.code(line), "runtime-failed");
    shell.runtime.held().fails_at = None;
    assert_eq!(
        shell.code(line),
        "request-already-used",
        "a failed request stays failed"
    );
}

/// The status and environment of one command that competes with others.
fn in_parallel(shell: &Shell, line: &str) -> (String, String) {
    loop {
        let result = shell.json(line);
        // Two commands can meet before either has recorded the request. The loser may try again.
        if result["diagnostics"][0]["code"] != "environment-busy" {
            let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
            return (
                text(&result["status"]),
                text(&result["target"]["environmentId"]),
            );
        }
    }
}

#[test]
fn a_name_in_two_scopes_has_to_be_qualified() {
    let shell = Shell::new();
    let mine = shell.create("dev")["target"]["environmentId"].clone();
    // An administrator's record with an environment of the same name.
    let other = Shell::new();
    other.create("dev");
    let contents = fs::read_to_string(other.path("user/registry.json")).unwrap();
    let contents = contents.replace(
        "\"scope\":\"user\",\"ownerUid\":1000",
        "\"scope\":\"system\"",
    );
    fs::create_dir_all(shell.path("system")).unwrap();
    fs::write(shell.path("system/registry.json"), &contents).unwrap();
    let system = EnvironmentRegistry::new(shell.path("system"), Owner::System, "test");
    let theirs = system.read().unwrap().views()[0]
        .environment
        .environment_id
        .to_string();

    let result = shell.json("remove dev --yes");
    assert_eq!(result["diagnostics"][0]["code"], "target-ambiguous");
    let message = result["diagnostics"][0]["message"].as_str().unwrap();
    assert!(
        message.contains(mine.as_str().unwrap()) && message.contains(&theirs),
        "{message}"
    );
    assert_eq!(
        shell.json("inspect dev --scope user")["target"]["environmentId"],
        mine
    );
    assert_eq!(
        shell.json("inspect dev --scope system")["target"]["environmentId"],
        theirs.as_str()
    );
    assert_eq!(
        shell.json("list")["payload"]["environments"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    shell.calls();
    for line in [
        "remove dev --yes --scope system",
        &format!("rebuild {theirs}"),
        "create x --distro ubuntu --release 24.04 --scope system",
    ] {
        assert_eq!(shell.code(line), "missing-capability", "{line}");
    }
    assert_eq!(shell.calls(), Vec::<String>::new());
    assert_eq!(
        fs::read_to_string(shell.path("system/registry.json")).unwrap(),
        contents
    );
}

#[test]
fn the_scope_of_the_settings_is_about_packages() {
    let shell = Shell::new();
    fs::write(
        shell.path("system.toml"),
        "schema = 1\nscope = \"system\"\n",
    )
    .unwrap();
    assert_eq!(shell.create("dev")["status"], "success");
    assert_eq!(shell.json("inspect dev")["target"]["scope"], "user");
}

#[test]
fn the_text_says_the_same_as_the_result() {
    let shell = Shell::new();
    let run = |line: &str| {
        let (status, stdout, stderr) = shell.run(line);
        assert_eq!(status, Status::Success, "{stderr}");
        stdout
    };
    assert_eq!(run("list"), "No environments.\n");
    assert!(
        run("create dev --distro ubuntu --release 24.04")
            .starts_with("dev  ready  ubuntu 24.04 x86_64  generation 1  user scope  env-")
    );
    let inspected = run("inspect dev");
    for part in [
        "persistent data: scud-",
        "generation 1: ready",
        "digest: sha256:",
        "found inside: ubuntu 24.04 amd64, apt 2.8.3",
        "started with 1 packages",
    ] {
        assert!(inspected.contains(part), "{inspected}");
    }
    assert!(run("remove dev").contains("To remove exactly this: scud env remove env-"));
    assert!(run("remove dev --yes").contains("persistent data, kept: scud-"));
    assert_eq!(shell.code("list --env native"), "invalid-arguments");
}

/// A program that says when it runs and ends when it is told to.
struct Slow {
    started: PathBuf,
    finish: PathBuf,
    script: String,
}

impl Slow {
    fn new(shell: &Shell) -> Self {
        let (started, finish) = (shell.path("started"), shell.path("finish"));
        let script = format!(
            "touch {}; until test -e {}; do sleep 0.01; done; exit 5",
            started.display(),
            finish.display()
        );
        Self {
            started,
            finish,
            script,
        }
    }

    fn wait(&self) {
        while !self.started.exists() {
            thread::sleep(Duration::from_millis(5));
        }
    }
}

#[test]
fn a_program_gets_its_arguments_and_returns_its_own_code() {
    let shell = Shell::new();
    shell.create("dev");
    let root = shell.root("dev");
    let exec = |script: &str, more: &[&str]| {
        let words = [&["exec", "dev", "--", "/bin/sh", "-c", script, "sh"], more].concat();
        shell.start(&words, false)
    };
    for code in [0, 1, 42, 255] {
        let (end, stdout, stderr) = exec(&format!("exit {code}"), &[]);
        assert_eq!(end, End::Program(code));
        // Scud itself says nothing, so nothing gets into the program's output.
        assert_eq!((stdout.as_str(), stderr.as_str()), ("", ""));
    }
    let check = r#"test $# = 5 && test -z "$1" && test "$2" = 'a  b' && test "$3" = '$HOME;*' &&
        test "$4" = --json && test "$5" = -- && test "$HOME" = /home"#;
    let (end, ..) = exec(check, &["", "a  b", "$HOME;*", "--json", "--"]);
    assert_eq!(end, End::Program(0));
    // The root only runs as long as somebody needs it.
    assert_eq!(shell.runtime.held().containers[&root].1, "exited");
}

#[test]
fn a_program_that_cannot_start_is_told_from_a_root_that_is_not_there() {
    let shell = Shell::new();
    shell.create("dev");
    let calls = || shell.runtime.held().calls.clone();
    let missing = ["exec", "dev", "--", "scud-no-such-program"];
    assert_eq!(shell.refused(&missing, 127), "command-not-found");
    let before = calls();
    for (words, code) in [
        (
            &["exec", "nowhere", "--", "true"][..],
            "target-not-configured",
        ),
        (
            &["exec", "dev", "--generation", "7", "--", "true"],
            "stale-generation",
        ),
        (
            &["exec", "dev", "--env", "native", "--", "true"],
            "invalid-arguments",
        ),
        (&["exec", "dev", "--tty", "--", "true"], "terminal-required"),
        (&["env", "enter", "dev"], "terminal-required"),
    ] {
        assert_eq!(shell.refused(words, 125), code, "{words:?}");
    }
    assert_eq!(calls(), before, "none of them reached the runtime");

    // The record has the root, but the runtime lost it. Nothing else is started instead.
    let root = shell.root("dev");
    shell.runtime.held().containers.remove(&root);
    assert_eq!(
        shell.refused(&["exec", "dev", "--", "true"], 125),
        "root-missing"
    );
    let observed = &shell.json("inspect dev")["payload"]["observed"];
    assert_eq!(observed[0]["state"], "missing");
    assert_eq!(shell.json("rebuild dev")["status"], "success");
    let (end, ..) = shell.start(&["exec", "dev", "--", "true"], false);
    assert_eq!(end, End::Program(0));
}

#[test]
fn only_a_request_for_a_terminal_gets_one() {
    let shell = Shell::new();
    shell.create("dev");
    for (words, terminal, expected) in [
        (
            &["exec", "dev", "--", "true"][..],
            false,
            "attach InputAndOutput",
        ),
        // Nobody asked for a conversation, so the program finds the end of its input.
        (&["exec", "dev", "--", "true"], true, "attach Output"),
        (
            &["exec", "dev", "--tty", "--", "true"],
            true,
            "attach Terminal",
        ),
        (&["env", "enter", "dev"], true, "attach Terminal"),
    ] {
        let (end, ..) = shell.start(words, terminal);
        assert_eq!(end, End::Program(0));
        let held = shell.runtime.held();
        let attached = held.calls.iter().rfind(|call| call.starts_with("attach"));
        assert_eq!(attached.unwrap(), expected, "{words:?}");
    }
}

#[test]
fn a_root_is_free_only_after_its_last_job() {
    let shell = Shell::new();
    shell.create("dev");
    let root = shell.root("dev");
    let state = || shell.runtime.held().containers[&root].1.clone();
    let slow = Slow::new(&shell);
    thread::scope(|scope| {
        let words = ["exec", "dev", "--", "/bin/sh", "-c", &slow.script];
        let job = scope.spawn({
            let shell = &shell;
            move || shell.start(&words, false).0
        });
        slow.wait();
        assert_eq!(shell.code("remove dev --yes"), "environment-not-ready");
        // A shorter job ends in the meantime and does not take the root away from the first one.
        let (end, ..) = shell.start(&["exec", "dev", "--", "true"], false);
        assert_eq!(end, End::Program(0));
        assert_eq!(state(), "running");
        fs::write(&slow.finish, "").unwrap();
        assert_eq!(job.join().unwrap(), End::Program(5));
    });
    assert_eq!(state(), "exited");
    assert_eq!(shell.json("remove dev --yes")["status"], "success");
}

/// Every one of them finds the root idle, and only one may start it.
#[test]
fn users_of_an_idle_root_who_come_at_once_all_get_it() {
    let shell = Shell::new();
    shell.create("dev");
    let root = shell.root("dev");
    for _ in 0..10 {
        thread::scope(|scope| {
            let jobs = [(); 5]
                .map(|()| scope.spawn(|| shell.start(&["exec", "dev", "--", "true"], false)));
            for job in jobs {
                let (end, _, stderr) = job.join().unwrap();
                assert_eq!((end, stderr.as_str()), (End::Program(0), ""));
            }
        });
        assert_eq!(shell.runtime.held().containers[&root].1, "exited");
    }
}

/// All of them have the same approved plan and the same request.
#[test]
fn of_equal_requests_at_once_one_changes_the_root() {
    let shell = Shell::with_world();
    let line = "install jq --env work";
    let shown = shell.ask(&format!("{line} --dry-run"));
    let plan = shown["payload"]["plan"]["id"].as_str().unwrap();
    let line = format!("{line} --plan {plan} --request once");
    let results = thread::scope(|scope| {
        let jobs = [(); 4].map(|()| scope.spawn(|| shell.ask(&line)));
        jobs.map(|job| job.join().unwrap())
    });
    let count = |status: &str| results.iter().filter(|one| one["status"] == status).count();
    assert_eq!(
        (count("success"), count("unchanged")),
        (1, 3),
        "{results:#?}"
    );
    let receipt = |result: &Value| result["payload"]["receipt"].clone();
    assert!(
        results
            .iter()
            .all(|one| receipt(one) == receipt(&results[0]))
    );
    assert_eq!(shell.world().applied.load(Relaxed), 1);
}

#[test]
fn a_job_that_outlives_its_scud_keeps_the_root() {
    let shell = Shell::new();
    shell.create("dev");
    let root = shell.root("dev");
    let run = || shell.start(&["exec", "dev", "--", "true"], false).0;
    // As after the end of a Scud that was killed: no lease, but its program still runs.
    shell.runtime.held().programs = vec!["sleep".to_owned()];
    assert_eq!(run(), End::Program(0));
    assert_eq!(shell.runtime.held().containers[&root].1, "running");
    let observed = shell.json("inspect dev")["payload"]["observed"][0].clone();
    assert_eq!(
        (&observed["state"], &observed["processes"]),
        (&json!("running"), &json!(["sleep"]))
    );
    assert_eq!(shell.code("remove dev --yes"), "environment-not-ready");
    shell.runtime.held().programs.clear();
    assert_eq!(run(), End::Program(0));
    assert_eq!(shell.runtime.held().containers[&root].1, "exited");
    assert_eq!(shell.json("remove dev --yes")["status"], "success");
}

#[test]
fn a_root_whose_state_is_unknown_is_neither_stopped_nor_removed() {
    let shell = Shell::new();
    shell.create("dev");
    let root = shell.root("dev");
    shell.runtime.held().fails_at = Some("processes");
    let (end, ..) = shell.start(&["exec", "dev", "--", "true"], false);
    assert_eq!(end, End::Program(0));
    assert_eq!(shell.runtime.held().containers[&root].1, "running");
    let observed = shell.json("inspect dev")["payload"]["observed"][0].clone();
    assert_eq!(observed["processes"], Value::Null);

    shell.runtime.held().fails_at = Some("state");
    let before = shell.json("inspect dev");
    assert_eq!(before["payload"]["observed"][0]["state"], "unknown");
    assert_eq!(shell.code("remove dev --yes"), "runtime-failed");
    assert_eq!(shell.json("inspect dev"), before);
    assert!(shell.runtime.held().containers.contains_key(&root));
}

#[test]
fn looking_tells_stopped_from_missing_and_starts_nothing() {
    let shell = Shell::new();
    for name in ["idle", "active", "gone"] {
        shell.create(name);
    }
    let (active, gone) = (shell.root("active"), shell.root("gone"));
    shell.runtime.start(&active, &[]).unwrap();
    shell.runtime.held().containers.remove(&gone);
    shell.runtime.held().calls.clear();
    let list = shell.json("list");
    let observed = list["payload"]["observed"].as_array().unwrap();
    let states: Vec<_> = observed.iter().map(|root| &root["state"]).collect();
    assert_eq!(states, ["stopped", "running", "missing"]);
    // The record says ready for all three. It is about something else.
    for name in ["idle", "active", "gone"] {
        let found = shell.json(&format!("inspect {name}"));
        assert_eq!(found["payload"]["environment"]["state"], "ready");
    }
    let held = shell.runtime.held();
    let harmless = |call: &String| call.starts_with("state ") || call.starts_with("processes ");
    assert!(held.calls.iter().all(harmless), "{:?}", held.calls);
}

#[test]
fn an_old_removal_does_not_reach_the_next_environment_of_that_name() {
    let shell = Shell::new();
    shell.create("dev");
    let (_, preview, _) = shell.run("remove dev");
    let (_, request) = preview
        .trim_end()
        .split_once("exactly this: scud env ")
        .unwrap();
    assert_eq!(shell.json(request)["status"], "success");
    shell.create("dev");
    let (root, before) = (shell.root("dev"), shell.json("inspect dev"));
    assert_eq!(shell.code(request), "stale-generation");
    assert_eq!(shell.json("inspect dev"), before);
    assert!(shell.runtime.held().containers.contains_key(&root));
}

#[test]
fn a_project_is_shared_only_after_a_preview_and_never_replaced_by_more() {
    let mut shell = Shell::new();
    let home = shell.path("home");
    fs::create_dir_all(home.join("code/app")).unwrap();
    let home = fs::canonicalize(home).unwrap();
    let project = home.join("code/app");
    // Only what belongs to the user can be shared, and here that is whoever runs the tests.
    shell.uid = fs::metadata(&project).unwrap().uid();
    let create = "create dev --distro ubuntu --release 24.04";
    let asked = format!("{create} --share project:ro={}", project.display());

    let preview = shell.json(&asked);
    let added: Vec<_> = preview["payload"]["access"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["added"] == true)
        .collect();
    assert_eq!(added.len(), 1);
    assert_eq!(
        added[0]["effective"],
        format!("reads {} as /projects/app", project.display())
    );
    let (_, text, _) = shell.run(&asked);
    assert!(
        text.contains("no virtual machine") && text.contains("--yes"),
        "{text}"
    );
    assert_eq!(shell.calls(), Vec::<String>::new());
    for refused in [
        "home",
        "display",
        "network",
        &format!("project={}", home.display()),
    ] {
        assert_eq!(
            shell.code(&format!("{create} --share {refused} --yes")),
            "share-refused",
            "{refused}"
        );
    }
    assert_eq!(shell.calls(), Vec::<String>::new());

    let created = shell.json(&format!("{asked} --yes"));
    let shares = &created["payload"]["environment"]["generations"][0]["shares"];
    assert_eq!(*shares, preview["payload"]["shares"]);
    let given = |root: &str| shell.runtime.held().shares[root].clone();
    let first = shell.root("dev");
    assert_eq!(given(&first)[0].source, project.to_str().unwrap());
    assert_eq!(
        shell.json("inspect dev")["payload"]["access"],
        preview["payload"]["access"]
    );
    // A program starts where its caller is, if that is in the project. Being somewhere else gives
    // it nothing more, also beside the project or in a link to the outside.
    fs::create_dir(project.join("src")).unwrap();
    fs::create_dir(home.join("code/app-2")).unwrap();
    for (place, expected) in [
        ("code/app", "/projects/app"),
        ("code/app/src", "/projects/app/src"),
        ("code", "/home"),
        ("code/app-2", "/home"),
        ("", "/home"),
    ] {
        shell.directory_of_caller = Some(home.join(place).components().collect());
        let (end, ..) = shell.start(&["exec", "dev", "--", "true"], false);
        assert_eq!(end, End::Program(0));
        assert_eq!(shell.runtime.held().started_in, expected, "{place}");
        let shares = &shell.runtime.held().shares[&first];
        assert_eq!(
            (shares.len(), &shares[0].source[..]),
            (1, project.to_str().unwrap())
        );
    }
    fs::remove_dir(project.join("src")).unwrap();
    // The project is replaced while the root runs. The root still has the old one.
    let old = home.join("code/old");
    fs::rename(&project, &old).unwrap();
    fs::create_dir(&project).unwrap();
    fs::create_dir(project.join("new")).unwrap();
    shell.runtime.held().moved = Some(old.clone());
    shell.calls();
    for place in [project.join("new"), project.clone()] {
        shell.directory_of_caller = Some(place);
        let (end, _, errors) = shell.start(&["exec", "dev", "--", "true"], false);
        assert_eq!(end, End::Program(125));
        let reason = "was replaced while the root runs";
        assert!(errors.contains(reason), "{errors}");
    }
    assert!(!shell.calls().iter().any(|call| call.starts_with("attach")));
    // The next start of the root has the new one.
    shell.runtime.held().moved = None;
    let (end, ..) = shell.start(&["exec", "dev", "--", "true"], false);
    assert_eq!(end, End::Program(0));
    fs::remove_dir_all(&project).unwrap();
    fs::rename(&old, &project).unwrap();
    // Nobody else gets a directory in it, where a program of this one could exchange it.
    fs::create_dir(project.join("part")).unwrap();
    let inner = format!(
        "create second --distro ubuntu --release 24.04 --share project={}/part",
        project.display()
    );
    assert_eq!(shell.code(&inner), "share-refused");
    fs::remove_dir(project.join("part")).unwrap();
    // A new root gets the same, and none is made if that is not there any more.
    shell.json("rebuild dev");
    assert_eq!(given(&shell.root("dev")), given(&first));
    fs::remove_dir(&project).unwrap();
    shell.calls();
    assert_eq!(shell.code("rebuild dev"), "share-refused");
    assert_eq!(shell.calls(), Vec::<String>::new());
    shell.json("rebuild dev --private");
    assert_eq!(given(&shell.root("dev")), Vec::new());

    // Without a request there is nothing to agree to.
    shell.create("other");
    assert_eq!(given(&shell.root("other")), Vec::new());
}
