//! What the adapter makes of replies, with stand-ins for pacman's programs. `native.rs` asks the
//! real ones.

use std::{
    fs,
    path::Path,
    time::{Duration, SystemTime},
};

use scud_adapter_pacman::PacmanBackend;
use scud_core::{
    Action, ActionCause, Approval, ApprovalMethod, AuthorizedPlan, Backend, BlockerCode, Cause,
    ChangeRequest, Completion, Component, Difference, Effect, EffectiveSettings, Ending, Error,
    Evidence, InstallReason, InstalledPackage, LayerSettings, Operation, Outcome, OutcomeState,
    Plan, Receipt, Retry, Router, SignatureVerdict, Timestamp,
};
use tempfile::TempDir;

mod repair;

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
        replies.set("local/jq-1.8.1-1/desc", "%NAME%");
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
    let backend = PacmanBackend::new(programs, replies.join("pacman.conf"), replies.join("lists"));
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
    replies.set("local/other-1-1/desc", "%NAME%");
    let error = replies.installed().unwrap_err();
    assert_eq!(state(&error), "incomplete-installed-database");
    fs::remove_dir_all(path("local/other-1-1")).unwrap();
    assert_eq!(replies.installed().unwrap().len(), 1);

    // Another program added a package while pacman was reading.
    replies.set("-Qi.installs", "tree-2.2.1-1");
    let error = replies.installed().unwrap_err();
    assert_eq!(state(&error), "backend-busy");
    fs::remove_file(path("-Qi.installs")).unwrap();
    fs::remove_dir(path("local/tree-2.2.1-1")).unwrap();

    // Another program holds pacman's lock.
    replies.set("db.lck", "");
    let error = replies.installed().unwrap_err();
    assert_eq!(state(&error), "backend-busy");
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

const PROCEED: &str = ":: Proceed with installation? [Y/n]";

/// Replies for an installation of `jq` with one dependency, up to the question.
fn installation() -> Replies {
    let replies = Replies::new();
    fs::rename(
        replies.directory.path().join("local/jq-1.8.1-1"),
        replies.directory.path().join("local/glibc-2.42-1"),
    )
    .unwrap();
    replies.set(
        "-Qi.out",
        &JQ.replace("jq", "glibc").replace("1.8.1-1", "2.42-1"),
    );
    replies.set("-Ss.out", "core/jq 1.8.1-1\n    JSON\n");
    replies.set(
        "-Si.out",
        "Repository      : core\nName            : jq\n\
         Version         : 1.8.1-1\nArchitecture    : x86_64\n\n",
    );
    replies.set("-S.out", "\nPackages (2) oniguruma-6.9-1  jq-1.8.1-1\n\n");
    replies.set("-S.ask", PROCEED);
    let digest = "a".repeat(64);
    replies.set(
        "-Sp.out",
        &format!(
            "core\toniguruma\t6.9-1\tx86_64\tone.pkg\t{digest}\t10\n\
             core\tjq\t1.8.1-1\tx86_64\ttwo.pkg\t{digest}\t0\n"
        ),
    );
    replies.set("-Qu.code", "1");
    replies
}

impl Replies {
    fn plan(&self, change: ChangeRequest) -> Result<Plan, Error> {
        self.ask(|router| {
            let jq = "jq".parse().unwrap();
            let package = (change != ChangeRequest::Update).then_some(&jq);
            router.prepare(change, package, &mut |_| {})
        })
    }

    fn blockers(&self, change: ChangeRequest) -> Vec<(BlockerCode, String)> {
        let plan = self.plan(change).unwrap();
        assert!(!plan.is_applicable());
        let blockers = plan.proposal.blockers.into_iter();
        blockers.map(|found| (found.code, found.message)).collect()
    }

    fn apply(&self, plan: Plan) -> Result<(), Error> {
        self.complete(plan)
            .map(|completion| assert!(completion.succeeded))
    }

    /// Applies a plan with a complete approval and evidence.
    fn complete(&self, plan: Plan) -> Result<Completion, Error> {
        let approval = Approval {
            plan: plan.id.clone(),
            actor_uid: 0,
            method: ApprovalMethod::PlanId,
            approved_at: SystemTime::UNIX_EPOCH.into(),
        };
        let artifacts = plan
            .proposal
            .actions
            .iter()
            .filter_map(|a| a.artifact.clone());
        let evidence: Vec<_> = artifacts
            .map(|artifact| Evidence {
                file_name: artifact.file_name,
                sha256: artifact.sha256,
                signature: SignatureVerdict::Trusted,
            })
            .collect();
        let plan = AuthorizedPlan::new(plan, &approval, &evidence).unwrap();
        self.ask(|router| router.apply(&plan, "test-operation", &mut |_| {}))
    }

