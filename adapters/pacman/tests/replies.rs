//! What the adapter makes of replies, with stand-ins for pacman's programs. `native.rs` asks the
//! real ones.

use std::{fs, path::Path};

use scud_adapter_pacman::PacmanBackend;
use scud_core::{
    Backend, EffectiveSettings, Error, InstallReason, InstalledPackage, LayerSettings, Retry,
    Router,
};
use tempfile::TempDir;

const SEARCH: &str = "\
core/jq 1.8.1-1 (tools) [installed]
    Command-line JSON processor
extra/jq 1.7.1-2
    Command-line JSON processor
";

const JQ: &str = "\
Name            : jq
Version         : 1.8.1-1
Architecture    : x86_64
Optional Deps   : one: with text
                  Version         : of something else
Install Reason  : Explicitly installed
";

struct Replies {
    directory: TempDir,
}

impl Replies {
    /// A database with one installed package and package lists for `core` and `extra`.
    fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        for path in ["local/jq-1.8.1-1", "sync"] {
            fs::create_dir_all(directory.path().join(path)).unwrap();
        }
        let replies = Self { directory };
        for file in ["sync/core.db", "sync/extra.db", "local/ALPM_DB_VERSION"] {
            replies.set(file, "");
        }
        replies.set("-Qi.out", JQ);
        replies.set("-Ss.out", SEARCH);
        replies
    }

    fn set(&self, name: &str, contents: &str) {
        fs::write(self.directory.path().join(name), contents).unwrap();
    }

    fn ask<T>(&self, ask: impl FnOnce(&Router) -> Result<T, Error>) -> Result<T, Error> {
        with_programs("programs", self.directory.path(), ask)
    }

    fn installed(&self) -> Result<Vec<InstalledPackage>, Error> {
        self.ask(|router| router.inventory(&mut |_| {}))
            .map(|answer| answer.value)
    }

    fn found(&self) -> Result<usize, Error> {
        self.ask(|router| router.search(&"jq".parse().unwrap(), &mut |_| {}))
            .map(|answer| answer.value.found.len())
    }
}

fn with_programs<T>(
    programs: &str,
    replies: &Path,
    ask: impl FnOnce(&Router) -> Result<T, Error>,
) -> Result<T, Error> {
    let programs = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(programs);
    let backend = PacmanBackend::new(programs, replies.join("pacman.conf"));
    let backends: [&dyn Backend; 1] = [&backend];
    let settings = EffectiveSettings::resolve(vec![LayerSettings::invocation(None, None)]);
    ask(&Router::new(&backends, &settings))
}

fn state(error: &Error) -> String {
    let message = error.to_string();
    let state = message.split('`').nth(3);
    state.unwrap_or(error.cause.code()).to_owned()
}

#[test]
fn an_absent_or_new_reason_is_unknown() {
    let replies = Replies::new();
    assert_eq!(
        replies.installed().unwrap()[0].reason,
        InstallReason::Explicit
    );
    for line in [
        "",
        "Install Reason  : None",
        "Install Reason  : Unknown",
        "Install Reason  : Installiert als Abhängigkeit",
    ] {
        replies.set(
            "-Qi.out",
            &JQ.replace("Install Reason  : Explicitly installed", line),
        );
        let installed = replies.installed().unwrap();
        assert_eq!(installed[0].reason, InstallReason::Unknown, "{line}");
        assert_eq!(installed[0].version_raw, "1.8.1-1");
    }
    // pacman 7.1 also prints this for a reason that it does not know.
    replies.set(
        "-Qi.err",
        "error: unknown install reason for package jq: 2\n",
    );
    replies.installed().unwrap();
    replies.set("-Qi.err", "error: could not open file desc\n");
    assert_eq!(state(&replies.installed().unwrap_err()), "pacman-error");
}

#[test]
fn a_broken_search_reply_is_not_an_empty_result() {
    let replies = Replies::new();
    // A search without a match, as pacman reports it.
    replies.set("-Ss.out", "");
    replies.set("-Ss.code", "1");
    assert_eq!(replies.found().unwrap(), 0);
    let queries = fs::read_to_string(replies.directory.path().join("queries")).unwrap();
    assert!(queries.ends_with(" -Ss -- jq\n"), "{queries}");

    // The same exit code with an error message is a failure.
    replies.set("-Ss.err", "error: could not read a database\n");
    assert_eq!(state(&replies.found().unwrap_err()), "pacman-error");

    fs::remove_file(replies.directory.path().join("-Ss.err")).unwrap();
    replies.set("-Ss.code", "0");
    for header in ["jq 1.8.1-1", "core/jq", "core/ 1.8.1-1", "a/b/c 1", ""] {
        replies.set("-Ss.out", &format!("{header}\n    text\n"));
        let error = replies.found().unwrap_err();
        assert_eq!(state(&error), "malformed-package-record", "{header:?}");
        assert_eq!(error.cause.retry(), Retry::AfterReconcile);
    }
}

