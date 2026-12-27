//! What the adapter makes of Podman's answers, with a stand-in that plays back prepared ones.
//! `podman.rs` runs the real one.

use std::{fs, path::Path};

use scud_core::{RuntimeReport, StorageReport};
use scud_runtime::Runtime;
use scud_runtime_podman::Podman;
use tempfile::TempDir;

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");
const FULL_MAP: &str = "0 1000 1\n1 100000 65536\n";

struct Lab(TempDir);

impl Lab {
    /// A stand-in that answers like Podman 4.9.3 on a machine that is ready.
    fn new() -> Self {
        let lab = Self(tempfile::tempdir().unwrap());
        for file in ["podman", "info.json"] {
            fs::copy(Path::new(FIXTURES).join(file), lab.path(file)).unwrap();
        }
        lab.answer("version", "podman version 4.9.3\n");
        lab.answer("map", FULL_MAP);
        lab
    }

    fn path(&self, name: &str) -> std::path::PathBuf {
        self.0.path().join(name)
    }

    fn answer(&self, name: &str, text: &str) {
        fs::write(self.path(name), text).unwrap();
    }

    fn change_info(&self, from: &str, to: &str) {
        let info = fs::read_to_string(self.path("info.json")).unwrap();
        assert!(info.contains(from), "{from}");
        self.answer("info.json", &info.replace(from, to));
    }

    fn report(&self) -> RuntimeReport {
        Podman::new(self.path("podman")).probe()
    }

    /// The problems, except what this very machine has: tests may run as root or on a small disk.
    fn codes(&self) -> Vec<String> {
        let ours = [
            "runtime-as-root",
            "architecture-unqualified",
            "storage-bytes-low",
            "storage-inodes-low",
        ];
        let problems = self
            .report()
            .problems
            .into_iter()
            .map(|problem| problem.code);
        problems
            .filter(|code| !ours.contains(&code.as_str()))
            .collect()
    }
}

/// Podman is never asked anything as root, so these tests need another user.
fn is_root() -> bool {
    let root = rustix::process::geteuid().is_root();
    if root {
        println!("not run as root");
    }
    root
}

#[test]
fn a_ready_machine_has_no_problem() {
    if is_root() {
        return;
    }
    let lab = Lab::new();
    assert_eq!(lab.codes(), Vec::<String>::new());
    let report = lab.report();
    assert_eq!(report.version.as_deref(), Some("4.9.3"));
    assert_eq!(report.oci_runtime.as_deref(), Some("crun 1.14.1"));
    assert_eq!(report.mapping.unwrap().uids, 65_537);
    assert_eq!(report.cycle, None, "no container was created");
    // It asked four questions with its own user ID, and none of them through another program.
    let calls = fs::read_to_string(lab.path("calls")).unwrap();
    let uid = rustix::process::geteuid().as_raw();
    let expected = [
        "--version",
        "unshare cat /proc/self/uid_map",
        "unshare cat /proc/self/gid_map",
        "info --format json",
    ];
    let expected: Vec<_> = expected
        .iter()
        .map(|call| format!("{uid} {call}"))
        .collect();
    assert_eq!(calls.lines().skip(4).collect::<Vec<_>>(), expected);
}

#[test]
fn every_missing_prerequisite_has_its_own_code() {
    if is_root() {
        return;
    }
    type Change = fn(&Lab);
    let cases: [(&str, Change); 13] = [
        ("runtime-missing", |lab| {
            fs::remove_file(lab.path("podman")).unwrap()
        }),
        ("runtime-version-unqualified", |lab| {
            lab.answer("version", "podman version 5.8.0\n")
        }),
        ("runtime-version-unqualified", |lab| {
            lab.answer("version", "docker version 4.9.3\n")
        }),
        ("user-namespace-unavailable", |lab| {
            lab.answer("no-namespace", "")
        }),
        ("id-mapping-too-small", |lab| {
            lab.answer("map", "0 1000 1\n")
        }),
        ("id-mapping-too-small", |lab| {
            lab.answer("map", "0 1000 65535\n")
        }),
        ("runtime-unusable", |lab| lab.answer("info.json", "{}")),
        ("runtime-not-rootless", |lab| {
            lab.change_info("\"rootless\": true", "\"rootless\": false")
        }),
        ("runtime-not-rootless", |lab| {
            lab.change_info("\"serviceIsRemote\": false", "\"serviceIsRemote\": true");
        }),
        ("cgroups-unqualified", |lab| {
            lab.change_info("\"cgroupVersion\": \"v2\"", "\"cgroupVersion\": \"v1\"");
        }),
        ("oci-runtime-unqualified", |lab| {
            lab.change_info("\"name\": \"crun\"", "\"name\": \"youki\"");
        }),
        ("storage-driver-unqualified", |lab| {
            lab.change_info(
                "\"graphDriverName\": \"overlay\"",
                "\"graphDriverName\": \"vfs\"",
            );
        }),
        ("storage-filesystem-unqualified", |lab| {
            lab.change_info("\"extfs\"", "\"nfs\"")
        }),
    ];
    for (code, change) in cases {
        let lab = Lab::new();
        change(&lab);
        assert_eq!(lab.codes(), [code]);
    }
}

#[test]
fn settings_of_the_shell_do_not_reach_podman() {
    if is_root() {
        return;
    }
    let lab = Lab::new();
    lab.report();
    let seen = fs::read_to_string(lab.path("variables")).unwrap();
    // `cargo test` itself sets this one.
    assert!(std::env::var_os("CARGO_MANIFEST_DIR").is_some());
    for refused in ["CARGO_MANIFEST_DIR", "CONTAINER_HOST", "LD_LIBRARY_PATH"] {
        assert!(!seen.lines().any(|name| name == refused), "{seen}");
    }
    assert!(seen.lines().any(|name| name == "PATH"));
}

#[test]
fn few_inodes_block_a_store_with_many_bytes() {
    let room = |bytes: u64, inodes: Option<u64>| StorageReport {
        path: "/store".to_owned(),
        driver: "overlay".to_owned(),
        filesystem: "extfs".to_owned(),
        available_bytes: bytes,
        required_bytes: 2 << 30,
        available_inodes: inodes,
        required_inodes: 50_000,
    };
    let codes = |report: StorageReport| -> Vec<_> {
        let problems = scud_runtime_podman::room_problems(&report);
        problems.into_iter().map(|problem| problem.code).collect()
    };
    assert_eq!(codes(room(1 << 40, Some(1_000_000))), Vec::<String>::new());
    assert_eq!(codes(room(1 << 40, None)), Vec::<String>::new(), "no limit");
    assert_eq!(codes(room(1 << 40, Some(49_999))), ["storage-inodes-low"]);
    assert_eq!(codes(room(1 << 30, Some(1_000_000))), ["storage-bytes-low"]);
}