    /// What pacman was told, one line for each question.
    fn answers(&self) -> String {
        fs::read_to_string(self.directory.path().join("answers")).unwrap_or_default()
    }
}

#[test]
fn a_plan_has_exactly_what_pacman_selected() {
    let replies = installation();
    let plan = replies.plan(ChangeRequest::Install).unwrap();
    let actions: Vec<_> = plan
        .proposal
        .actions
        .iter()
        .map(|action| (action.name.as_str(), action.reason))
        .collect();
    assert_eq!(
        actions,
        [
            ("oniguruma", InstallReason::Dependency),
            ("jq", InstallReason::Explicit)
        ]
    );
    assert_eq!(plan.proposal.impact.download_bytes, Some(10));
    assert_eq!(plan.proposal.impact.cached, ["jq"]);
    assert_eq!(plan.proposal.impact.restart_required, None);
    // pacman was left without an answer, on a database directory of its own.
    assert_eq!(replies.answers(), "none\n");
    let queries = fs::read_to_string(replies.directory.path().join("queries")).unwrap();
    let rehearsal = queries.lines().find(|line| line.contains(" -S ")).unwrap();
    assert!(rehearsal.contains(" --dbpath "), "{rehearsal}");
    assert!(
        rehearsal.ends_with(" -S --needed -- core/jq"),
        "{rehearsal}"
    );
}

#[test]
fn an_answer_that_is_not_understood_gives_no_plan() {
    type Edit = fn(&Replies);
    let cases: [(Edit, &str); 6] = [
        (
            |r| r.set("-S.ask", ":: Import PGP key ABC, \"Somebody\"? [Y/n]"),
            "unexpected-question",
        ),
        (
            |r| r.set("-S.out", "Packages (3) oniguruma-6.9-1  jq-1.8.1-1\n"),
            "malformed-package-record",
        ),
        (|r| r.set("-S.out", ""), "malformed-package-record"),
        (
            // One package more than the list of files has.
            |r| {
                r.set(
                    "-S.out",
                    "Packages (3) other-1-1  oniguruma-6.9-1  jq-1.8.1-1\n",
                )
            },
            "inconsistent-transaction",
        ),
        (
            |r| {
                r.set("-Sp.out", "core\tjq\t1.8.1-1\tx86_64\ttwo.pkg\tshort\t0\n");
            },
            "malformed-package-record",
        ),
        (
            |r| {
                fs::remove_file(r.directory.path().join("-S.ask")).unwrap();
                r.set("-S.err", "error: something new\n");
                r.set("-S.code", "1");
            },
            "pacman-error",
        ),
    ];
    for (change, expected) in cases {
        let replies = installation();
        change(&replies);
        let error = replies.plan(ChangeRequest::Install).unwrap_err();
        assert_eq!(state(&error), expected);
        assert!(!replies.answers().contains('y'));
    }
}

#[test]
fn a_repository_without_required_signatures_blocks_the_plan() {
    let replies = installation();
    replies.set("SigLevel.core", "PackageOptional\nPackageTrustedOnly\n");
    let blockers = replies.blockers(ChangeRequest::Install);
    assert_eq!(blockers[0].0, BlockerCode::UnsignedSource);
    replies.set("SigLevel.core", "PackageRequired\nPackageTrustAll\n");
    replies.blockers(ChangeRequest::Install);
}

#[test]
fn a_system_behind_its_package_lists_blocks_the_plan() {
    let replies = installation();
    // An ignored package is the administrator's own choice.
    replies.set("-Qu.out", "linux 6.1-1 -> 6.2-1 [ignored]\n");
    replies.set("-Qu.code", "0");
    assert!(
        replies
            .plan(ChangeRequest::Install)
            .unwrap()
            .is_applicable()
    );
    replies.set("-Qu.out", "glibc 2.42-1 -> 2.43-1\nzlib 1-1 -> 1-2\n");
    let [(code, message)] = &replies.blockers(ChangeRequest::Install)[..] else {
        panic!("one blocker");
    };
    assert_eq!(*code, BlockerCode::PartialUpgrade);
    assert!(message.contains("scud update"), "{message}");
}