#[test]
fn details_must_belong_to_the_matches() {
    let replies = Replies::new();
    let record = |repository: &str, version: &str| {
        format!(
            "Repository      : {repository}\nName            : jq\n\
             Version         : {version}\nArchitecture    : x86_64\n\n"
        )
    };
    let (core, extra) = (record("core", "1.8.1-1"), record("extra", "1.7.1-2"));
    replies.set("-Si.out", &format!("{core}{extra}"));
    assert_eq!(replies.found().unwrap(), 2);

    let no_version = extra.replace("Version         : 1.7.1-2\n", "");
    let no_label = extra.replace("Architecture    : x86_64", "x86_64");
    for (reply, expected) in [
        (core.clone(), "incomplete-package-records"),
        (format!("{extra}{core}"), "inconsistent-package-records"),
        (
            format!("{core}{}", record("extra", "1.8-1")),
            "inconsistent-package-records",
        ),
        (format!("{core}{no_version}"), "malformed-package-record"),
        (format!("{core}{no_label}"), "malformed-package-record"),
    ] {
        replies.set("-Si.out", &reply);
        assert_eq!(state(&replies.found().unwrap_err()), expected, "{reply}");
    }
}

#[test]
fn an_interrupted_or_partial_inventory_is_an_error() {
    let replies = Replies::new();
    let path = |name: &str| replies.directory.path().join(name);
    // pacman was killed after it had printed a whole package.
    replies.set("-Qi.kill", "");
    assert_eq!(state(&replies.installed().unwrap_err()), "pacman-error");
    fs::remove_file(path("-Qi.kill")).unwrap();

    // It ended normally but did not report every package of the database.
    fs::create_dir(path("local/other-1-1")).unwrap();
    let error = replies.installed().unwrap_err();
    assert_eq!(state(&error), "incomplete-installed-database");
    fs::remove_dir(path("local/other-1-1")).unwrap();
    assert_eq!(replies.installed().unwrap().len(), 1);

    // Another program added a package while pacman was reading.
    replies.set("-Qi.installs", "tree-2.2.1-1");
    let error = replies.installed().unwrap_err();
    assert_eq!(state(&error), "backend-unavailable");
    fs::remove_file(path("-Qi.installs")).unwrap();
    fs::remove_dir(path("local/tree-2.2.1-1")).unwrap();

    // Another program holds pacman's lock.
    replies.set("db.lck", "");
    let error = replies.installed().unwrap_err();
    assert_eq!(state(&error), "backend-unavailable");
}

#[test]
fn an_absent_database_or_list_is_unavailable_and_not_queried() {
    let unavailable = |replies: &Replies| {
        for error in [
            replies.installed().unwrap_err(),
            replies.found().unwrap_err(),
        ] {
            assert_eq!(state(&error), "backend-unavailable");
        }
    };
    let replies = Replies::new();
    let path = |name: &str| replies.directory.path().join(name);
    fs::remove_file(path("local/ALPM_DB_VERSION")).unwrap();
    unavailable(&replies);
    fs::remove_dir_all(path("local")).unwrap();
    unavailable(&replies);

    let replies = Replies::new();
    let path = |name: &str| replies.directory.path().join(name);
    fs::remove_dir_all(path("sync")).unwrap();
    assert_eq!(state(&replies.found().unwrap_err()), "backend-unavailable");
    // pacman would have created the database directories.
    assert!(!path("queries").exists());
}

#[test]
fn an_untested_pacman_release_is_refused() {
    let replies = Replies::new();
    let error = with_programs("unsupported", replies.directory.path(), |router| {
        router.inventory(&mut |_| {})
    })
    .unwrap_err();
    assert_eq!(state(&error), "unsupported-pacman-version");
}

#[test]
fn nothing_can_be_applied() {
    let replies = Replies::new();
    let error = replies
        .ask(|router| router.apply(&"jq".parse().unwrap(), &mut |_| {}))
        .unwrap_err();
    assert_eq!(error.cause.code(), "missing-capability");
    assert!(!replies.directory.path().join("queries").exists());
}

#[test]
fn a_system_without_pacman_has_no_environment() {
    let directory = tempfile::tempdir().unwrap();
    let error = with_programs("absent", directory.path(), |router| {
        router.inventory(&mut |_| {})
    })
    .unwrap_err();
    assert_eq!(error.cause.code(), "target-not-configured");
}
