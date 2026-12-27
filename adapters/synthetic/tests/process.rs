//! What a caller sees from a real process: exit code and separate output streams.

mod support;

use std::{
    fs,
    io::{Read, Write},
    path::Path,
    process::{Command, Stdio},
};

use scud_core::Status;
use serde_json::Value;

fn synthetic(settings: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_scud-synthetic"));
    command
        .env_clear()
        .env(
            "SCUD_SYNTHETIC_FIXTURE",
            support::path("tests/fixtures/lab.json"),
        )
        .env("SCUD_SYNTHETIC_SYSTEM_SETTINGS", settings);
    command
}

#[test]
fn the_exit_code_follows_the_structured_status() {
    let directory = tempfile::tempdir().unwrap();
    let settings = directory.path().join("settings.toml");
    fs::write(
        &settings,
        "schema = 1\n[policy]\nallowed_sources = [\"arch\", \"ubuntu\"]\n",
    )
    .unwrap();
    for (arguments, status) in [
        (vec!["search", "jq"], Status::Success),
        (vec!["search", "jq", "--env", "absent"], Status::Rejected),
        (vec!["search", "jq", "--wrong"], Status::Rejected),
        (vec!["search", "aur:jq-git"], Status::Unauthorized),
        (vec!["search", "jq", "--env", "offline"], Status::Failed),
    ] {
        let output = synthetic(&settings)
            .args(&arguments)
            .arg("--json")
            .output()
            .unwrap();
        let result: Value = serde_json::from_slice(&output.stdout).unwrap();
        support::assert_valid(&result);
        assert_eq!(result["status"], status.name(), "{arguments:?}");
        assert_eq!(
            output.status.code(),
            Some(status.exit_code().into()),
            "{arguments:?}"
        );
    }
}

#[test]
fn help_and_version_need_no_settings_or_backend() {
    let directory = tempfile::tempdir().unwrap();
    let settings = directory.path().join("settings.toml");
    fs::write(&settings, "schema = 99\n").unwrap();
    for argument in ["--help", "--version"] {
        let output = synthetic(&settings).arg(argument).output().unwrap();
        assert!(output.status.success(), "{argument}");
        assert!(output.stderr.is_empty(), "{argument}");
        assert!(!output.stdout.is_empty(), "{argument}");
    }
}

#[test]
fn the_reference_publishes_the_exit_code_table() {
    let reference =
        fs::read_to_string(support::path("../../docs/reference/command-line.md")).unwrap();
    for status in Status::PUBLISHED {
        let row = format!(
            "| {} | `{status}` | {} |",
            status.exit_code(),
            status.meaning()
        );
        assert!(reference.contains(&row), "missing {row}");
    }
}

const INTERRUPTED: &str = "Interrupted. A change that has begun";

#[test]
fn an_interruption_at_a_question_ends_the_whole_command_in_order() {
    let directory = tempfile::tempdir().unwrap();
    let path = |name: &str| directory.path().join(name);
    let fixture = fs::read(support::path("tests/fixtures/change.json")).unwrap();
    let mut fixture: Value = serde_json::from_slice(&fixture).unwrap();
    let environments = fixture["environments"].as_array_mut().unwrap();
    environments[0]["proposal"]["requiresRoot"] = false.into();
    let mut other = environments[0].clone();
    other["environmentId"] = "other".into();
    environments.push(other);
    fs::write(path("fixture.json"), fixture.to_string()).unwrap();
    // `script` gives the command a terminal of its own.
    let line = concat!(env!("CARGO_BIN_EXE_scud-synthetic"), " update --all");
    let mut terminal = Command::new("script")
        .args(["--quiet", "--return", "--command", line, "/dev/null"])
        .env("SCUD_SYNTHETIC_FIXTURE", path("fixture.json"))
        .env("SCUD_SYNTHETIC_SYSTEM_SETTINGS", path("none.toml"))
        .env("SCUD_SYNTHETIC_OPERATIONS", path("operations"))
        .env("HOME", directory.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut shown = String::new();
    let mut output = terminal.stdout.take().unwrap();
    let mut byte = [0];
    while !shown.ends_with("Apply this plan? [y/N] ") {
        assert_eq!(output.read(&mut byte).unwrap(), 1, "{shown}");
        shown.push(char::from(byte[0]));
    }
    // Ctrl+C
    let mut input = terminal.stdin.take().unwrap();
    input.write_all(b"\x03").unwrap();
    output.read_to_string(&mut shown).unwrap();
    let code = terminal.wait().unwrap().code();
    assert_eq!(code, Some(Status::Rejected.exit_code().into()), "{shown}");
    assert_eq!(shown.matches("error[not-started]").count(), 2, "{shown}");
    assert!(shown.contains(INTERRUPTED), "{shown}");
    assert!(!path("operations").exists());
}

#[test]
fn an_interruption_ends_the_wait_for_another_scud() {
    let directory = tempfile::tempdir().unwrap();
    let path = |name: &str| directory.path().join(name);
    let fixture = fs::read(support::path("tests/fixtures/change.json")).unwrap();
    let mut fixture: Value = serde_json::from_slice(&fixture).unwrap();
    fixture["environments"][0]["proposal"]["requiresRoot"] = false.into();
    fs::write(path("fixture.json"), fixture.to_string()).unwrap();
    let scud = |arguments: &[&str]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_scud-synthetic"));
        command
            .args(["update", "--all", "--json"])
            .args(arguments)
            .env("SCUD_SYNTHETIC_FIXTURE", path("fixture.json"))
            .env("SCUD_SYNTHETIC_SYSTEM_SETTINGS", path("none.toml"))
            .env("SCUD_SYNTHETIC_OPERATIONS", path("operations"))
            .env("HOME", directory.path())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    };
    let preview = scud(&[]).output().unwrap();
    let preview: Value = serde_json::from_slice(&preview.stdout).unwrap();
    let plan = &preview["payload"]["roots"][0]["payload"]["plan"]["id"];

    fs::create_dir(path("operations")).unwrap();
    let lock = fs::File::create(path("operations/lock")).unwrap();
    lock.lock().unwrap();
    let options = ["--wait", "600", "--plan", plan.as_str().unwrap()];
    let waiting = scud(&options).spawn().unwrap();
    // It has said nothing by then, because it waits.
    std::thread::sleep(std::time::Duration::from_secs(2));
    let sent = Command::new("kill")
        .args(["-INT", &waiting.id().to_string()])
        .status();
    assert!(sent.unwrap().success());
    let output = waiting.wait_with_output().unwrap();
    let result: Value = serde_json::from_slice(&output.stdout).unwrap();
    let root = &result["payload"]["roots"][0];
    assert_eq!(root["diagnostics"][0]["code"], "not-started", "{result:#}");
    assert_eq!(root["payload"]["plan"]["id"], *plan);
    assert!(String::from_utf8_lossy(&output.stderr).contains(INTERRUPTED));
    // Only the lock is there, and no operation.
    assert_eq!(fs::read_dir(path("operations")).unwrap().count(), 1);
}
