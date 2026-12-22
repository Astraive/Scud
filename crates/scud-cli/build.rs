//! Records the source revision so that `scud --version` identifies the build by itself.

use std::{env, process::Command};

fn main() {
    println!("cargo::rerun-if-env-changed=SCUD_REVISION");
    // Commits and edits both change the revision text.
    for path in ["Cargo.lock", "Cargo.toml", "adapters", "crates"] {
        println!("cargo::rerun-if-changed=../../{path}");
    }
    if let Some(log) = git(&[
        "rev-parse",
        "--path-format=absolute",
        "--git-path",
        "logs/HEAD",
    ]) {
        println!("cargo::rerun-if-changed={log}");
    }
    // Builds from an unpacked archive have no Git data and can pass the revision in.
    let revision = env::var("SCUD_REVISION")
        .ok()
        .or_else(|| {
            git(&[
                "describe",
                "--always",
                "--dirty",
                "--abbrev=12",
                "--exclude=*",
            ])
        })
        .unwrap_or_else(|| "unknown".to_owned());
    println!("cargo::rustc-env=SCUD_REVISION={revision}");
}

fn git(args: &[&str]) -> Option<String> {
    let output = Command::new("git").args(args).output().ok()?;
    let text = String::from_utf8(output.stdout).ok()?;
    let text = text.trim();
    (output.status.success() && !text.is_empty()).then(|| text.to_owned())
}