#[test]
fn a_removal_that_pacman_does_not_explain_gives_no_plan() {
    let replies = Replies::new();
    replies.set("-R.out", "Packages (1) jq-1.8.1-1\n\n");
    replies.set("-R.ask", ":: Do you want to remove these packages? [Y/n]");
    let plan = replies.plan(ChangeRequest::Remove).unwrap();
    assert!(plan.is_applicable());

    let path = |name: &str| replies.directory.path().join(name);
    // Something else would go too.
    replies.set("-R.out", "Packages (2) jq-1.8.1-1  other-1-1\n\n");
    let error = replies.plan(ChangeRequest::Remove).unwrap_err();
    assert_eq!(state(&error), "unexpected-removal");
    // pacman cannot say who needs the package.
    fs::remove_file(path("-R.ask")).unwrap();
    replies.set("-R.out", "");
    replies.set("-R.code", "1");
    let failed = "error: failed to prepare transaction (could not satisfy dependencies)\n";
    for unexplained in ["", failed, &format!("{failed}:: something new\n")] {
        replies.set("-R.err", unexplained);
        let error = replies.plan(ChangeRequest::Remove).unwrap_err();
        assert_eq!(state(&error), "pacman-error", "{unexplained:?}");
    }
    let reason = "removing jq breaks dependency 'jq' required by tool";
    replies.set("-R.err", &format!("{failed}:: {reason}\n"));
    assert_eq!(
        replies.blockers(ChangeRequest::Remove),
        [(BlockerCode::RequiredBy, reason.to_owned())]
    );
}

#[test]
fn pacman_is_told_to_go_on_only_with_the_authorized_transaction() {
    let replies = installation();
    let plan = replies.plan(ChangeRequest::Install).unwrap();
    let digest = plan.id.clone();
    replies.apply(plan.clone()).unwrap();
    assert_eq!(replies.answers(), "none\ny\n");
    let queries = fs::read_to_string(replies.directory.path().join("queries")).unwrap();
    let real = queries
        .lines()
        .find(|line| line.contains(" -S ") && !line.contains("--dbpath"))
        .unwrap();
    // pacman logs this line, and it names the operation.
    assert!(real.contains("scud-test-operation-"), "{real}");

    type Edit = fn(&Replies);
    let cases: [(Edit, &[Component]); 5] = [
        (
            |r| r.set("-S.out", "Packages (1) jq-1.8.1-1\n"),
            &[Component::Proposal],
        ),
        (
            |r| {
                r.set(
                    "-S.ask",
                    ":: old-1-1 and jq-1.8.1-1 are in conflict. Remove jq? [y/N]",
                )
            },
            &[Component::Proposal],
        ),
        (
            |r| r.set("sync/core.db", "a newer list"),
            &[Component::PackageLists],
        ),
        (
            |r| r.set("configuration", "[options]\nIgnorePkg = linux\n"),
            &[Component::Authority],
        ),
        (
            |r| {
                r.set(
                    "-Qi.out",
                    &JQ.replace("jq", "glibc").replace("1.8.1-1", "2.43-1"),
                )
            },
            &[Component::Installed],
        ),
    ];
    for (change, expected) in cases {
        let replies = installation();
        let plan = replies.plan(ChangeRequest::Install).unwrap();
        assert_eq!(plan.id, digest);
        // It changes after the last check that Scud makes without the lock.
        change(&replies);
        let error = replies.apply(plan).unwrap_err();
        let Cause::StalePlan(components) = &*error.cause else {
            panic!("{error}");
        };
        assert_eq!(components, expected);
        assert_eq!(replies.answers(), "none\nnone\n");
    }

    // pacman asks without holding its lock.
    let replies = installation();
    let plan = replies.plan(ChangeRequest::Install).unwrap();
    replies.set("unlocked", "");
    let error = replies.apply(plan).unwrap_err();
    assert_eq!(state(&error), "unlocked-transaction");
    assert!(!replies.answers().contains('y'));
}

#[test]
fn after_the_yes_no_failure_claims_that_nothing_changed() {
    // A script of an installed package called pacman, and then another package failed.
    let replies = installation();
    let plan = replies.plan(ChangeRequest::Install).unwrap();
    replies.set(
        "-S.fails",
        "error: failed to init transaction (unable to lock database)\n\
         error: failed to commit transaction (failed to retrieve some files)\n",
    );
    let failed = replies.complete(plan.clone()).unwrap();
    assert!(!failed.succeeded);
    assert_eq!(failed.messages.len(), 2, "pacman's own reasons are kept");
    // It was asked once and not a second time under the same approval.
    assert_eq!(replies.answers(), "none\ny\n");

    // Before the yes, only pacman's own line means that its lock is held.
    let replies = installation();
    fs::remove_file(replies.directory.path().join("-S.ask")).unwrap();
    replies.set("-S.code", "1");
    replies.set(
        "-S.err",
        "error: something else (unable to lock database)\n",
    );
    let error = replies.apply(plan).unwrap_err();
    assert_eq!(error.cause.code(), "stale-plan");
}

