//! The command line over the synthetic adapter, in one process so that calls can be counted.

mod catalog;
mod lifecycle;
mod support;

use std::{
    cell::RefCell,
    fs,
    io::{self, Write},
    path::PathBuf,
    sync::mpsc,
    thread,
    time::{Duration, UNIX_EPOCH},
};

use scud_adapter_synthetic::SyntheticBackend;
use scud_cli::{Context, End, run};
use scud_core::{Envelope, InstallReason, InstalledPackage, Status};
use scud_store::InventoryStore;
use serde_json::Value;
use tempfile::TempDir;

struct Shell {
    backend: SyntheticBackend,
    directory: TempDir,
    now: u64,
    width: Option<usize>,
    actor: u32,
    /// What the user answers when asked. Without one nobody can be asked.
    answer: Option<bool>,
    /// How long that takes.
    thinks_for: Duration,
    asked: RefCell<String>,
    /// The directory of `curl` and GnuPG.
    programs: PathBuf,
}

struct Ran {
    status: Status,
    stdout: String,
    stderr: String,
}

impl Shell {
    fn new() -> Self {
        Self {
            backend: SyntheticBackend::from_json(include_str!("fixtures/lab.json")).unwrap(),
            directory: tempfile::tempdir().unwrap(),
            now: 1_798_000_000,
            width: None,
            actor: 0,
            answer: None,
            thinks_for: Duration::ZERO,
            asked: RefCell::default(),
            programs: "/usr/bin".into(),
        }
    }

    fn settings(&self, name: &str) -> PathBuf {
        self.directory.path().join(name)
    }

    fn run(&self, line: &str) -> Ran {
        let mut stderr = Vec::new();
        let (status, stdout) = self.run_with(line, &mut stderr);
        Ran {
            status,
            stdout,
            stderr: String::from_utf8(stderr).unwrap(),
        }
    }

    fn run_with(&self, line: &str, stderr: &mut dyn Write) -> (Status, String) {
        let mut stdout = Vec::new();
        let ask = |question: &str| {
            question.clone_into(&mut self.asked.borrow_mut());
            thread::sleep(self.thinks_for);
            self.answer.unwrap()
        };
        let context = Context {
            backends: &[&self.backend],
            system_settings: &self.settings("system.toml"),
            user_settings: Some(self.settings("user.toml")),
            state: Some(self.directory.path().join("state")),
            data: Some(self.directory.path().join("data")),
            programs: self.programs.clone(),
            now: &|| UNIX_EPOCH + Duration::from_secs(self.now),
            operations: self.settings("operations"),
            actor_uid: self.actor,
            ask: self.answer.map(|_| &ask as &dyn Fn(&str) -> bool),
            width: self.width,
            foreign: None,
            places: None,
            interrupted: &|| false,
        };
        let arguments = ["scud"]
            .into_iter()
            .chain(line.split_whitespace())
            .map(Into::into);
        let End::Status(status) = run(arguments, &context, &mut stdout, stderr).unwrap() else {
            panic!("no program was started")
        };
        (status, String::from_utf8(stdout).unwrap())
    }

    /// Runs with `--json`. Standard output must hold one valid result and nothing else.
    fn json(&self, line: &str) -> Value {
        let ran = self.run(&format!("{line} --json"));
        let result: Value = serde_json::from_str(&ran.stdout).expect(&ran.stdout);
        support::assert_valid(&result);
        let envelope: Envelope = serde_json::from_value(result.clone()).unwrap();
        assert_eq!(envelope.status, ran.status);
        assert_eq!(
            serde_json::to_value(&envelope).unwrap(),
            result,
            "round trip"
        );
        result
    }
}

