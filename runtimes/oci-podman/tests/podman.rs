//! The adapter against the real Podman, without root.
//!
//! These tests are ignored by default, because they download images and create containers. CI runs
//! them. They use the storage of the user who runs them and remove what they create there, except
//! the images. `SCUD_TEST_IMAGES` and `SCUD_TEST_IMPOSTOR` name other image lists than the
//! approved one and `fixtures/impostor.json`.

use std::{
    env, fs,
    os::unix::fs::{PermissionsExt, symlink},
    process::Command,
    thread,
    time::{Duration, SystemTime},
};

use scud_core::{
    CheckpointId, CheckpointRequester, EnvironmentError, EnvironmentState, EnvironmentView,
    InstalledPackage, Owner, Share, Timestamp,
};
use scud_runtime::{
    ApprovedImages, Built, Checkpoints, Container, Environments, Order, RootImage, Runtime, prove,
};
use scud_runtime_podman::Podman;
use scud_store::{EnvironmentRegistry, Place};
use tempfile::TempDir;

struct Lab {
    directory: TempDir,
    podman: Podman,
    images: ApprovedImages,
}

fn list(variable: &str, default: &str) -> ApprovedImages {
    let text = env::var_os(variable).map(|path| fs::read_to_string(path).unwrap());
    ApprovedImages::from_json(text.as_deref().unwrap_or(default)).unwrap()
}

fn approved() -> ApprovedImages {
    list(
        "SCUD_TEST_IMAGES",
        include_str!("../../../crates/scud-runtime/images.json"),
    )
}