#[test]
fn an_installed_dependency_keeps_its_reason_and_says_so() {
    let replies = installation();
    replies.set("-S.out", " there is nothing to do\n");
    fs::remove_file(replies.directory.path().join("-S.ask")).unwrap();
    replies.set(
        "-Qi.out",
        &JQ.replace(
            "Explicitly installed",
            "Installed as a dependency for another package",
        ),
    );
    let mut told = Vec::new();
    let plan = replies.ask(|router| {
        router.prepare(
            ChangeRequest::Install,
            Some(&"jq".parse().unwrap()),
            &mut |text| {
                told.push(text.to_owned());
            },
        )
    });
    assert!(plan.unwrap().proposal.nothing_to_do);
    assert!(told[0].starts_with("jq is installed as a dependency and stays one."));
}

#[test]
fn the_end_of_an_operation_is_found_in_the_log() {
    let replies = installation();
    let plan = replies.plan(ChangeRequest::Install).unwrap();
    let ending = |id: &str| replies.ask(|router| router.ending(&plan, id)).unwrap();
    replies.set(
        "pacman.log",
        "[time] [PACMAN] Running 'pacman --config /tmp/scud-A-1-x/pacman.conf -S -- core/jq'\n\
         [time] [ALPM] transaction started\n\
         [time] [PACMAN] Running 'pacman --config /tmp/scud-A-11-y/pacman.conf -S -- core/jq'\n\
         [time] [ALPM] transaction started\n\
         [time] [ALPM] running 'before.hook'...\n\
         [time] [ALPM] transaction completed\n\
         [time] [ALPM] running '90-mkinitcpio-install.hook'...\n\
         [time] [ALPM-SCRIPTLET] ==> Building image\n\
         [time] [ALPM] running 'zz last.hook'...\n\
         [time] [PACMAN] Running 'pacman --config /tmp/scud-A-3-z/pacman.conf -S -- core/jq'\n\
         [time] [ALPM] running '60-mkinitcpio-remove.hook'...\n",
    );
    // The hooks before a transaction can take away a kernel image.
    assert_eq!(ending("A-3"), Ending::Prepared);
    // The completion belongs to the next one.
    assert_eq!(ending("A-1"), Ending::Started);
    // pacman logs that a hook starts, and nothing when it has ended.
    let hooks = ["90-mkinitcpio-install.hook", "zz last.hook"].map(str::to_owned);
    assert_eq!(
        ending("A-11"),
        Ending::Logged {
            hooks: hooks.into()
        }
    );
    // pacman was never started for it.
    assert_eq!(ending("A-2"), Ending::Missing);
}

#[test]
fn a_transaction_that_ended_badly_has_no_success() {
    let replies = installation();
    let plan = replies.plan(ChangeRequest::Install).unwrap();
    replies.set("-S.code", "1");
    assert!(!replies.complete(plan.clone()).unwrap().succeeded);

    fs::remove_file(replies.directory.path().join("-S.ask")).unwrap();
    replies.set(
        "-S.err",
        "error: failed to init transaction (unable to lock database)\n",
    );
    let error = replies.apply(plan).unwrap_err();
    assert_eq!(error.cause.code(), "backend-busy");
}

#[test]
fn a_package_without_a_record_is_named() {
    let replies = Replies::new();
    for file in ["", "%NAME%"] {
        replies.set("local/jq-1.8.1-1/desc", file);
        let answer = replies.installed();
        assert_eq!(answer.is_ok(), !file.is_empty());
        if let Err(error) = answer {
            assert_eq!(error.cause.code(), "package-database-damaged");
            assert!(error.to_string().contains("jq-1.8.1-1"), "{error}");
        }
    }
}

#[test]
fn a_file_that_does_not_come_and_a_full_disk_are_named() {
    for (printed, expected) in [
        (
            "error: failed retrieving file 'one.pkg' from mirror : Could not connect to server\n\
             error: failed to commit transaction (failed to retrieve some files)\n",
            "backend-unavailable",
        ),
        (
            "error: Partition / too full: 10 blocks needed, 1 blocks free\n\
             error: failed to commit transaction (not enough free disk space)\n",
            "no-space-left",
        ),
    ] {
        let replies = installation();
        let plan = replies.plan(ChangeRequest::Install).unwrap();
        replies.set("-Sw.err", printed);
        replies.set("-Sw.code", "1");
        let error = replies
            .ask(|router| router.verify(&plan, &mut |_| {}))
            .unwrap_err();
        assert_eq!(error.cause.code(), expected);
        assert_eq!(
            error.to_string().contains("one.pkg"),
            expected == "backend-unavailable"
        );
    }
}

