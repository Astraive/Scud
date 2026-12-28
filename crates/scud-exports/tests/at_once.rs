//! Several processes that change the exports of one user at the same time.

use std::{
    env, fs,
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant, SystemTime},
};

use scud_core::{ExportEffect, ExportError, ExportKind, Owner, Provider, Timestamp};
use scud_exports::{Draft, Exports, Places, Problem};

const ROUNDS: usize = 60;

fn places(home: &Path) -> Places {
    Places {
        commands: home.join("bin"),
        applications: home.join("applications"),
        system_applications: Vec::new(),
        icons: home.join("icons"),
        handlers: home.join("mimeapps.list"),
        system_handlers: Vec::new(),
        search: Vec::new(),
        launcher: "/usr/bin/scud".into(),
        records: home.join("exports"),
    }
}

fn create(exports: &Exports, name: &str) -> Result<ExportEffect, Problem> {
    let draft = Draft {
        kind: ExportKind::Command,
        name: name.to_owned(),
        provider: Provider {
            environment_id: "env-1".parse().unwrap(),
            generation: None,
            source_id: "ubuntu".parse().unwrap(),
            package: name.to_owned(),
            arch: "amd64".to_owned(),
            version_raw: "1.0-1".to_owned(),
            executable: format!("/usr/bin/{name}"),
        },
        now: Timestamp::from(SystemTime::now()),
        overrides: false,
        may_wait: false,
        display: false,
        desktop: None,
    };
    exports.create(&draft).map(|change| change.effect)
}

fn retire(exports: &Exports, name: &str) {
    // The export may not be there yet.
    let started = Instant::now();
    while started.elapsed() < Duration::from_millis(20) {
        match exports.retire(name) {
            Ok(_) => return,
            Err(Problem::Export(ExportError::Unknown(_))) => {}
            Err(problem) => panic!("{problem:?}"),
        }
    }
}

/// One of the processes. It is a test only so that this program can start itself again.
#[test]
fn one_process() {
    let Ok(work) = env::var("SCUD_TEST_EXPORTS") else {
        return;
    };
    let [home, turn, count, action] = work.split('|').collect::<Vec<_>>()[..] else {
        panic!("{work}");
    };
    let (home, count) = (Path::new(home), count.parse::<usize>().unwrap());
    let places = places(home);
    let exports = Exports::new(&places, Owner::User { uid: 1000 }, "test");
    for round in 0..ROUNDS {
        // All of them begin a round together.
        fs::write(home.join(format!("ready-{round}-{turn}")), "").unwrap();
        let ready = |turn| home.join(format!("ready-{round}-{turn}")).exists();
        let started = Instant::now();
        while !(0..count).all(ready) {
            assert!(started.elapsed() < Duration::from_secs(60), "alone");
            thread::yield_now();
        }
        let name = format!("tool-{round}");
        if action == "retire" {
            retire(&exports, &name);
        } else {
            let effect = create(&exports, &name).unwrap();
            fs::write(home.join(format!("{name}-{turn}")), format!("{effect:?}")).unwrap();
        }
    }
}

fn run(home: &Path, actions: &[&str]) {
    let count = actions.len();
    let start = |(turn, action): (usize, &&str)| {
        Command::new(env::current_exe().unwrap())
            .args(["--exact", "one_process", "--nocapture"])
            .env(
                "SCUD_TEST_EXPORTS",
                format!("{}|{turn}|{count}|{action}", home.display()),
            )
            .stdout(Stdio::null())
            .spawn()
            .unwrap()
    };
    let all: Vec<_> = actions.iter().enumerate().map(start).collect();
    for mut one in all {
        assert!(one.wait().unwrap().success());
    }
}

#[test]
fn the_same_export_several_times_at_once_is_one() {
    let home = tempfile::tempdir().unwrap();
    run(home.path(), &["create"; 3]);
    let places = places(home.path());
    let exports = Exports::new(&places, Owner::User { uid: 1000 }, "test");
    assert_eq!(exports.all().unwrap().len(), ROUNDS);
    for round in 0..ROUNDS {
        let name = format!("tool-{round}");
        let said = |turn| fs::read_to_string(home.path().join(format!("{name}-{turn}"))).unwrap();
        let mut said = [0, 1, 2].map(said);
        said.sort();
        assert_eq!(said, ["Created", "Unchanged", "Unchanged"], "{name}");
        let export = exports.find(&name).unwrap();
        assert_eq!(exports.findings(&export), [], "{name}");
        let text = fs::read_to_string(places.commands.join(&name)).unwrap();
        assert!(text.contains(export.id.as_str()));
    }
}

#[test]
fn a_file_never_stays_without_its_record() {
    let home = tempfile::tempdir().unwrap();
    run(home.path(), &["create", "retire"]);
    let places = places(home.path());
    let exports = Exports::new(&places, Owner::User { uid: 1000 }, "test");
    let mut retired = 0;
    for round in 0..ROUNDS {
        let name = format!("tool-{round}");
        let is_there = places.commands.join(&name).exists();
        match exports.find(&name) {
            Ok(export) => assert_eq!(exports.findings(&export), [], "{name}"),
            Err(_) => {
                assert!(!is_there, "nobody knows {name}");
                retired += 1;
            }
        }
        // The name can be used again, whoever was first.
        create(&exports, &name).unwrap();
    }
    assert!(retired > 0, "nothing was retired during an export");
}