/// Asks Podman directly, not through the adapter.
fn podman(arguments: &[&str]) -> String {
    let output = Command::new("/usr/bin/podman")
        .args(arguments)
        .output()
        .unwrap();
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{arguments:?}: {error}");
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

impl Lab {
    fn new(images: ApprovedImages) -> Self {
        Self {
            directory: tempfile::tempdir().unwrap(),
            podman: Podman::default(),
            images,
        }
    }

    fn registry(&self) -> EnvironmentRegistry {
        let uid = rustix::process::geteuid().as_raw();
        EnvironmentRegistry::new(self.directory.path(), Owner::User { uid }, "test")
    }

    fn with<T>(&self, use_them: impl FnOnce(&Environments) -> T) -> T {
        use_them(&Environments {
            registry: &self.registry(),
            runtime: &self.podman,
            images: &self.images,
            now: &|| Timestamp::from(SystemTime::now()),
        })
    }

    fn build(&self, place: Place, request: &str) -> Result<Built, EnvironmentError> {
        self.build_from(place, request, None)
    }

    fn build_from(
        &self,
        place: Place,
        request: &str,
        restore: Option<CheckpointId>,
    ) -> Result<Built, EnvironmentError> {
        let order = Order {
            request_id: request.parse().unwrap(),
            place,
            distribution: "ubuntu".parse().unwrap(),
            release: "24.04".to_owned(),
            arch: env::consts::ARCH.to_owned(),
            shares: Vec::new(),
            restore,
        };
        self.with(|environments| environments.build(&order, &mut |line| println!("{line}")))
    }

    fn create(&self) -> Result<Built, EnvironmentError> {
        self.build(Place::New("dev".parse().unwrap()), "r1")
    }

    fn only(&self) -> EnvironmentView {
        let [view] = &self.registry().read().unwrap().views()[..] else {
            panic!("not one environment")
        };
        view.clone()
    }

    /// Removes the environment and then, as only a person may, its data.
    fn remove(&self, view: &EnvironmentView) {
        self.with(|environments| environments.remove(&view.identity(), &mut |_| {}))
            .unwrap();
        for volume in &view.environment.data_volumes {
            podman(&["volume", "rm", volume]);
        }
    }

    /// Fails unless nothing of the one environment is left in Podman.
    fn assert_gone(&self) {
        let view = self.only();
        assert_eq!(view.state, EnvironmentState::Failed);
        assert_eq!(view.environment.current, None);
        let id = view.environment.environment_id.as_str();
        let label = format!("label=io.github.astraive.scud.owner={id}");
        assert_eq!(podman(&["ps", "--all", "--quiet", "--filter", &label]), "");
        assert_eq!(podman(&["volume", "ls", "--quiet", "--filter", &label]), "");
    }
}

#[test]
#[ignore = "needs rootless Podman"]
fn a_container_is_created_and_retired() {
    let lab = Lab::new(approved());
    let report = lab.podman.probe();
    println!("{report:#?}");
    assert!(report.is_ready() && report.cycle.is_none());
    let image = lab.images.any(env::consts::ARCH).unwrap();
    let cycle = prove(&lab.podman, &image, &mut |line| println!("{line}")).unwrap();
    println!("{cycle:#?}");
    assert_eq!(cycle.states, ["created", "running", "exited", "absent"]);
    // A container sees as many IDs as the report promised.
    assert_eq!(Some(cycle.mapping), report.mapping);
    let all = podman(&["ps", "--all", "--no-trunc", "--format", "{{.ID}}"]);
    assert!(!all.contains(&cycle.container_id));
}

#[test]
#[ignore = "needs rootless Podman"]
fn a_root_is_built_replaced_and_removed() {
    let lab = Lab::new(approved());
    let first = lab.create().unwrap().environment;
    assert_eq!(first.state, EnvironmentState::Ready);
    let root = first.environment.root().clone();
    println!("{:#?}\n{:#?}", root.image, root.guest);

    // Podman and the guest say the same as the record.
    let name = root.root.as_str();
    let volume = first.environment.data_volumes[0].as_str();
    let inspect = |format| podman(&["container", "inspect", "--format", format, name]);
    assert_eq!(inspect("{{.State.Status}}"), "exited");
    assert_eq!(
        inspect("{{range .Mounts}}{{.Type}} {{.Name}} {{.Destination}};{{end}}"),
        format!("volume {volume} /home;")
    );
    assert_eq!(inspect("{{.HostConfig.Privileged}}"), "false");
    podman(&["start", name]);
    let inside = |command: &[&str]| podman(&[&["exec", name], command].concat());
    let packages = inside(&["dpkg-query", "-W", "-f", "${Package} ${Version}\\n"]);
    let recorded = root.starting_inventory.as_ref().unwrap();
    let line = |package: &InstalledPackage| format!("{} {}", package.name, package.version_raw);
    let mut recorded: Vec<_> = recorded.iter().map(line).collect();
    let mut found: Vec<_> = packages.lines().map(str::to_owned).collect();
    recorded.sort();
    found.sort();
    println!("{} packages", found.len());
    assert_eq!(recorded, found);
    let guest = root.guest.as_ref().unwrap();
    let keyring = &guest.keyrings[0];
    assert!(inside(&["sha256sum", &keyring.path]).starts_with(&keyring.sha256));
    assert!(inside(&["cat", "/etc/os-release"]).contains("VERSION_ID=\"24.04\""));

    // Its data outlives the root, a change outside `/home` does not.
    inside(&["sh", "-c", "echo mine > /home/note; echo old > /etc/note"]);
    podman(&["stop", "--time=0", name]);
    let successor = Place::Successor(first.identity());
    let second = lab.build(successor.clone(), "r2").unwrap().environment;
    let new = second.environment.root().root.clone();
    podman(&["start", &new]);
    assert_eq!(podman(&["exec", &new, "cat", "/home/note"]), "mine");
    assert_eq!(podman(&["exec", &new, "find", "/etc", "-name", "note"]), "");
    podman(&["stop", "--time=0", &new]);
    let old = lab.registry().read().unwrap().current(&first.identity());
    assert!(matches!(old, Err(EnvironmentError::StaleGeneration { .. })));
    assert!(matches!(
        lab.build(successor, "r3"),
        Err(EnvironmentError::StaleGeneration { .. })
    ));

    lab.with(|environments| environments.remove(&second.identity(), &mut |_| {}))
        .unwrap();
    for root in [name, new.as_str()] {
        assert_eq!(lab.podman.state(root).unwrap(), "absent");
    }
    assert_eq!(
        podman(&["volume", "inspect", "--format", "{{.Name}}", volume]),
        volume
    );
    podman(&["volume", "rm", volume]);
}

/// Podman hands the options of a mount on to the program that starts the container, and not every
/// one accepts the same.
#[test]
#[ignore = "needs rootless Podman, crun and runc"]
fn every_qualified_oci_runtime_starts_a_later_root() {
    for runtime in ["crun", "runc"] {
        let mut lab = Lab::new(approved());
        let settings = lab.directory.path().join("containers.conf");
        fs::write(&settings, format!("[engine]\nruntime = \"{runtime}\"\n")).unwrap();
        lab.podman = Podman::default().with_variable("CONTAINERS_CONF", settings);
        let report = lab.podman.probe();
        println!("{:?}", report.oci_runtime);
        assert!(report.oci_runtime.as_ref().unwrap().starts_with(runtime));
        assert!(report.is_ready(), "{:?}", report.problems);

        let first = lab.create().unwrap().environment;
        let root = first.environment.root().root.clone();
        let inside = |root: &str, script: &str| {
            lab.podman.start(root, &[]).unwrap();
            let text = lab.podman.run(root, &["/bin/sh", "-c", script]).unwrap();
            lab.podman.stop(root).unwrap();
            text.trim_end().to_owned()
        };
        // Ubuntu's image has a directory in `/home`, and only the first root brings it.
        assert_eq!(inside(&root, "ls /home; rm -rf /home/*"), "ubuntu");
        let checkpoints = Checkpoints {
            registry: &lab.registry(),
            runtime: &lab.podman,
        };
        let taken = checkpoints.take(
            &first.identity(),
            CheckpointRequester::User,
            None,
            Timestamp::from(SystemTime::now()),
            &mut |line| println!("{line}"),
        );
        let checkpoint = taken.unwrap().checkpoint.id;
        let successor = Place::Successor(first.identity());
        let second = lab.build(successor, "r2").unwrap().environment;
        assert_eq!(inside(&second.environment.root().root, "ls -A /home"), "");
        let successor = Place::Successor(second.identity());
        let third = lab.build_from(successor, "r3", Some(checkpoint));
        let third = third.unwrap().environment;
        assert_eq!(inside(&third.environment.root().root, "ls -A /home"), "");
        lab.remove(&third);
    }
}

#[test]
#[ignore = "needs rootless Podman"]
fn the_same_request_twice_makes_one_container() {
    let lab = Lab::new(approved());
    let results: Vec<_> = thread::scope(|scope| {
        let runs: Vec<_> = (0..2)
            .map(|_| {
                scope.spawn(|| {
                    loop {
                        match lab.create() {
                            Err(EnvironmentError::Busy(_)) => {}
                            done => return done.unwrap(),
                        }
                    }
                })
            })
            .collect();
        runs.into_iter().map(|run| run.join().unwrap()).collect()
    });
    let view = lab.only();
    assert!(results.iter().all(|built| built.environment == view));
    let steps: Vec<_> = results
        .iter()
        .map(|built| built.transitions.len())
        .collect();
    assert_eq!(
        steps.iter().sum::<usize>(),
        2,
        "one of them built it: {steps:?}"
    );
    let id = view.environment.environment_id.as_str();
    let label = format!("label=io.github.astraive.scud.owner={id}");
    assert_eq!(
        podman(&["ps", "--all", "--quiet", "--filter", &label])
            .lines()
            .count(),
        1
    );
    lab.remove(&view);
}

#[test]
#[ignore = "needs rootless Podman"]
fn debian_with_apt_does_not_pass_for_ubuntu() {
    let lab = Lab::new(list(
        "SCUD_TEST_IMPOSTOR",
        include_str!("fixtures/impostor.json"),
    ));
    let refused = lab.create();
    println!("{refused:?}");
    let Err(EnvironmentError::GuestMismatch(differences)) = refused else {
        panic!("it passed")
    };
    assert!(
        differences[0].contains("`debian` instead of `ubuntu`"),
        "{differences:?}"
    );
    lab.assert_gone();
}

#[test]
#[ignore = "needs rootless Podman"]
fn another_digest_or_owner_is_refused() {
    let genuine = approved();
    let image = genuine.any(env::consts::ARCH).unwrap().image;
    let podman_adapter = Podman::default();
    podman_adapter.acquire(&image, &mut |_| {}).unwrap();

    // The approved list does not contain this entry.
    let mut other = image.clone();
    other.manifest_digest = format!("sha256:{}", "0".repeat(64)).parse().unwrap();
    let refused = podman_adapter.acquire(&other, &mut |_| {});
    assert!(
        matches!(refused, Err(EnvironmentError::ImageMismatch(_))),
        "{refused:?}"
    );
    // The same content is here, but not from this origin.
    let mut moved = image.clone();
    moved.origin = "registry.example.invalid/ubuntu".to_owned();
    let refused = podman_adapter.acquire(&moved, &mut |_| {});
    println!("{refused:?}");
    assert!(refused.is_err());

    // Scud removes only what carries its own mark.
    let name = format!("scud-test-{}", std::process::id());
    let container = Container {
        name: &name,
        owner: "one",
        image: RootImage::Approved(&image),
        home: None,
        shares: &[],
    };
    podman_adapter.create(&container).unwrap();
    assert!(podman_adapter.remove(&name, "two").is_err());
    assert_eq!(podman_adapter.state(&name).unwrap(), "created");
    podman_adapter.remove(&name, "one").unwrap();
    podman_adapter.remove(&name, "one").unwrap();
    assert_eq!(podman_adapter.state(&name).unwrap(), "absent");
    podman(&["volume", "create", &name]);
    assert!(podman_adapter.remove_volume(&name, "one").is_err());
    let with_home = Container {
        home: Some(&name),
        ..container
    };
    assert!(
        podman_adapter.create(&with_home).is_err(),
        "a volume of someone else is not used"
    );
    podman(&["volume", "rm", &name]);
}

/// What a `containers.conf` can give every container, and how Scud names it.
const HOSTILE: [(&str, &str); 10] = [
    ("devices = [\"/dev/fuse\"]", "in /dev fuse"),
    (
        "default_capabilities = [\"CHOWN\", \"SETUID\", \"SYS_ADMIN\"]",
        "the capability CAP_SYS_ADMIN",
    ),
    (
        "seccomp_profile = \"unconfined\"",
        "system calls without a filter",
    ),
    ("env_host = true", "the variables"),
    ("env = [\"TOKEN=secret\"]", "the variables TOKEN"),
    ("volumes = [\"/etc:/mnt/etc:ro\"]", "a mount at /mnt/etc"),
    ("netns = \"host\"", "the host's network"),
    ("pidns = \"host\"", "the host's processes"),
    ("ipcns = \"host\"", "the host's shared memory"),
    ("utsns = \"host\"", "the host's name"),
];

#[test]
#[ignore = "needs rootless Podman"]
fn the_settings_of_the_user_give_a_container_nothing() {
    let image = approved().any(env::consts::ARCH).unwrap();
    let home = tempfile::tempdir().unwrap();
    let settings = home.path().join("containers");
    fs::create_dir(&settings).unwrap();
    let write = |lines: &[&str]| {
        let text = format!("[containers]\n{}\n", lines.join("\n"));
        fs::write(settings.join("containers.conf"), text).unwrap();
    };
    // Podman finds the file where it looks for the user's settings. Scud's containers do not.
    write(&HOSTILE.map(|(line, _)| line));
    let adapter = Podman::default().with_variable("XDG_CONFIG_HOME", home.path());
    let cycle = prove(&adapter, &image, &mut |_| {}).unwrap();
    assert_eq!(cycle.states, ["created", "running", "exited", "absent"]);

    // If Podman followed such a setting anyway, Scud would notice each of them.
    let forced = adapter.with_variable("CONTAINERS_CONF", settings.join("containers.conf"));
    for (line, expected) in HOSTILE {
        write(&[line]);
        let refused = prove(&forced, &image, &mut |_| {}).unwrap_err().to_string();
        println!("{line}: {refused}");
        assert!(refused.contains(expected), "{line}: {refused}");
        assert!(!refused.contains("secret"), "{refused}");
    }

    // No option of Podman turns this file off, and Podman does not report what it mounts.
    let home = tempfile::tempdir().unwrap();
    let settings = home.path().join(".config/containers");
    fs::create_dir_all(&settings).unwrap();
    fs::write(settings.join("mounts.conf"), "/etc/pam.d:/run/pam.d\n").unwrap();
    let data = podman(&["info", "--format", "{{.Store.GraphRoot}}"]);
    let data = data.strip_suffix("/containers/storage").unwrap();
    let adapter = Podman::default()
        .with_variable("HOME", home.path())
        .with_variable("XDG_DATA_HOME", data);
    let refused = prove(&adapter, &image, &mut |_| {})
        .unwrap_err()
        .to_string();
    println!("mounts.conf: {refused}");
    assert!(refused.contains("mounts at /run/pam.d"), "{refused}");
}

#[test]
#[ignore = "needs rootless Podman"]
fn a_shared_directory_is_the_one_that_was_meant() {
    let image = approved().any(env::consts::ARCH).unwrap().image;
    let directory = tempfile::tempdir().unwrap();
    let place = fs::canonicalize(directory.path()).unwrap();
    for name in ["app", "secret"] {
        fs::create_dir(place.join(name)).unwrap();
        fs::write(place.join(name).join("name"), name).unwrap();
    }
    let exchange = || {
        fs::rename(place.join("app"), place.join("away")).unwrap();
        symlink(place.join("secret"), place.join("app")).unwrap();
    };
    let restore = || {
        fs::remove_file(place.join("app")).unwrap();
        fs::rename(place.join("away"), place.join("app")).unwrap();
    };
    let shares = [Share {
        source: place.join("app").to_str().unwrap().to_owned(),
        target: "/projects/app".to_owned(),
        read_only: false,
    }];
    let adapter = Podman::default();
    adapter.acquire(&image, &mut |_| {}).unwrap();
    let name = format!("scud-test-shared-{}", std::process::id());
    adapter
        .create(&Container {
            name: &name,
            owner: "one",
            image: RootImage::Approved(&image),
            home: None,
            shares: &shares,
        })
        .unwrap();
    let is_refused = |adapter: &Podman, reason: &str| {
        let refused = adapter.start(&name, &shares);
        println!("{refused:?}");
        let Err(EnvironmentError::ShareRefused(problems)) = refused else {
            panic!("it started")
        };
        assert!(problems[0].contains(reason), "{problems:?}");
    };

    exchange();
    is_refused(&adapter, "is not the directory");
    assert_eq!(adapter.state(&name).unwrap(), "created");
    restore();

    // Whoever is fast enough does it after the look and before Podman follows the link.
    let late = place.join("podman");
    let script = format!(
        "#!/bin/sh\nif [ \"$1\" = start ]; then\n    cd {0} && mv app away && ln -s secret app\nfi\n\
         exec /usr/bin/podman \"$@\"\n",
        place.display()
    );
    fs::write(&late, script).unwrap();
    fs::set_permissions(&late, fs::Permissions::from_mode(0o755)).unwrap();
    is_refused(&Podman::new(&late), "was exchanged");
    assert_eq!(adapter.state(&name).unwrap(), "exited");
    restore();

    adapter.start(&name, &shares).unwrap();
    let read = ["/usr/bin/cat", "/projects/app/name"];
    assert_eq!(adapter.run(&name, &read).unwrap(), "app");
    adapter.discard(&name, "one").unwrap();
}

#[test]
#[ignore = "needs rootless Podman"]
fn a_container_with_processes_is_not_removed() {
    let image = approved().any(env::consts::ARCH).unwrap().image;
    let adapter = Podman::default();
    adapter.acquire(&image, &mut |_| {}).unwrap();
    let name = format!("scud-test-running-{}", std::process::id());
    adapter
        .create(&Container {
            name: &name,
            owner: "one",
            image: RootImage::Approved(&image),
            home: None,
            shares: &[],
        })
        .unwrap();
    adapter.start(&name, &[]).unwrap();
    let refused = adapter.remove(&name, "one");
    println!("{refused:?}");
    assert!(refused.is_err());
    assert_eq!(adapter.state(&name).unwrap(), "running");
    podman(&["pause", &name]);
    let refused = adapter.remove(&name, "one");
    println!("{refused:?}");
    assert!(refused.is_err());
    assert_eq!(adapter.state(&name).unwrap(), "paused");
    podman(&["unpause", &name]);
    // It is too young to be something that a killed command left.
    assert_eq!(adapter.abandoned("one").unwrap(), Vec::<String>::new());
    thread::sleep(Duration::from_secs(2));
    let label = "label=io.github.astraive.scud.owner=one";
    let old = ["ps", "--all", "--filter", label, "--format={{.Names}}"];
    assert_eq!(podman(&[&old[..], &["--filter=until=1s"]].concat()), name);
    assert!(adapter.discard(&name, "two").is_err());
    adapter.discard(&name, "one").unwrap();
    assert_eq!(adapter.state(&name).unwrap(), "absent");
}