/// The receipt of an update of `glibc` and `jq` that did not come to its end.
fn half_an_update(plan: &Plan) -> Receipt {
    let now: Timestamp = SystemTime::UNIX_EPOCH.into();
    Receipt {
        operation_id: Some("A-1".to_owned()),
        requester: None,
        asked: None,
        plan: plan.clone(),
        approval: None,
        evidence: Vec::new(),
        recovery: None,
        repairs: Vec::new(),
        started_at: now.clone(),
        completion: None,
        outcome: Some(Outcome {
            state: OutcomeState::NeedsRepair,
            observed_at: now,
            changes: Vec::new(),
            problems: Vec::new(),
        }),
        events: Vec::new(),
    }
}

#[test]
fn a_repair_installs_what_was_changed_again_and_updates_the_rest() {
    let replies = update();
    let open = vec![half_an_update(
        &replies.plan(ChangeRequest::Update).unwrap(),
    )];
    let repair =
        |open: Vec<Receipt>| replies.ask(|router| router.prepare_repair(open.clone(), &mut |_| {}));
    assert!(repair(Vec::new()).unwrap().proposal.nothing_to_do);

    replies.set("-Slq.out", "glibc\nzlib\nnew\n");
    replies.set(
        "-Su.err",
        "warning: glibc-2.42-1 is up to date -- reinstalling\nwarning: held: ignoring package upgrade\n",
    );
    replies.set("-Su.out", "Packages (2) glibc-2.42-1  zlib-1-1\n\n");
    replies.set("-Su.ask", PROCEED);
    let digest = "a".repeat(64);
    let file = |name: &str, version: &str| {
        format!("core\t{name}\t{version}\tx86_64\t{name}.pkg\t{digest}\t0\n")
    };
    replies.set(
        "-Sup.out",
        &(file("glibc", "2.42-1") + &file("zlib", "1-1")),
    );
    let plan = repair(open.clone()).unwrap();
    let actions: Vec<_> = plan
        .proposal
        .actions
        .iter()
        .map(|one| (one.name.as_str(), one.effect, &one.cause))
        .collect();
    assert_eq!(
        actions,
        [
            ("glibc", Effect::Reinstall, &ActionCause::Repair),
            ("zlib", Effect::Install, &ActionCause::Dependency),
        ]
    );
    // `old` is still installed and in no repository any more. Its successor takes it away, so
    // pacman is asked for that one by its name.
    assert_eq!(
        plan.proposal.remarks,
        ["warning: held: ignoring package upgrade"]
    );
    assert_eq!(plan.proposal.blockers, []);
    let queries = replies.read("queries");
    let asked = queries
        .lines()
        .rfind(|line| line.contains(" -Su "))
        .unwrap();
    assert!(asked.ends_with(" -Su -- glibc new"), "{asked}");

    // pacman gets the same request, and says at the end which files are missing.
    replies.copy("-Su.out", "-Su.then");
    replies.set("-Qkq.out", "glibc /usr/lib/libc.so.6\n");
    let done = replies.complete(plan).unwrap();
    assert!(done.succeeded);
    assert_eq!(
        done.failed_steps,
        ["this file is missing: glibc /usr/lib/libc.so.6"]
    );
}

