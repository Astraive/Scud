//! The registry of environments on synthetic roots. No container runtime takes part.

use std::{
    env, fs,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use scud_core::{
    BaseImage, CheckpointRequester, EnvironmentError, EnvironmentName, EnvironmentState,
    EnvironmentView, Generation, GuestIdentity, InstallReason, InstalledPackage, Owner, Scope,
    Share, StorageKind, StoredCheckpoint, TargetIdentity, Timestamp, Transition,
};
use scud_store::{Allocation, EnvironmentRegistry, NewRoot, Place, RootLock, Snapshot, resolve};
use tempfile::TempDir;

const ALICE: Owner = Owner::User { uid: 1000 };

fn registry(directory: &TempDir, owner: Owner) -> EnvironmentRegistry {
    let name = match owner {
        Owner::System => "system".to_owned(),
        Owner::User { uid } => uid.to_string(),
    };
    EnvironmentRegistry::new(directory.path().join(name), owner, "test")
}

fn name(text: &str) -> EnvironmentName {
    text.parse().unwrap()
}

/// A root on the base image whose digest repeats `image`.
fn new_root(request: &str, image: char) -> NewRoot {
    let digest = |digit: char| {
        let digits: String = std::iter::repeat_n(digit, 64).collect();
        format!("sha256:{digits}").parse().unwrap()
    };
    NewRoot {
        request_id: request.parse().unwrap(),
        created_at: Timestamp::from(std::time::UNIX_EPOCH),
        distribution: "ubuntu".parse().unwrap(),
        release: "24.04".to_owned(),
        arch: "x86_64".to_owned(),
        image: BaseImage {
            origin: "docker.io/library/ubuntu".to_owned(),
            tag: "24.04".to_owned(),
            index_digest: digest('e'),
            manifest_digest: digest(image),
        },
        restored_from: None,
        repositories: Vec::new(),
        shares: Vec::new(),
        backend: "podman".parse().unwrap(),
        backend_version: "4.9.3".to_owned(),
    }
}

fn guest() -> GuestIdentity {
    GuestIdentity {
        distribution: "ubuntu".to_owned(),
        release: "24.04".to_owned(),
        package_arch: "amd64".to_owned(),
        tools: [("apt", "2.8.3"), ("dpkg", "1.22.6ubuntu6.5")]
            .map(|(name, version)| (name.to_owned(), version.to_owned()))
            .into(),
        repositories: Vec::new(),
        keyrings: Vec::new(),
    }
}

fn packages(version: &str) -> Vec<InstalledPackage> {
    vec![InstalledPackage {
        name: "apt".to_owned(),
        version_raw: version.to_owned(),
        arch: "amd64".to_owned(),
        reason: InstallReason::Explicit,
        incomplete: None,
    }]
}

fn allocate(
    registry: &EnvironmentRegistry,
    place: &Place,
    root: NewRoot,
) -> (RootLock, Transition) {
    match registry.allocate(place, root).unwrap() {
        Allocation::New(lock, transition) => (lock, transition),
        Allocation::Existing(id, _) => panic!("{id} exists"),
    }
}

/// A ready environment.
fn create(registry: &EnvironmentRegistry, text: &str, image: char) -> EnvironmentView {
    let request = format!("create-{}", registry.read().unwrap().revision());
    let (lock, _) = allocate(registry, &Place::New(name(text)), new_root(&request, image));
    registry.promote(&lock, guest(), packages("1")).unwrap();
    find(registry, text)
}

fn find(registry: &EnvironmentRegistry, reference: &str) -> EnvironmentView {
    resolve(&[registry.read().unwrap()], reference, None).unwrap()
}

fn successor(target: &TargetIdentity) -> Place {
    Place::Successor(target.clone())
}

#[test]
fn a_moved_name_never_moves_an_id() {
    let directory = tempfile::tempdir().unwrap();
    let (alice, system) = (
        registry(&directory, ALICE),
        registry(&directory, Owner::System),
    );
    let first = create(&alice, "dev", 'a');
    let recorded = first.identity();

    let moved = alice.rename(&recorded, &name("old-dev")).unwrap();
    assert_eq!(moved.name_before, Some(name("dev")));
    assert_eq!(moved.name_after, Some(name("old-dev")));
    assert_eq!(moved.current_before, moved.current_after);
    assert_eq!(
        moved.registry_revision_after,
        moved.registry_revision_before + 1
    );
    // The old spelling now belongs to another root of the same owner and to one of another owner.
    let second = create(&alice, "dev", 'a');
    let third = create(&system, "dev", 'a');
    let found = alice.read().unwrap().current(&recorded).unwrap();
    assert_eq!(found.environment, first.environment);
    assert_eq!(found.name, Some(name("old-dev")));

    let places = [alice.read().unwrap(), system.read().unwrap()];
    let id = |view: &EnvironmentView| view.environment.environment_id.clone();
    assert_eq!(
        resolve(&places, "dev", None),
        Err(EnvironmentError::Ambiguous {
            name: "dev".to_owned(),
            found: vec![(Scope::User, id(&second)), (Scope::System, id(&third))],
        })
    );
    for (scope, expected) in [(Scope::User, &second), (Scope::System, &third)] {
        assert_eq!(
            id(&resolve(&places, "dev", Some(scope)).unwrap()),
            id(expected)
        );
    }
    for view in [&first, &second, &third] {
        assert_eq!(
            id(&resolve(&places, id(view).as_str(), None).unwrap()),
            id(view)
        );
    }
}

#[test]
fn names_are_unique_for_one_owner_and_never_look_like_ids() {
    let directory = tempfile::tempdir().unwrap();
    let alice = registry(&directory, ALICE);
    let first = create(&alice, "dev", 'a');
    let id = first.environment.environment_id.clone();
    let taken = EnvironmentError::NameTaken {
        name: name("dev"),
        environment: id.clone(),
    };
    let refused = alice.allocate(&Place::New(name("dev")), new_root("again", 'a'));
    assert_eq!(refused.err(), Some(taken.clone()));
    let other = create(&alice, "other", 'a');
    assert_eq!(alice.rename(&other.identity(), &name("dev")), Err(taken));
    for reserved in [name("native"), name(id.as_str())] {
        let refused = alice.allocate(&Place::New(reserved.clone()), new_root("again", 'a'));
        assert_eq!(
            refused.err(),
            Some(EnvironmentError::ReservedName(reserved.clone()))
        );
        assert_eq!(
            alice.rename(&other.identity(), &reserved),
            Err(EnvironmentError::ReservedName(reserved))
        );
    }
}

#[test]
fn another_owner_or_runtime_is_refused() {
    let directory = tempfile::tempdir().unwrap();
    let alice = registry(&directory, ALICE);
    let view = create(&alice, "dev", 'a');
    let snapshot = alice.read().unwrap();
    let refused = |target: &TargetIdentity, what| {
        let environment = view.environment.environment_id.clone();
        let expected = EnvironmentError::OtherAuthority { environment, what };
        assert_eq!(snapshot.current(target), Err(expected.clone()));
        assert_eq!(alice.claim(target).err(), Some(expected));
    };
    for owner in [Owner::System, Owner::User { uid: 1001 }] {
        refused(
            &TargetIdentity {
                owner,
                ..view.identity()
            },
            "owner",
        );
    }
    let backend = "docker".parse().unwrap();
    refused(
        &TargetIdentity {
            backend,
            ..view.identity()
        },
        "container runtime",
    );

    // Neither does a whole registry pass for that of another owner, nor one entry in it.
    let path = directory.path().join("1000/registry.json");
    let contents = fs::read_to_string(&path).unwrap();
    let bob = Owner::User { uid: 1001 };
    let as_bob = EnvironmentRegistry::new(directory.path().join("1000"), bob, "test");
    assert!(matches!(as_bob.read(), Err(EnvironmentError::Record(_))));
    assert_eq!(contents.matches("\"ownerUid\":1000").count(), 2);
    fs::write(
        &path,
        contents.replacen("\"ownerUid\":1000", "\"ownerUid\":1001", 1),
    )
    .unwrap();
    assert!(matches!(
        as_bob.read(),
        Err(EnvironmentError::OtherAuthority { .. })
    ));
    fs::write(&path, contents.replace("\"format\":2", "\"format\":3")).unwrap();
    assert!(matches!(alice.read(), Err(EnvironmentError::Record(_))));
}

#[test]
fn an_old_generation_stays_readable_and_reaches_nothing_new() {
    let directory = tempfile::tempdir().unwrap();
    let alice = registry(&directory, ALICE);
    let first = create(&alice, "dev", 'a');
    let old = first.identity();
    let (lock, _) = allocate(&alice, &successor(&old), new_root("rebuild", 'b'));
    // While the successor is being built, the old generation is the one that counts.
    assert_eq!(
        alice
            .read()
            .unwrap()
            .usable(&old)
            .unwrap()
            .environment
            .current,
        Some(Generation(1))
    );
    let switched = alice.promote(&lock, guest(), packages("2")).unwrap();
    drop(lock);
    assert_eq!(
        (switched.current_before, switched.current_after),
        (Some(Generation(1)), Some(Generation(2)))
    );

    let now = find(&alice, "dev");
    let [before, after] = &now.environment.generations[..] else {
        panic!()
    };
    let mut expected = first.environment.generations[0].clone();
    expected.state = EnvironmentState::Superseded;
    assert_eq!(*before, expected);
    assert_ne!(before.root, after.root);
    assert_ne!(before.image, after.image);
    assert_eq!(after.starting_inventory, Some(packages("2")));
    assert_eq!(first.environment.data_volumes, now.environment.data_volumes);

    let contents = fs::read(directory.path().join("1000/registry.json")).unwrap();
    let stale = EnvironmentError::StaleGeneration {
        environment: old.environment_id.clone(),
        asked: Generation(1),
        current: Some(Generation(2)),
    };
    assert_eq!(alice.read().unwrap().usable(&old), Err(stale.clone()));
    assert_eq!(alice.claim(&old).err(), Some(stale.clone()));
    assert_eq!(alice.rename(&old, &name("new")), Err(stale.clone()));
    let refused = alice.allocate(&successor(&old), new_root("again", 'b'));
    assert_eq!(refused.err(), Some(stale));
    assert_eq!(
        fs::read(directory.path().join("1000/registry.json")).unwrap(),
        contents
    );
}

#[test]
fn every_writable_place_has_one_owner_and_data_is_never_retired() {
    let directory = tempfile::tempdir().unwrap();
    let alice = registry(&directory, ALICE);
    let (one, two) = (create(&alice, "one", 'a'), create(&alice, "two", 'a'));
    let (id_one, id_two) = (
        &one.environment.environment_id,
        &two.environment.environment_id,
    );
    let snapshot = alice.read().unwrap();
    let storage = snapshot.storage();
    let [image, _, _, _, _] = &storage[..] else {
        panic!("{storage:?}")
    };
    assert_eq!((image.kind, &image.owner), (StorageKind::BaseImage, &None));
    let mut users = vec![id_one.clone(), id_two.clone()];
    users.sort();
    assert_eq!(image.used_by, users);
    for view in [&one, &two] {
        let environment = &view.environment;
        for name in [
            &environment.generations[0].root,
            &environment.data_volumes[0],
        ] {
            let [item] = &storage
                .iter()
                .filter(|item| item.name == *name)
                .collect::<Vec<_>>()[..]
            else {
                panic!("{name}")
            };
            assert_eq!(item.owner.as_ref(), Some(&environment.environment_id));
        }
    }

    // The shared image outlives the first root. Nothing that is taken away is anyone's data.
    let volumes = [
        &one.environment.data_volumes[0],
        &two.environment.data_volumes[0],
    ];
    for (view, last) in [(&one, false), (&two, true)] {
        let id = &view.environment.environment_id;
        let retirement = alice.read().unwrap().retirement(id).unwrap();
        assert_eq!(
            retirement.roots,
            [view.environment.generations[0].root.clone()]
        );
        assert_eq!(retirement.kept_volumes, view.environment.data_volumes);
        assert_eq!(retirement.unused_images.len(), usize::from(last));
        assert!(
            volumes
                .iter()
                .all(|volume| !retirement.roots.contains(volume))
        );
        let lock = alice.claim(&view.identity()).unwrap();
        alice.begin_removal(&lock).unwrap();
        alice.finish_removal(&lock).unwrap();
    }
    let left = alice.read().unwrap().storage();
    assert!(left.iter().all(|item| item.kind == StorageKind::DataVolume));
    assert_eq!(left.len(), 2, "the record still says whose data it is");

    // Two owners for one place are refused wherever they come from.
    let path = directory.path().join("1000/registry.json");
    let contents = fs::read_to_string(&path).unwrap();
    fs::write(&path, contents.replace(volumes[1].as_str(), volumes[0])).unwrap();
    assert_eq!(
        alice.read().err(),
        Some(EnvironmentError::StorageOwned {
            name: volumes[0].clone(),
            owner: id_one.clone()
        })
    );
}

#[test]
fn an_interrupted_change_makes_a_root_unavailable() {
    use EnvironmentState::{NeedsRepair, Ready, Removing, Running, Updating};
    let directory = tempfile::tempdir().unwrap();
    let alice = registry(&directory, ALICE);
    let target = create(&alice, "dev", 'a').identity();
    let usable = || alice.read().unwrap().usable(&target).is_ok();

    let lock = alice.claim(&target).unwrap();
    for (next, is_usable) in [
        (Running, true),
        (Ready, true),
        (Updating, false),
        (Ready, true),
    ] {
        let step = alice.advance(&lock, next).unwrap();
        assert_eq!(step.state_after, next);
        assert_eq!(usable(), is_usable, "{next}");
    }
    alice.advance(&lock, Updating).unwrap();
    assert!(
        alice.interrupted().unwrap().is_empty(),
        "its process is alive"
    );
    drop(lock);

    // The process is gone and nobody has looked yet: the root is already unavailable.
    assert!(!usable());
    let [(lock, Updating)] = &alice.interrupted().unwrap()[..] else {
        panic!()
    };
    alice.advance(lock, NeedsRepair).unwrap();
    assert!(!usable());
    assert_eq!(
        alice.advance(lock, Running),
        Err(EnvironmentError::IllegalTransition {
            from: NeedsRepair,
            to: Running
        })
    );
    // A repair is a change like any other, and can be interrupted like one.
    alice.advance(lock, Updating).unwrap();
    assert!(!usable());
    alice.advance(lock, NeedsRepair).unwrap();
    alice.advance(lock, Ready).unwrap();
    assert!(usable());
    let started = alice.begin_removal(lock).unwrap();
    assert_eq!(
        (started.state_after, started.current_after),
        (Removing, None)
    );
    assert!(!usable());
}

#[test]
fn a_failed_root_is_not_ready_under_any_name() {
    let directory = tempfile::tempdir().unwrap();
    let alice = registry(&directory, ALICE);
    let (lock, allocated) = allocate(&alice, &Place::New(name("dev")), new_root("first", 'a'));
    assert_eq!(
        (
            allocated.state_before,
            allocated.state_after,
            allocated.current_after
        ),
        (None, EnvironmentState::Provisioning, None)
    );
    let not_ready = |state| {
        let view = find(&alice, "dev");
        assert_eq!((view.state, view.environment.current), (state, None));
        let environment = view.environment.environment_id.clone();
        assert_eq!(
            alice.read().unwrap().usable(&view.identity()),
            Err(EnvironmentError::NotReady { environment, state })
        );
        view.identity()
    };
    let target = not_ready(EnvironmentState::Provisioning);
    let refused = alice.advance(&lock, EnvironmentState::Ready);
    assert!(matches!(
        refused,
        Err(EnvironmentError::IllegalTransition { .. })
    ));
    alice
        .fail(&lock, "the guest is another distribution")
        .unwrap();
    not_ready(EnvironmentState::Failed);
    alice.rename(&target, &name("other")).unwrap();
    alice.rename(&target, &name("dev")).unwrap();
    not_ready(EnvironmentState::Failed);
    assert!(alice.promote(&lock, guest(), packages("1")).is_err());
    not_ready(EnvironmentState::Failed);

    // Its name is free for the next attempt, and its record stays.
    let next = create(&alice, "dev", 'a');
    assert_ne!(next.environment.environment_id, target.environment_id);
    let old = find(&alice, target.environment_id.as_str());
    assert_eq!((old.name, old.state), (None, EnvironmentState::Failed));
}

#[test]
fn the_whole_table_of_steps_is_what_the_design_draws() {
    let table: Vec<_> = EnvironmentState::ALL
        .into_iter()
        .map(|from| {
            let next = EnvironmentState::ALL
                .into_iter()
                .filter(|to| from.may_become(*to));
            format!(
                "{from}: {}",
                next.map(|to| to.to_string()).collect::<Vec<_>>().join(" ")
            )
        })
        .collect();
    assert_eq!(
        table,
        [
            "provisioning: failed ready",
            "failed: removed",
            "ready: running updating superseded archived removing",
            "running: ready",
            "updating: ready needs-repair",
            "needs-repair: ready updating superseded removing",
            "superseded: removing",
            "archived: removing",
            "removing: removed",
            "removed: ",
        ]
    );
}

#[test]
fn one_request_has_one_root() {
    let directory = tempfile::tempdir().unwrap();
    let alice = registry(&directory, ALICE);
    let place = Place::New(name("dev"));
    let (lock, _) = allocate(&alice, &place, new_root("r1", 'a'));
    let again = || match alice.allocate(&place, new_root("r1", 'a')).unwrap() {
        Allocation::Existing(id, generation) => (id, generation),
        Allocation::New(..) => panic!("a second root"),
    };
    let expected = (lock.environment().clone(), Generation(1));
    assert_eq!(again(), expected, "while it is being built");
    alice.promote(&lock, guest(), packages("1")).unwrap();
    assert_eq!(again(), expected, "and afterwards");
    assert_eq!(alice.read().unwrap().views().len(), 1);

    let conflict = Some(EnvironmentError::RequestConflict {
        request: "r1".parse().unwrap(),
    });
    let other_name = Place::New(name("other"));
    assert_eq!(
        alice.allocate(&other_name, new_root("r1", 'a')).err(),
        conflict
    );
    let other_release = NewRoot {
        release: "22.04".to_owned(),
        ..new_root("r1", 'a')
    };
    assert_eq!(alice.allocate(&place, other_release).err(), conflict);
    let as_successor = successor(&find(&alice, "dev").identity());
    drop(lock);
    // A rebuild and a way back to a checkpoint are two things.
    let (lock, _) = allocate(&alice, &as_successor, new_root("r2", 'a'));
    alice.promote(&lock, guest(), packages("1")).unwrap();
    let restored = NewRoot {
        restored_from: Some("cp-1".parse().unwrap()),
        ..new_root("r2", 'a')
    };
    assert_eq!(
        alice.allocate(&as_successor, restored).err(),
        Some(EnvironmentError::RequestConflict {
            request: "r2".parse().unwrap(),
        })
    );
    assert_eq!(
        alice.allocate(&as_successor, new_root("r1", 'a')).err(),
        conflict
    );
}

#[test]
fn a_root_in_use_is_not_replaced() {
    let directory = tempfile::tempdir().unwrap();
    let alice = registry(&directory, ALICE);
    let target = create(&alice, "dev", 'a').identity();
    let lock = alice.claim(&target).unwrap();
    let busy = alice.allocate(&successor(&target), new_root("r2", 'a'));
    assert_eq!(
        busy.err(),
        Some(EnvironmentError::Busy(target.environment_id.clone()))
    );
    alice.advance(&lock, EnvironmentState::Running).unwrap();
    drop(lock);
    let refused = alice.allocate(&successor(&target), new_root("r2", 'a'));
    assert!(matches!(
        refused.err(),
        Some(EnvironmentError::NotReady { .. })
    ));
}

/// Not a test by itself: the other one runs it in a process of its own and kills it.
#[test]
fn promote_until_killed() {
    let Ok(directory) = env::var("SCUD_TEST_PROMOTE_IN") else {
        return;
    };
    let registry = EnvironmentRegistry::new(directory, ALICE, "test");
    let mut target = registry.read().unwrap().views()[0].identity();
    for round in 0.. {
        let request = format!("{}-{round}", std::process::id());
        let (lock, _) = allocate(&registry, &successor(&target), new_root(&request, 'b'));
        registry.promote(&lock, guest(), packages("2")).unwrap();
        target.generation = Some(lock.generation());
    }
}

#[test]
fn readers_see_one_complete_generation_whenever_the_writer_dies() {
    let directory = tempfile::tempdir().unwrap();
    let alice = registry(&directory, ALICE);
    create(&alice, "dev", 'a');
    let complete = |snapshot: Snapshot| {
        let view = resolve(&[snapshot], "dev", None).unwrap();
        let root = view.environment.root();
        assert_eq!(view.state, EnvironmentState::Ready);
        assert!(root.guest.is_some() && root.starting_inventory.is_some());
        root.generation
    };
    let mut interrupted = 0;
    for round in 0..12 {
        let before = complete(alice.read().unwrap());
        let mut writer = Command::new(env::current_exe().unwrap())
            .args(["--exact", "promote_until_killed"])
            .env("SCUD_TEST_PROMOTE_IN", directory.path().join("1000"))
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        thread::scope(|scope| {
            for _ in 0..3 {
                scope.spawn(|| {
                    let mut last = before;
                    let started = Instant::now();
                    // The writer dies at another point of its work in every round.
                    while last.0 < before.0 + 5 {
                        let now = complete(alice.read().unwrap());
                        assert!(now >= last, "a reader went back in time");
                        last = now;
                        assert!(started.elapsed() < Duration::from_secs(60), "no progress");
                    }
                    thread::sleep(Duration::from_micros(137 * round));
                });
            }
        });
        writer.kill().unwrap();
        writer.wait().unwrap();
        assert!(
            complete(alice.read().unwrap()) > before,
            "it promoted something"
        );
        for (lock, state) in alice.interrupted().unwrap() {
            assert_eq!(state, EnvironmentState::Provisioning);
            alice.fail(&lock, "interrupted").unwrap();
            interrupted += 1;
        }
    }
    println!("{interrupted} of 12 writers died while they were building a root");

    // What a writer that dies before the rename leaves behind is never read.
    let new = directory.path().join("1000/registry.json.new");
    fs::write(&new, "{\"format\":2,\"rev").unwrap();
    complete(alice.read().unwrap());
}

/// The file is one that Scud wrote before there were checkpoints.
#[test]
fn the_first_format_is_upgraded_and_its_file_stays() {
    let old = include_str!("fixtures/registry-format-1.json");
    let directory = tempfile::tempdir().unwrap();
    let alice = registry(&directory, ALICE);
    let path = directory.path().join("1000/registry.json");
    let backup = directory.path().join("1000/registry.json.format-1");
    fs::create_dir(directory.path().join("1000")).unwrap();
    fs::write(&path, old).unwrap();

    let before = alice.read().unwrap();
    let play = find(&alice, "play");
    assert_eq!(
        (play.state, play.environment.current),
        (EnvironmentState::Ready, Some(Generation(2)))
    );
    assert!(play.environment.checkpoints.is_empty());
    // Neither a look nor a change that is refused writes anything.
    alice.rename(&play.identity(), &name("work")).unwrap_err();
    assert_eq!(fs::read_to_string(&path).unwrap(), old);
    assert!(!backup.exists());

    alice.rename(&play.identity(), &name("game")).unwrap();
    assert_eq!(fs::read_to_string(&backup).unwrap(), old);
    let written = fs::read_to_string(&path).unwrap();
    assert!(written.contains("\"format\":2"));
    let after = alice.read().unwrap();
    for (old, new) in before.views().iter().zip(after.views()) {
        assert_eq!(old.environment, new.environment);
    }
    // The old file is not touched again.
    alice.rename(&play.identity(), &name("play")).unwrap();
    assert_eq!(fs::read_to_string(&backup).unwrap(), old);
    fs::write(&path, old.replacen("\"format\": 1", "\"format\": 0", 1)).unwrap();
    assert!(matches!(alice.read(), Err(EnvironmentError::Record(_))));
}

#[test]
fn an_unfinished_checkpoint_is_found_once_nobody_makes_it_any_more() {
    let directory = tempfile::tempdir().unwrap();
    let alice = registry(&directory, ALICE);
    let dev = create(&alice, "dev", 'a').identity();
    let lock = alice.claim(&dev).unwrap();
    let now = || Timestamp::from(std::time::UNIX_EPOCH);
    let by = CheckpointRequester::Update;
    let (made, _) = alice
        .begin_checkpoint(&lock, by, now(), packages("1"))
        .unwrap();
    assert_eq!(made.stored, None);
    // Whoever makes it has the environment.
    assert!(alice.unfinished_checkpoints().unwrap().is_empty());
    drop(lock);
    let [(lock, found)] = &alice.unfinished_checkpoints().unwrap()[..] else {
        panic!("not one")
    };
    assert_eq!((found, lock.environment()), (&made, &dev.environment_id));
    alice.drop_checkpoint(lock, &made.id).unwrap();
    assert!(alice.finish_checkpoint(lock, &made.id, stored()).is_err());

    let (kept, _) = alice
        .begin_checkpoint(lock, by, now(), packages("1"))
        .unwrap();
    alice.finish_checkpoint(lock, &kept.id, stored()).unwrap();
    let snapshot = alice.read().unwrap();
    let item = snapshot
        .storage()
        .into_iter()
        .find(|one| one.kind == StorageKind::Checkpoint);
    let item = item.unwrap();
    assert_eq!(
        (item.name, item.owner, item.bytes),
        (kept.image, Some(dev.environment_id), Some(7))
    );
}

fn stored() -> StoredCheckpoint {
    StoredCheckpoint {
        digest: format!("sha256:{}", "c".repeat(64)).parse().unwrap(),
        bytes: 7,
    }
}

/// Both looked at the shares before either of them was recorded.
#[test]
fn of_two_environments_whose_shares_are_nested_only_the_first_is_recorded() {
    let directory = tempfile::tempdir().unwrap();
    let registry = registry(&directory, Owner::User { uid: 1000 });
    let sharing = |request: &str, source: &str| NewRoot {
        shares: vec![Share {
            source: source.to_owned(),
            target: "/projects/app".to_owned(),
            read_only: false,
        }],
        ..new_root(request, 'a')
    };
    allocate(
        &registry,
        &Place::New(name("outer")),
        sharing("1", "/home/me/app"),
    );
    let inner = registry.allocate(
        &Place::New(name("inner")),
        sharing("2", "/home/me/app/part"),
    );
    assert!(matches!(inner, Err(EnvironmentError::ShareRefused(_))));
    // The same directory and one beside it are no way out of a share.
    allocate(
        &registry,
        &Place::New(name("same")),
        sharing("3", "/home/me/app"),
    );
    allocate(
        &registry,
        &Place::New(name("beside")),
        sharing("4", "/home/me/app-2"),
    );
    assert_eq!(registry.read().unwrap().views().len(), 3);
}
