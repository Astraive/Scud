//! Records the source revision so that `scud --version` identifies the build by itself.

use std::{env, process::Command};

fn main() {
    println!("cargo::rerun-if-env-changed=SCUD_REVISION");
    // Commits and edits both change the revision text.
    for path in ["Cargo.lock", "Cargo.toml", "adapters", "crates", "runtimes"] {
        println!("cargo::rerun-if-changed=../../{path}");
    }
    // Builds from an unpacked archive have no Git data and can pass the revision in.
    let revision = env::var("SCUD_REVISION")
        .ok()
        .or_else(checkout_revision)
        .unwrap_or_else(|| "unknown".to_owned());
    println!("cargo::rustc-env=SCUD_REVISION={revision}");
}

fn checkout_revision() -> Option<String> {
    // Git also finds a repository that merely surrounds this source, such as a packaging clone.
    // Only a repository that tracks this file at its own place is Scud's.
    let tracked = git(&["ls-files", "--full-name", "--error-unmatch", "build.rs"])?;
    if tracked != "crates/scud-cli/build.rs" {
        return None;
    }
    if let Some(log) = git(&[
        "rev-parse",
        "--path-format=absolute",
        "--git-path",
        "logs/HEAD",
    ]) {
        println!("cargo::rerun-if-changed={log}");
    }
    git(&[
        "describe",
        "--always",
        "--dirty",
        "--abbrev=12",
        "--exclude=*",
    ])
}

fn git(args: &[&str]) -> Option<String> {
    let output = Command::new("git").args(args).output().ok()?;
    let text = String::from_utf8(output.stdout).ok()?;
    let text = text.trim();
    (output.status.success() && !text.is_empty()).then(|| text.to_owned())
}