#[test]
fn a_repair_asks_for_what_is_gone_and_never_counts_a_removal_as_finished() {
    let replies = update();
    let plan = replies.plan(ChangeRequest::Update).unwrap();
    let package = |name: &str, reason| InstalledPackage {
        name: name.to_owned(),
        arch: "x86_64".to_owned(),
        version_raw: "1-1".to_owned(),
        reason,
        incomplete: None,
    };
    let repair = |receipt: &Receipt| {
        let plan = replies.ask(|router| router.prepare_repair(vec![receipt.clone()], &mut |_| {}));
        plan.unwrap().proposal
    };
    // pacman had deleted the record of `lost` and could not write the new one.
    let mut update = half_an_update(&plan);
    let gone = Difference {
        before: Some(package("lost", InstallReason::Dependency)),
        after: None,
    };
    update.outcome.as_mut().unwrap().changes = vec![gone];
    replies.set("-Slq.out", "glibc\nzlib\nnew\n");
    let blocked = repair(&update).blockers;
    assert_eq!(blocked.len(), 1);
    assert_eq!(blocked[0].code, BlockerCode::Incomplete);
    let expected = "lost is missing, and no repository has it.";
    assert!(blocked[0].message.starts_with(expected), "{blocked:?}");

    replies.set("-Slq.out", "glibc\nlost\nzlib\nnew\n");
    replies.set("-Su.out", "Packages (2) glibc-2.42-1  lost-2-1\n\n");
    replies.set("-Su.ask", PROCEED);
    let digest = "a".repeat(64);
    let file = |name: &str, version: &str| {
        format!("core\t{name}\t{version}\tx86_64\t{name}.pkg\t{digest}\t0\n")
    };
    let files = file("glibc", "2.42-1") + &file("lost", "2-1");
    replies.set("-Sup.out", &files);
    let open = vec![update.clone()];
    let repaired = replies
        .ask(|router| router.prepare_repair(open, &mut |_| {}))
        .unwrap();
    assert!(repaired.is_applicable());
    let lost = &repaired.proposal.actions[1];
    assert_eq!(
        (lost.name.as_str(), lost.effect, &lost.cause, lost.reason),
        (
            "lost",
            Effect::Install,
            &ActionCause::Repair,
            InstallReason::Dependency
        )
    );
    replies.copy("-Su.out", "-Su.then");
    let done = replies.complete(repaired).unwrap();
    assert_eq!(done.failed_steps, [""; 0]);
    let queries = replies.read("queries");
    // Whatever pacman is asked for by name becomes explicit.
    assert!(queries.contains(" -Su -- glibc lost\n"), "{queries}");
    assert!(queries.contains(" -D --asdeps -- lost\n"), "{queries}");

    // Somebody has done the same with pacman since, and once it did not come to its end.
    let log = |last: &str| {
        let [first, second] = [
            "/tmp/scud-A-1-x/pacman.conf -Syyu",
            "/etc/pacman.conf -S lost",
        ]
        .map(|words| format!("[time] [PACMAN] Running 'pacman --config {words}'\n"));
        format!(
            "{first}[time] [ALPM] transaction started\n[time] [ALPM] upgraded glibc (1 -> 2)\n\
             {second}[time] [ALPM] transaction started\n\
             [time] [ALPM] reinstalled glibc (2-1)\n[time] [ALPM] installed lost (2-1)\n\
             [time] [ALPM] removed old (1-1)\n[time] [ALPM] installed new (1-1)\n{last}"
        )
    };
    replies.set("pacman.log", &log(""));
    assert!(!repair(&update).nothing_to_do);
    replies.set("pacman.log", &log("[time] [ALPM] transaction completed\n"));
    assert!(repair(&update).nothing_to_do);

    // A removal that stopped in its last hook left no package to install again.
    let mut removal = half_an_update(&plan);
    removal.plan.change = ChangeRequest::Remove;
    removal.plan.proposal.actions = vec![Action {
        effect: Effect::Remove,
        cause: ActionCause::Requested,
        name: "jq".to_owned(),
        arch: "x86_64".to_owned(),
        before_version_raw: Some("1-1".to_owned()),
        after_version_raw: None,
        reason: InstallReason::Explicit,
        artifact: None,
    }];
    removal.outcome.as_mut().unwrap().changes = vec![Difference {
        before: Some(package("jq", InstallReason::Explicit)),
        after: None,
    }];
    let proposal = repair(&removal);
    assert!(!proposal.nothing_to_do && proposal.actions.is_empty());
    let message = &proposal.blockers[0].message;
    assert!(
        message.starts_with("jq was removed, and nothing"),
        "{message}"
    );
    let again = "[time] [ALPM] installed jq (1-1)\n[time] [ALPM] transaction completed\n\
                 [time] [PACMAN] Running 'pacman -R jq'\n[time] [ALPM] transaction started\n\
                 [time] [ALPM] removed jq (1-1)\n[time] [ALPM] transaction completed\n";
    replies.set("pacman.log", &log(again));
    assert!(repair(&removal).nothing_to_do);

    // An installation whose turn had not come is made after all, for whoever asked.
    replies.set("pacman.log", "");
    let mut installation = removal;
    installation.plan.change = ChangeRequest::Install;
    installation.outcome.as_mut().unwrap().changes.clear();
    installation.plan.proposal.actions[0].before_version_raw = None;
    installation.plan.proposal.actions[0].effect = Effect::Install;
    installation.plan.proposal.actions[0].after_version_raw = Some("1-1".to_owned());
    replies.set("-Slq.out", "jq\n");
    replies.set("-Su.out", "Packages (1) jq-1-1\n\n");
    replies.set("-Sup.out", &file("jq", "1-1"));
    let actions = repair(&installation).actions;
    assert_eq!(
        (actions[0].effect, actions[0].reason),
        (Effect::Install, InstallReason::Explicit)
    );
}