fn recorded(name: &str) -> Value {
    let path = support::path("tests/results").join(name);
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn json_results_match_the_recorded_ones() {
    let shell = Shell::new();
    for (line, name) in [
        ("search arch:jq", "search.json"),
        ("search absent", "search-no-match.json"),
        ("info jq", "info.json"),
        ("list", "list.json"),
        ("search jq --env offline", "backend-unavailable.json"),
        ("search jq --env absent", "target-not-configured.json"),
        ("search ubuntu:jq --env native", "source-conflict.json"),
    ] {
        assert_eq!(shell.json(line), recorded(name), "{name}");
    }
}

#[test]
fn progress_stays_out_of_the_json_stream() {
    let ran = Shell::new().run("list --json");
    assert_eq!(ran.stderr, "Reading the synthetic database\n");
    assert!(!ran.stdout.contains("Reading"));
    support::assert_valid(&serde_json::from_str(&ran.stdout).unwrap());
}

#[test]
fn people_get_plain_text() {
    let shell = Shell::new();
    let ran = shell.run("search jq");
    assert_eq!(
        ran.stdout,
        "arch:extra/jq 1.7.1-2 x86_64\n    Command-line JSON processor\n    installed in native (1.7.1-2)\n\
         aur:aur/jq-git 1.8.r12-1 x86_64\n\
         Package lists: extra of 2026-12-15T04:13:58Z, extra-testing is missing. \
         Nothing was refreshed.\n"
    );
    let ran = shell.run("search absent");
    assert!(
        ran.stdout
            .starts_with("No matching packages in native.\nPackage lists:")
    );
    assert_eq!(ran.status, Status::Success);
    let ran = shell.run("search jq --env offline");
    assert_eq!(ran.stdout, "");
    assert!(
        ran.stderr
            .ends_with("error[backend-unavailable]: backend `synthetic` is unavailable\n")
    );
}

#[test]
fn refused_requests_never_reach_the_backend() {
    let shell = Shell::new();
    fs::write(shell.settings("later.toml"), "schema = 2\n").unwrap();
    let reference = include_str!("../../../docs/reference/command-line.md");
    let later = format!(
        "search jq --settings {}",
        shell.settings("later.toml").display()
    );
    for (line, code) in [
        ("search jq --force", "invalid-arguments"),
        ("search", "invalid-arguments"),
        ("frobnicate jq", "invalid-arguments"),
        ("search jq --scope everything", "invalid-arguments"),
        ("search Ubuntu:jq", "invalid-selector"),
        ("search jq --env /mnt/root", "invalid-identifier"),
        ("search ubuntu:jq --env native", "source-conflict"),
        ("info ubuntu:jq --env native", "source-conflict"),
        ("list --env native --scope user", "scope-conflict"),
        ("list --env absent", "target-not-configured"),
        ("search fedora:jq", "target-not-configured"),
        ("list --scope user", "target-ambiguous"),
        (&later, "settings-unsupported-schema"),
        ("list --settings missing.toml", "settings-unreadable"),
    ] {
        let result = shell.json(line);
        assert_eq!(result["diagnostics"][0]["code"], code, "{line}");
        assert!(
            reference.contains(&format!("| `{code}` |")),
            "{code} is not documented"
        );
        assert_eq!(result["status"], "rejected", "{line}");
        assert_eq!(result["target"], Value::Null, "{line}");
        // The plain form fails the same way and prints no result.
        let ran = shell.run(line);
        assert_eq!(
            (ran.status, ran.stdout.as_str()),
            (Status::Rejected, ""),
            "{line}"
        );
        assert!(ran.stderr.starts_with("error"), "{line}: {}", ran.stderr);
    }
    assert_eq!(shell.backend.calls(), []);
}

#[test]
fn settings_choose_the_target_and_flags_override_them() {
    let shell = Shell::new();
    fs::write(
        shell.settings("system.toml"),
        "schema = 1\nenvironment = \"native\"\n",
    )
    .unwrap();
    fs::write(
        shell.settings("user.toml"),
        "schema = 1\nenvironment = \"guest\"\n",
    )
    .unwrap();
    let target = |line: &str| shell.json(line)["target"]["environmentId"].clone();
    assert_eq!(target("list"), "guest");
    assert_eq!(target("list --env native"), "native");
    // The stronger layer asks for system scope, which rules out the user's `guest`.
    assert_eq!(target("list --scope system"), "native");
}

#[test]
fn the_managed_allowlist_binds_every_request() {
    let shell = Shell::new();
    fs::write(
        shell.settings("system.toml"),
        "schema = 1\n[policy]\nallowed_sources = [\"arch\"]\n",
    )
    .unwrap();
    fs::write(
        shell.settings("user.toml"),
        "schema = 1\n[policy]\nallowed_sources = [\"arch\", \"aur\"]\n",
    )
    .unwrap();

    let refused = shell.json("search aur:jq-git");
    assert_eq!(refused["status"], "unauthorized");
    assert_eq!(refused["diagnostics"][0]["code"], "source-refused");
    let message = refused["diagnostics"][0]["message"].as_str().unwrap();
    let excluded_by = shell.settings("system.toml");
    assert!(
        message.starts_with("source `aur` is excluded by")
            && message.contains(excluded_by.to_str().unwrap()),
        "{message}"
    );
    assert_eq!(shell.backend.calls(), []);
    // `guest` serves only `ubuntu`, so nothing there may be searched.
    let refused = shell.json("search jq --env guest");
    assert_eq!(refused["diagnostics"][0]["code"], "source-refused");
    assert_eq!(shell.backend.calls(), []);

    let candidates = &shell.json("search jq")["payload"]["candidates"];
    assert_eq!(candidates.as_array().unwrap().len(), 1);
    assert_eq!(candidates[0]["sourceId"], "arch");
}

#[test]
fn settings_are_explained_with_their_origins() {
    let shell = Shell::new();
    fs::write(
        shell.settings("system.toml"),
        "schema = 1\nscope = \"system\"\n[policy]\nallowed_sources = [\"arch\"]\n",
    )
    .unwrap();
    fs::write(
        shell.settings("user.toml"),
        "schema = 1\nscope = \"user\"\n[policy]\nallowed_sources = [\"aur\"]\n",
    )
    .unwrap();

    let payload = &shell.json("settings --env guest")["payload"];
    assert_eq!(payload["scope"]["value"], "user");
    assert_eq!(payload["scope"]["origin"]["layer"], "user");
    assert_eq!(
        payload["scope"]["overridden"][0]["origin"]["layer"],
        "system"
    );
    assert_eq!(payload["environment"]["origin"]["field"], "--env");
    assert_eq!(payload["sources"]["permitted"], serde_json::json!([]));
    assert_eq!(payload["sources"]["refused"][0]["sourceId"], "aur");

    let text = shell.run("settings").stdout;
    let (system, user) = (shell.settings("system.toml"), shell.settings("user.toml"));
    let expected = format!(
        "scope = user, from `scope` in {user}\n  \
           overrides system, from `scope` in {system}\n  \
           overrides system, from the built-in `scope`\n\
         environment is not set\n\
         no source is permitted\n  \
           limited by `policy.allowed_sources` in {system}\n  \
           limited by `policy.allowed_sources` in {user}\n  \
           aur is requested by `policy.allowed_sources` in {user} but excluded by \
           `policy.allowed_sources` in {system}\n",
        system = system.display(),
        user = user.display(),
    );
    assert_eq!(text, expected);
    assert_eq!(shell.backend.calls(), []);
}

/// Search results in another order, with a name that is longer than the terminal is wide.
fn shuffled(reversed: bool, width: Option<usize>) -> Shell {
    let name = "a-package-name-that-does-not-fit-in-a-narrow-terminal";
    let record = |repository: &str, version: &str| {
        serde_json::json!({
            "name": name, "sourceId": "arch", "repository": repository, "versionRaw": version,
            "arch": "any", "description": "A description that does not fit either",
        })
    };
    let mut candidates = vec![
        record("extra", "1:2.0-1"),
        record("extra", "1:10.0-1"),
        record("core", "1:2.0-1"),
    ];
    if reversed {
        candidates.reverse();
    }
    let fixture = serde_json::json!({
        "backend": "synthetic",
        "environments": [{
            "environmentId": "native", "name": "Lab", "scope": "system", "generation": 1,
            "sources": ["arch"], "capabilities": ["search"], "candidates": candidates,
        }],
    });
    Shell {
        backend: SyntheticBackend::from_json(&fixture.to_string()).unwrap(),
        width,
        ..Shell::new()
    }
}

#[test]
fn both_outputs_name_the_same_candidates_in_any_terminal() {
    let results = [
        shuffled(false, None),
        shuffled(true, Some(20)),
        shuffled(false, Some(1)),
    ]
    .map(|shell| (shell.json("search package"), shell.run("search package")));
    for (json, plain) in &results {
        // The order does not depend on the backend's, and the version text is untouched.
        assert_eq!(json, &results[0].0);
        let candidates = json["payload"]["candidates"].as_array().unwrap();
        let from_json: Vec<_> = candidates
            .iter()
            .map(|found| {
                let text = |field: &str| found[field].as_str().unwrap().to_owned();
                format!(
                    "{}:{}/{} {} {}",
                    text("sourceId"),
                    text("repository"),
                    text("name"),
                    text("versionRaw"),
                    text("arch")
                )
            })
            .collect();
        let from_plain: Vec<_> = plain
            .stdout
            .lines()
            .filter(|line| line.starts_with("arch:"))
            .collect();
        assert_eq!(from_plain, from_json);
        assert_eq!(from_plain.len(), 3);
    }
    assert!(results[0].1.stdout.contains("does not fit either\n"));
    assert!(
        results[1]
            .1
            .stdout
            .contains("\n    A description t\u{2026}\n")
    );
}

#[test]
fn info_needs_exactly_one_package() {
    let shell = Shell::new();
    let ambiguous = shell.json("info ripgrep");
    assert_eq!(ambiguous["status"], "rejected");
    assert_eq!(ambiguous["target"]["environmentId"], "native");
    let diagnostic = &ambiguous["diagnostics"][0];
    assert_eq!(diagnostic["code"], "package-ambiguous");
    assert_eq!(
        diagnostic["message"],
        "more than one package fits: arch:extra/ripgrep, arch:extra-testing/ripgrep; name one of them"
    );

    let chosen = shell.json("info arch:extra/ripgrep");
    let package = &chosen["payload"]["package"];
    assert_eq!(package["versionRaw"], "14.1.1-1");
    // The fixture has no size or license for it. That is unknown, not zero or none.
    assert_eq!(package["installedSizeRaw"], Value::Null);
    assert_eq!(package["licenses"], Value::Null);
    let plain = shell.run("info extra/ripgrep").stdout;
    assert!(plain.contains("  installed size: unknown\n"), "{plain}");

    // `jq` is found by a search for `q`, but it is not named `q`.
    let missing = shell.json("info q");
    assert_eq!(missing["diagnostics"][0]["code"], "package-not-found");
    assert_eq!(missing["status"], "rejected");
}

#[test]
fn the_last_observation_replaces_an_unavailable_backend_but_is_never_current() {
    let shell = Shell::new();
    let first = shell.json("list");
    assert_eq!(first["payload"]["current"], true);
    assert_eq!(first["payload"]["generation"], 1);
    assert_eq!(first["payload"]["observedAt"], "2026-12-23T04:26:40Z");

    let mut fixture: Value = serde_json::from_str(include_str!("fixtures/lab.json")).unwrap();
    fixture["environments"][0]["failure"] = "unavailable".into();
    let later = Shell {
        backend: SyntheticBackend::from_json(&fixture.to_string()).unwrap(),
        now: shell.now + 3600,
        ..shell
    };
    let stale = later.json("list");
    assert_eq!(stale["status"], "failed");
    assert_eq!(stale["diagnostics"][0]["code"], "backend-unavailable");
    let mut expected = first["payload"].clone();
    expected["current"] = false.into();
    assert_eq!(stale["payload"], expected, "same rows, generation and date");

    let plain = later.run("list");
    assert_eq!(plain.status, Status::Failed);
    assert!(
        plain.stdout.starts_with(
            "Last known, may be out of date in native: 3 packages, \
             reported by synthetic at 2026-12-23T04:26:40Z, generation 1\n"
        ),
        "{}",
        plain.stdout
    );
    assert!(plain.stderr.contains("error[backend-unavailable]"));

    // Without an earlier observation there is nothing to show, and no empty list either.
    let never = later.json("list --env offline");
    assert_eq!(never["status"], "failed");
    assert_eq!(never["payload"], Value::Null);
}

#[test]
fn the_backend_is_asked_only_after_the_record_is_locked() {
    /// Tells the test when the backend starts to answer.
    struct Told(mpsc::Sender<()>);
    impl Write for Told {
        fn write(&mut self, text: &[u8]) -> io::Result<usize> {
            let _ = self.0.send(());
            Ok(text.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    let shell = Shell::new();
    let target: Envelope = serde_json::from_value(shell.json("list")).unwrap();
    let store = InventoryStore::new(shell.settings("state/inventory"), "test");
    let slower = store.lock(&target.target.unwrap()).unwrap();
    let (told, asked) = mpsc::channel();
    thread::scope(|scope| {
        let directory = &shell.directory;
        let overlapping = scope.spawn(move || {
            let shell = Shell {
                directory: tempfile::tempdir_in(directory.path()).unwrap(),
                ..Shell::new()
            };
            // The same record, through another directory.
            std::os::unix::fs::symlink(directory.path().join("state"), shell.settings("state"))
                .unwrap();
            shell.run_with("list --json", &mut Told(told)).0
        });
        let early = asked.recv_timeout(Duration::from_millis(300));
        assert_eq!(early, Err(mpsc::RecvTimeoutError::Timeout));
        // `tree` appeared, and this process read it before the other one could read anything.
        let tree = InstalledPackage {
            name: "tree".into(),
            arch: "x86_64".into(),
            version_raw: "2.2.1-1".into(),
            reason: InstallReason::Explicit,
            incomplete: None,
        };
        let now = (UNIX_EPOCH + Duration::from_secs(shell.now)).into();
        slower.record(vec![tree], now, &[]).unwrap();
        assert_eq!(overlapping.join().unwrap(), Status::Success);
        asked.recv().unwrap();
    });
}

#[test]
fn an_unusable_record_does_not_hide_the_current_packages() {
    let shell = Shell::new();
    let record = shell.settings("state/inventory/native.json");
    fs::create_dir_all(record.parent().unwrap()).unwrap();
    fs::write(&record, r#"{"format":99}"#).unwrap();
    let result = shell.json("list");
    assert_eq!(result["status"], "success");
    assert_eq!(result["payload"]["generation"], Value::Null);
    assert_eq!(result["payload"]["packages"].as_array().unwrap().len(), 3);
    let warning = &result["diagnostics"][0];
    assert_eq!(warning["code"], "inventory-record-unusable");
    assert_eq!(warning["severity"], "warning");
    assert_eq!(fs::read_to_string(&record).unwrap(), r#"{"format":99}"#);
}
