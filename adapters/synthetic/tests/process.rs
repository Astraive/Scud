//! What a caller sees from a real process: exit code and separate output streams.

mod support;

use std::{fs, path::Path, process::Command};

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
fn the_locale_does_not_change_a_result() {
    let run = |locale: &str| {
        let mut command = synthetic(Path::new("/nonexistent/settings.toml"));
        command
            .env("LC_ALL", locale)
            .args(["list", "--json"])
            .output()
            .unwrap()
    };
    let (c, other) = (run("C"), run("de_DE.UTF-8"));
    assert_eq!(c.stdout, other.stdout);
    assert!(c.status.success() && other.status.success());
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