/// Replies for an update of `glibc` that brings a new dependency and replaces `old`.
fn update() -> Replies {
    let replies = installation();
    fs::create_dir_all(replies.directory.path().join("local/old-1-1")).unwrap();
    replies.set("local/old-1-1/desc", "%NAME%");
    fs::create_dir_all(replies.directory.path().join("mirror")).unwrap();
    replies.set(
        "-Qi.out",
        &format!(
            "{}\n{}",
            JQ.replace("jq", "glibc").replace("1.8.1-1", "2.42-1"),
            JQ.replace("jq", "old").replace("1.8.1-1", "1-1")
        ),
    );
    replies.set(
        "configuration",
        "[options]\n[core]\nServer = https://mirror\n[extra]\n",
    );
    replies.set("mirror/core.db", "a newer list");
    replies.set("mirror/extra.db", "");
    replies.set(
        "-Su.out",
        "Packages (4) zlib-1-1  glibc-2.43-1  old-1-1 [removal]  new-1-1\n\n",
    );
    let questions = format!(":: Replace old with extra/new? [Y/n]\n{PROCEED}\n");
    replies.set("-Su.ask", &questions);
    let digest = "a".repeat(64);
    let files: String = [
        ("core", "zlib", "1-1"),
        ("core", "glibc", "2.43-1"),
        ("extra", "new", "1-1"),
    ]
    .map(|(repository, name, version)| {
        format!("{repository}\t{name}\t{version}\tx86_64\t{name}.pkg\t{digest}\t1\n")
    })
    .concat();
    replies.set("-Sup.out", &files);
    replies.set("-Syyu.ask", &questions);
    replies.copy("-Su.out", "-Syyu.out");
    replies.refresh().unwrap();
    replies
}

impl Replies {
    fn copy(&self, from: &str, to: &str) {
        let path = |name: &str| self.directory.path().join(name);
        fs::copy(path(from), path(to)).unwrap();
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.directory.path().join(name)).unwrap()
    }

    fn refresh(&self) -> Result<usize, Error> {
        self.ask(|router| router.refresh(&mut |_| {}))
            .map(|answer| answer.value.len())
    }
}

#[test]
fn an_update_is_the_whole_answer_of_pacman_with_the_fetched_lists() {
    let replies = update();
    let plan = replies.plan(ChangeRequest::Update).unwrap();
    let actions: Vec<_> = plan
        .proposal
        .actions
        .iter()
        .map(|action| (action.name.as_str(), action.cause.clone(), action.reason))
        .collect();
    let replaced = ActionCause::ReplacedBy { name: "new".into() };
    assert_eq!(
        actions,
        [
            ("zlib", ActionCause::Dependency, InstallReason::Dependency),
            ("glibc", ActionCause::Update, InstallReason::Explicit),
            // It gets the reason of the package that it replaces.
            ("new", ActionCause::Update, InstallReason::Explicit),
            ("old", replaced, InstallReason::Explicit),
        ]
    );
    assert!(plan.is_applicable() && plan.proposal.synchronizes);
    assert_eq!(plan.package, None);
    // Neither the fetch nor the plan touched pacman's own list.
    assert_eq!(replies.read("sync/core.db"), "");

    // The mirror has something else by now.
    replies.set("mirror/core.db", "an even newer list");
    replies.apply(plan).unwrap();
    assert_eq!(replies.answers(), "y\nnone\ny\ny\n");
    assert_eq!(replies.read("sync/core.db"), "a newer list");
    let queries = replies.read("queries");
    let real = queries.lines().find(|line| line.ends_with(" -Syyu"));
    let real = real.unwrap();
    assert!(
        real.contains("scud-test-operation-") && !real.contains("--dbpath"),
        "{real}"
    );
}

#[test]
fn an_update_with_other_lists_or_packages_than_planned_gets_no_yes() {
    type Edit = fn(&Replies);
    let cases: [(Edit, Component); 3] = [
        (|r| r.set("-Syyu.moves", ""), Component::PackageLists),
        (
            |r| r.set("-Syyu.out", "Packages (1) glibc-2.43-1\n"),
            Component::Proposal,
        ),
        (
            |r| r.set("-Syyu.ask", ":: Replace glibc with extra/musl? [Y/n]\n"),
            Component::Proposal,
        ),
    ];
    for (change, expected) in cases {
        let replies = update();
        let plan = replies.plan(ChangeRequest::Update).unwrap();
        change(&replies);
        let before = replies.answers();
        let error = replies.apply(plan).unwrap_err();
        assert!(
            matches!(&*error.cause, Cause::StalePlan(found) if *found == [expected]),
            "{error}"
        );
        assert!(replies.answers()[before.len()..].ends_with("none\n"));
    }
}

#[test]
fn an_update_needs_a_complete_set_of_lists_that_is_not_older_than_pacmans() {
    let blocker = |replies: &Replies| {
        let blockers = replies.blockers(ChangeRequest::Update);
        assert_eq!(blockers[0].0, BlockerCode::PackageLists);
        assert!(blockers[0].1.contains("scud sources refresh"));
        blockers[0].1.clone()
    };
    let replies = installation();
    assert!(blocker(&replies).contains("no fetched package list of core and"));

    let replies = update();
    let native = fs::File::options()
        .write(true)
        .open(replies.directory.path().join("sync/extra.db"));
    let later = SystemTime::now() + Duration::from_secs(60);
    native.unwrap().set_modified(later).unwrap();
    assert!(blocker(&replies).contains("extra is newer than the fetched one"));
    assert_eq!(replies.answers(), "");
}

