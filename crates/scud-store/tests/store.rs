use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use scud_core::{
    ChangeKind, Generation, InstallReason, InstalledPackage, Owner, Ownership, TargetIdentity,
    Timestamp,
};
use scud_store::{InventoryStore, StoreError};
use tempfile::TempDir;

/// Written by hand in the first format, which had neither changes nor ownership.
const FORMAT_1: &str = include_str!("fixtures/inventory-format-1.json");

struct Lab {
    directory: TempDir,
    store: InventoryStore,
}

impl Lab {
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let store = InventoryStore::new(directory.path().join("inventory"), "test");
        Self { directory, store }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.directory.path().join("inventory").join(name)
    }

    fn with_format_1() -> Self {
        let lab = Self::new();
        fs::create_dir(lab.path("")).unwrap();
        fs::write(lab.path("native.json"), FORMAT_1).unwrap();
        lab
    }
}

fn target() -> TargetIdentity {
    TargetIdentity {
        environment_id: "native".parse().unwrap(),
        name: "Native packages".into(),
        backend: "pacman".parse().unwrap(),
        owner: Owner::System,
        generation: None,
    }
}

fn package(name: &str, version: &str, reason: InstallReason) -> InstalledPackage {
    InstalledPackage {
        name: name.into(),
        arch: "x86_64".into(),
        version_raw: version.into(),
        reason,
        incomplete: None,
    }
}

fn base() -> Vec<InstalledPackage> {
    vec![
        package("jq", "1.8.1-1", InstallReason::Explicit),
        package("glibc", "2.42-1", InstallReason::Dependency),
        package("local", "1-1", InstallReason::Unknown),
    ]
}

fn at(second: u64) -> Timestamp {
    (UNIX_EPOCH + Duration::from_secs(second)).into()
}

#[test]
fn a_repeated_observation_keeps_its_rows_and_generation() {
    let Lab { store, .. } = Lab::new();
    assert_eq!(store.last(&target()).unwrap(), None);
    let first = store
        .lock(&target())
        .unwrap()
        .record(base(), at(10), &[])
        .unwrap();
    assert_eq!(first.generation, Some(Generation(1)));
    // Nothing came before it, so nothing is called a change.
    assert_eq!(first.changes, []);

    let mut reordered = base();
    reordered.reverse();
    let second = store
        .lock(&target())
        .unwrap()
        .record(reordered, at(20), &[])
        .unwrap();
    assert_eq!(second.packages, first.packages);
    assert_eq!(second.generation, first.generation);
    assert_eq!(
        (&second.first_observed_at, &second.observed_at),
        (&at(10), &at(20))
    );
    let reasons: Vec<_> = second
        .packages
        .iter()
        .map(|observed| (observed.package.name.as_str(), observed.package.reason))
        .collect();
    assert_eq!(
        reasons,
        [
            ("glibc", InstallReason::Dependency),
            ("jq", InstallReason::Explicit),
            ("local", InstallReason::Unknown)
        ]
    );
    assert_eq!(store.last(&target()).unwrap(), Some(second));
}

#[test]
fn external_changes_keep_both_identities_and_get_no_request() {
    let Lab { store, .. } = Lab::new();
    store
        .lock(&target())
        .unwrap()
        .record(base(), at(10), &[])
        .unwrap();
    let now = vec![
        package("jq", "1.8.1-1", InstallReason::Dependency),
        package("glibc", "2.43-1", InstallReason::Dependency),
        package("tree", "2.2.1-1", InstallReason::Explicit),
    ];
    let observation = store
        .lock(&target())
        .unwrap()
        .record(now.clone(), at(20), &[])
        .unwrap();
    assert_eq!(observation.generation, Some(Generation(2)));
    let changes: Vec<_> = observation
        .changes
        .iter()
        .map(|change| (change.kind, change.before.clone(), change.after.clone()))
        .collect();
    let before = base();
    assert_eq!(
        changes,
        [
            (
                ChangeKind::Changed,
                Some(before[1].clone()),
                Some(now[1].clone())
            ),
            (
                ChangeKind::Changed,
                Some(before[0].clone()),
                Some(now[0].clone())
            ),
            (ChangeKind::Added, None, Some(now[2].clone())),
            (ChangeKind::Removed, Some(before[2].clone()), None),
        ]
    );
    // Scud never cleans up an unmanaged package, and this one was not requested through Scud.
    for observed in &observation.packages {
        assert_eq!(observed.ownership, Ownership::Unmanaged);
    }

    // Looking again neither repeats nor forgets the changes.
    let again = store
        .lock(&target())
        .unwrap()
        .record(now, at(30), &[])
        .unwrap();
    assert_eq!(again.changes, observation.changes);
    assert_eq!(again.generation, observation.generation);
}

#[test]
fn a_reader_sees_a_whole_old_or_a_whole_new_inventory() {
    let Lab { store, .. } = Lab::new();
    let inventory = |version: &str| -> Vec<_> {
        (0..500)
            .map(|n| package(&format!("p{n}"), version, InstallReason::Explicit))
            .collect()
    };
    store
        .lock(&target())
        .unwrap()
        .record(inventory("0"), at(1), &[])
        .unwrap();
    let done = AtomicBool::new(false);
    thread::scope(|scope| {
        let reader = scope.spawn(|| {
            let mut reads = 0;
            while !done.load(Ordering::Relaxed) {
                let seen = store.last(&target()).unwrap().unwrap();
                let version = &seen.packages[0].package.version_raw;
                assert_eq!(seen.packages.len(), 500);
                assert!(
                    seen.packages
                        .iter()
                        .all(|observed| observed.package.version_raw == *version)
                );
                reads += 1;
            }
            reads
        });
        for version in 1..40 {
            store
                .lock(&target())
                .unwrap()
                .record(inventory(&version.to_string()), at(1), &[])
                .unwrap();
        }
        done.store(true, Ordering::Relaxed);
        assert!(reader.join().unwrap() > 0);
    });
}

