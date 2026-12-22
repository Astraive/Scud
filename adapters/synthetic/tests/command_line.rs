//! The command line over the synthetic adapter, in one process so that calls can be counted.

mod support;

use std::{fs, path::PathBuf};

use scud_adapter_synthetic::SyntheticBackend;
use scud_cli::{Context, run};
use scud_core::{Envelope, Status};
use serde_json::Value;
use tempfile::TempDir;

struct Shell {
    backend: SyntheticBackend,
    directory: TempDir,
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
        }
    }

    fn settings(&self, name: &str) -> PathBuf {
        self.directory.path().join(name)
    }

    fn run(&self, line: &str) -> Ran {
        let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
        let context = Context {
            backends: &[&self.backend],
            system_settings: &self.settings("system.toml"),
            user_settings: Some(self.settings("user.toml")),
        };
        let arguments = ["scud"]
            .into_iter()
            .chain(line.split_whitespace())
            .map(Into::into);
        let status = run(arguments, &context, &mut stdout, &mut stderr).unwrap();
        Ran {
            status,
            stdout: String::from_utf8(stdout).unwrap(),
            stderr: String::from_utf8(stderr).unwrap(),
        }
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
        "arch/extra/jq 1.7.1-2 x86_64\naur/aur/jq-git 1.8.r12-1 x86_64\n"
    );
    let ran = shell.run("search absent");
    assert_eq!(
        ran.stdout,
        "No matching packages in native (generation 7).\n"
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
        ("install jq", "invalid-arguments"),
        ("search jq --scope everything", "invalid-arguments"),
        ("search Ubuntu:jq", "invalid-selector"),
        ("search jq --env /mnt/root", "invalid-identifier"),
        ("search ubuntu:jq --env native", "source-conflict"),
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