#[test]
fn a_failed_fetch_keeps_the_lists_of_the_last_one() {
    let replies = update();
    let plan = replies.plan(ChangeRequest::Update).unwrap();
    replies.set("mirror/core.db", "an even newer list");
    replies.set("-Sy.code", "1");
    let error = replies.refresh().unwrap_err();
    assert_eq!(error.cause.code(), "backend-unavailable");
    assert_eq!(replies.plan(ChangeRequest::Update).unwrap().id, plan.id);

    replies.set("-Sy.code", "0");
    assert_eq!(replies.refresh().unwrap(), 2);
    assert_ne!(replies.plan(ChangeRequest::Update).unwrap().id, plan.id);
    // Only the link and one set of lists are left.
    let left = fs::read_dir(replies.directory.path().join("lists")).unwrap();
    assert_eq!(left.count(), 2);
}

#[test]
fn a_list_that_pacman_never_fetches_is_named_with_its_setting() {
    let replies = update();
    replies.set("Usage.extra", "Search\nInstall\n");
    let blockers = replies.blockers(ChangeRequest::Update);
    assert_eq!(blockers[0].0, BlockerCode::PackageLists);
    assert!(
        blockers[0].1.contains("list of extra, because its `Usage`"),
        "{blockers:?}"
    );
    replies.set("Usage.extra", "Sync\nInstall\nUpgrade\n");
    assert!(replies.plan(ChangeRequest::Update).unwrap().is_applicable());
}

#[test]
fn a_failed_step_and_an_open_decision_are_reported() {
    let new_file = "warning: /etc/jq.conf installed as /etc/jq.conf.pacnew";
    for step in [
        "error: command failed to execute correctly",
        // pacman says these about steps that it could not even start.
        "error: unable to run hook zz.hook: could not satisfy dependencies",
        "error: could not fork a new process (Cannot allocate memory)",
    ] {
        let replies = installation();
        let plan = replies.plan(ChangeRequest::Install).unwrap();
        replies.set("-S.err", "error: failed retrieving a file from a mirror\n");
        let printed = format!("{new_file}\nwarning: something installed as usual\n{step}\n");
        replies.set("-S.then", &printed);
        let completion = replies.complete(plan).unwrap();
        assert!(completion.succeeded);
        assert_eq!(completion.new_configuration, ["/etc/jq.conf.pacnew"]);
        // What went wrong before the yes was no part of the change.
        assert_eq!(completion.failed_steps, [step]);
    }

    let replies = installation();
    let plan = replies.plan(ChangeRequest::Install).unwrap();
    let error = "error: failed to commit transaction (unexpected error)";
    replies.set("-S.fails", &format!("{new_file}\n{error}\n"));
    let completion = replies.complete(plan).unwrap();
    assert!(!completion.succeeded);
    assert_eq!(completion.new_configuration, ["/etc/jq.conf.pacnew"]);
    assert_eq!(completion.failed_steps, [error]);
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

#[test]
fn looking_from_outside_finds_the_lock_and_the_places() {
    let replies = Replies::new();
    let look = || {
        let examined = replies.ask(|router| {
            let target = router.target(Operation::Doctor)?;
            router.examine(&target, Operation::Doctor)
        });
        examined.unwrap()
    };
    let nothing = look();
    assert_eq!(nothing.lock, None);
    let database = nothing.places[1].clone();
    assert_eq!(
        nothing.places,
        [Path::new("/"), &database, &database.join("cache/")]
    );
    fs::write(database.join("db.lck"), "").unwrap();
    let lock = look().lock.unwrap();
    assert_eq!(lock.path, database.join("db.lck"));
    assert!(!lock.predates_boot);
    // A lock from before the last start belongs to nobody any more, and it is still only named.
    let old = fs::File::options().write(true).open(&lock.path).unwrap();
    old.set_modified(SystemTime::UNIX_EPOCH).unwrap();
    assert!(look().lock.unwrap().predates_boot);
    assert!(lock.path.exists());
    // Without its database, pacman says nothing.
    fs::remove_file(database.join("local/ALPM_DB_VERSION")).unwrap();
    let refused = replies.ask(|router| {
        let target = router.target(Operation::Doctor)?;
        router.examine(&target, Operation::Doctor)
    });
    assert_eq!(state(&refused.unwrap_err()), "backend-unavailable");
}