#[test]
fn an_interrupted_write_leaves_the_old_inventory() {
    let lab = Lab::new();
    let first = lab
        .store
        .lock(&target())
        .unwrap()
        .record(base(), at(10), &[])
        .unwrap();
    // What a crash in the middle of a write leaves behind.
    fs::write(lab.path("native.json.new"), "{\"format\":2,\"wri").unwrap();
    assert_eq!(lab.store.last(&target()).unwrap(), Some(first));
    let next = lab
        .store
        .lock(&target())
        .unwrap()
        .record(base(), at(20), &[])
        .unwrap();
    assert_eq!(next.generation, Some(Generation(1)));
    assert!(!lab.path("native.json.new").exists());
}

#[test]
fn an_upgrade_keeps_every_row_and_can_be_undone() {
    let lab = Lab::with_format_1();
    let old: serde_json::Value = serde_json::from_str(FORMAT_1).unwrap();

    // Reading understands the old format and leaves the file alone.
    let read = lab.store.last(&target()).unwrap().unwrap();
    let rows = |observation: &scud_core::Observation| -> Vec<_> {
        observation
            .packages
            .iter()
            .map(|observed| observed.package.clone())
            .collect()
    };
    let expected: Vec<InstalledPackage> = serde_json::from_value(old["packages"].clone()).unwrap();
    assert_eq!(rows(&read), expected);
    assert_eq!(
        fs::read_to_string(lab.path("native.json")).unwrap(),
        FORMAT_1
    );

    let written = lab
        .store
        .lock(&target())
        .unwrap()
        .record(expected.clone(), at(1_800_000_000), &[])
        .unwrap();
    assert_eq!(rows(&written), expected);
    assert_eq!(written.changes, []);
    let new: serde_json::Value =
        serde_json::from_slice(&fs::read(lab.path("native.json")).unwrap()).unwrap();
    assert_eq!(new["format"], 2);
    assert_eq!(new["target"], old["target"]);
    assert_eq!(new["observation"]["generation"], old["generation"]);
    assert_eq!(
        new["observation"]["firstObservedAt"],
        old["firstObservedAt"]
    );
    // The revision that wrote the old file survives, also through later writes.
    assert_eq!(
        new["upgradedFrom"],
        serde_json::json!({ "format": 1, "writtenBy": old["writtenBy"] })
    );
    lab.store
        .lock(&target())
        .unwrap()
        .record(base(), at(1_800_000_100), &[])
        .unwrap();
    let later: serde_json::Value =
        serde_json::from_slice(&fs::read(lab.path("native.json")).unwrap()).unwrap();
    assert_eq!(later["upgradedFrom"], new["upgradedFrom"]);

    // Copying the backup back restores the old store, byte for byte, and it upgrades again.
    let backup = lab.path("native.json.format-1");
    assert_eq!(fs::read_to_string(&backup).unwrap(), FORMAT_1);
    fs::copy(&backup, lab.path("native.json")).unwrap();
    assert_eq!(lab.store.last(&target()).unwrap(), Some(read));
    let again = lab
        .store
        .lock(&target())
        .unwrap()
        .record(expected, at(1_800_000_000), &[])
        .unwrap();
    assert_eq!(again, written);
}

#[test]
fn a_file_that_scud_does_not_understand_is_not_written() {
    let lab = Lab::with_format_1();
    let path = lab.path("native.json");
    for contents in [
        FORMAT_1.replacen("\"format\": 1", "\"format\": 3", 1),
        FORMAT_1.replacen("\"format\": 1", "\"format\": 0", 1),
        FORMAT_1.replacen("\"generation\": 4", "\"count\": 4", 1),
        FORMAT_1.replacen("\"pacman\"", "\"apt\"", 1),
        String::new(),
    ] {
        fs::write(&path, &contents).unwrap();
        let modified =
            |path: &PathBuf| -> SystemTime { fs::metadata(path).unwrap().modified().unwrap() };
        let before = modified(&path);
        let error = lab
            .store
            .lock(&target())
            .unwrap()
            .record(base(), at(20), &[])
            .unwrap_err();
        assert_eq!(
            matches!(error, StoreError::NewerFormat { found: 3, .. }),
            contents.contains("\"format\": 3"),
            "{error}"
        );
        assert!(lab.store.last(&target()).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), contents);
        assert_eq!(modified(&path), before);
        assert!(!lab.path("native.json.format-1").exists());
    }
}

#[test]
fn a_package_that_is_reported_twice_is_refused() {
    let lab = Lab::new();
    let mut twice = base();
    twice.push(package("jq", "1.7-1", InstallReason::Dependency));
    let error = lab
        .store
        .lock(&target())
        .unwrap()
        .record(twice, at(10), &[])
        .unwrap_err();
    assert!(matches!(error, StoreError::DuplicatePackage));
    assert_eq!(lab.store.last(&target()).unwrap(), None);
}
