//! Every root of a user and the host: updated one after the other, looked at, and shown to
//! somebody else. The host is the synthetic adapter, and the roots have the package manager of
//! `exports::world`.

mod doctor;
mod inspect;

use std::sync::{Arc, atomic::AtomicUsize};

use scud_adapter_apt::AptBackend;

use super::*;
use crate::exports::world::Accident;

/// The host with one update of `jq` to 2.0-1, made from the adapter's own fixture.
pub fn host() -> Value {
    let mut host: Value = serde_json::from_str(include_str!(
        "../../../../adapters/synthetic/tests/fixtures/change.json"
    ))
    .unwrap();
    let native = &mut host["environments"][0];
    let jq = |version: &str| json!({ "name": "jq", "versionRaw": version, "arch": "x86_64", "reason": "explicit" });
    native["installed"] = json!([jq("1.8.1-1")]);
    native["installedAfter"] = json!([jq("2.0-1")]);
    native["generation"] = Value::Null;
    native["proposal"]["indexes"] = json!([
        { "sourceId": "arch", "repository": "extra", "publishedAt": "2026-12-15T04:13:58Z" }
    ]);
    native["proposal"]["actions"] = json!([{
        "effect": "upgrade", "cause": { "kind": "update" }, "name": "jq", "arch": "x86_64",
        "beforeVersionRaw": "1.8.1-1", "afterVersionRaw": "2.0-1", "reason": "explicit",
        "artifact": {
            "sourceId": "arch", "repository": "extra", "fileName": "jq.pkg",
            "sha256": "a".repeat(64)
        }
    }]);
    host
}

impl Shell {
    /// Two environments and the host, each with an update of jq.
    pub fn with_updates() -> Self {
        let shell = Self::with_world();
        for name in ["work", "play"] {
            shell.change(&format!("install jq --env {name}"));
        }
        "2.0-1".clone_into(&mut shell.world().version.write().unwrap());
        *shell.host.lock().unwrap() = Some(host());
        shell.world().applied.store(0, Relaxed);
        shell.calls();
        shell
    }

    fn host_has(&self, field: &str, value: Value) {
        let mut host = self.host.lock().unwrap();
        host.as_mut().unwrap()["environments"][0][field] = value;
    }

    /// The host as it is once its update has been made.
    fn host_is_updated(&self) {
        let mut host = self.host.lock().unwrap();
        let native = &mut host.as_mut().unwrap()["environments"][0];
        native["installed"] = native["installedAfter"].clone();
        native["proposal"]["nothingToDo"] = json!(true);
        native["proposal"]["actions"] = json!([]);
    }

    fn updated(&self) -> usize {
        self.world().applied.load(Relaxed)
    }

    /// The IDs of the environments in the order of their turns.
    fn turns(&self) -> [String; 2] {
        let mut ids = ["work", "play"].map(|name| self.environment(name));
        ids.sort();
        ids
    }

    /// The plans that a preview of everything shows, by their root.
    fn plans(&self) -> Vec<(String, String)> {
        plans_of(&self.ask("update --all --dry-run"))
    }

    fn all(&self, options: &str) -> String {
        let plans = self.plans().into_iter();
        let plans: String = plans.map(|(_, plan)| format!(" --plan {plan}")).collect();
        format!("update --all{plans} {options}")
    }
}

/// The root, status and first code of each entry.
fn ends(result: &Value) -> Vec<(String, &str, &str)> {
    let roots = result["payload"]["roots"].as_array().unwrap().iter();
    roots
        .map(|root| {
            let id = root["target"]["environmentId"].as_str().unwrap_or("-");
            let code = root["diagnostics"][0]["code"].as_str().unwrap_or("none");
            (id.to_owned(), root["status"].as_str().unwrap(), code)
        })
        .collect()
}

/// The codes about the whole.
fn codes(result: &Value) -> Vec<&str> {
    let all = result["diagnostics"].as_array().unwrap().iter();
    all.map(|one| one["code"].as_str().unwrap()).collect()
}

/// The plan of each entry, by its root.
fn plans_of(result: &Value) -> Vec<(String, String)> {
    let roots = result["payload"]["roots"].as_array().unwrap().iter();
    roots
        .map(|root| {
            let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
            (
                text(&root["target"]["environmentId"]),
                text(&root["payload"]["plan"]["id"]),
            )
        })
        .collect()
}

fn code(result: &Value) -> &str {
    result["diagnostics"][0]["code"].as_str().unwrap_or("none")
}

#[test]
fn each_root_has_its_own_end_and_the_whole_is_only_partial() {
    let shell = Shell::with_updates();
    let [first, second] = shell.turns();
    let line = shell.all("");
    *shell.world().accident.write().unwrap() = Some(Accident::Failed);
    let result = shell.ask(&line);
    // The user may not change the host. The entry has the plan all the same.
    assert_eq!(
        ends(&result),
        [
            (first.clone(), "partial", "needs-repair"),
            (second.clone(), "success", "none"),
            ("native".to_owned(), "unauthorized", "permission-denied"),
        ]
    );
    let roots = &result["payload"]["roots"];
    assert_eq!(roots[2]["payload"]["plan"]["requiresRoot"], true);
    assert_eq!(result["payload"]["ownerUid"], 1000);
    assert_eq!(
        (result["status"].as_str(), code(&result)),
        (Some("partial"), "not-every-root")
    );
    assert_eq!(result["target"], Value::Null);
    let message = result["diagnostics"][0]["message"].as_str().unwrap();
    assert!(
        message.starts_with("2 of 3 roots are not as asked: "),
        "{message}"
    );
    assert_eq!(result["diagnostics"][0]["retry"], "after-reconcile");
    // Each has a record of its own, and the packages are what the entries say.
    assert_eq!(shell.updated(), 2);
    let own = |index: usize| roots[index]["payload"]["receipt"]["operationId"].clone();
    assert_ne!(own(0), own(1));
    for index in [0, 1] {
        let change = &roots[index]["payload"]["receipt"]["outcome"]["changes"][0];
        assert_eq!(change["after"]["versionRaw"], "2.0-1");
    }
    // The lists that a root used have their date.
    let index = &roots[2]["payload"]["plan"]["indexes"][0];
    assert_eq!(index["publishedAt"], "2026-12-15T04:13:58Z");
}

#[test]
fn only_a_named_plan_is_carried_out() {
    let shell = Shell::with_updates();
    let [first, second] = shell.turns();
    let plans = shell.plans();
    let (_, plan) = &plans[1];
    let old = format!("1-0-0-0-{}", "0".repeat(64));
    let old = match plan.rsplit_once('-') {
        Some((start, _)) => format!("{start}-{}", "0".repeat(64)),
        None => old,
    };
    let result = shell.ask(&format!("update --all --plan {plan} --plan {old}"));
    assert_eq!(
        ends(&result),
        [
            (first, "rejected", "not-approved"),
            (second, "success", "none"),
            ("native".to_owned(), "unauthorized", "permission-denied"),
        ]
    );
    assert_eq!(result["status"], "partial");
    assert_eq!(shell.updated(), 1);
    // The other plan belongs to nobody, and the result says so.
    assert_eq!(code(&result), "not-every-root");
    let warning = &result["diagnostics"][1];
    assert_eq!(
        (&warning["severity"], &warning["code"]),
        (&json!("warning"), &json!("stale-plan"))
    );
    assert!(warning["message"].as_str().unwrap().contains(&old));

    // One change still has one plan.
    let one = shell.ask(&format!("update --env work --plan {plan} --plan {old}"));
    assert_eq!(code(&one), "invalid-arguments");
    for option in ["--env work", "--scope user"] {
        let refused = shell.ask(&format!("update --all {option}"));
        assert_eq!(code(&refused), "invalid-arguments", "{option}");
    }
    assert_eq!(shell.updated(), 1);
}

#[test]
fn an_interruption_leaves_the_rest_not_started() {
    let mut shell = Shell::with_updates();
    let [first, second] = shell.turns();
    let line = shell.all("");
    let updated = shell.world().applied.clone();
    shell.interrupted = Box::new(move || updated.load(Relaxed) >= 1);
    let result = shell.ask(&line);
    assert_eq!(
        ends(&result),
        [
            (first, "success", "none"),
            (second, "rejected", "not-started"),
            ("native".to_owned(), "rejected", "not-started"),
        ]
    );
    assert_eq!(
        (result["status"].as_str(), shell.updated()),
        (Some("partial"), 1)
    );
    // The other two approved plans can still be the current ones.
    assert_eq!(codes(&result), ["not-every-root"]);

    // Before the first turn, nothing at all has changed.
    shell.interrupted = Box::new(|| true);
    let result = shell.ask(&line);
    assert_eq!(
        (result["status"].as_str(), shell.updated()),
        (Some("rejected"), 1)
    );
    assert_eq!(codes(&result), ["not-every-root"]);

    // Once every root has shown its plan, the one that is left over is nobody's.
    shell.interrupted = Box::new(|| false);
    let result = shell.ask(&line);
    assert_eq!(shell.updated(), 2);
    let old = result["payload"]["roots"][0]["payload"]["receipt"]["plan"]["id"].clone();
    assert!(!line.contains(old.as_str().unwrap()), "it has a new plan");
    assert_eq!(codes(&result), ["not-every-root", "stale-plan"]);
}

#[test]
fn an_interruption_before_a_change_begins_leaves_that_root_too() {
    for looks in 0.. {
        let mut shell = Shell::with_updates();
        let [first, second] = shell.turns();
        let line = shell.all("");
        let asked = Arc::new(AtomicUsize::new(0));
        shell.interrupted = Box::new(move || asked.fetch_add(1, Relaxed) >= looks);
        let result = shell.ask(&line);
        let found = ends(&result);
        let done = found.iter().filter(|(_, end, _)| *end == "success").count();
        let expected = |id: &String, turn: usize| match turn < done {
            true => (id.clone(), "success", "none"),
            false => (id.clone(), "rejected", "not-started"),
        };
        assert_eq!(found[..2], [expected(&first, 0), expected(&second, 1)]);
        // What did not begin left no checkpoint.
        assert_eq!(
            (shell.updated(), shell.runtime.held().images.len()),
            (done, done),
            "{looks}"
        );
        let operations = shell.ask("history")["payload"]["operations"].clone();
        let states = operations.as_array().unwrap().iter().skip(2 + done);
        let states: Vec<_> = states.map(|one| &one["outcome"]["state"]).collect();
        // Only the very last look comes after the record with which a change begins.
        let last = json!("not-applied");
        assert!(
            states.is_empty() || states == [&last],
            "{looks}: {states:?}"
        );
        if done == 2 {
            assert!(looks > 10, "only {looks} looks");
            break;
        }
    }
}

/// Each of the two looks right before a change has a test that only it can pass.
#[test]
fn the_last_looks_before_a_change_are_both_there() {
    // While the packages are compared for the last time, before the record is written.
    let mut shell = Shell::with_updates();
    let [first, _] = shell.turns();
    let line = shell.all("");
    // The plan is made again, and then somebody looks at the packages once more.
    let (looks, last) = (shell.world().looks.clone(), 2);
    looks.store(0, Relaxed);
    shell.interrupted = Box::new(move || looks.load(Relaxed) >= last);
    let result = shell.ask(&line);
    assert_eq!(ends(&result)[0], (first.clone(), "rejected", "not-started"));
    assert_eq!((shell.updated(), shell.operations().len()), (0, 2));

    // While the record is written, before the package manager is started.
    let mut shell = Shell::with_updates();
    let [first, _] = shell.turns();
    let line = shell.all("");
    let records = shell.path("user-operations");
    let count = move || {
        let files = fs::read_dir(&records).unwrap().flatten();
        let is_record = |file: &fs::DirEntry| file.path().extension() == Some("json".as_ref());
        files.filter(is_record).count()
    };
    let before = count();
    shell.interrupted = Box::new(move || count() > before);
    let result = shell.ask(&line);
    assert_eq!(ends(&result)[0], (first, "rejected", "not-started"));
    let operations = shell.operations();
    assert_eq!((shell.updated(), operations.len()), (0, 3));
    assert_eq!(operations[2]["outcome"]["state"], "not-applied");
}

#[test]
fn an_interruption_ends_the_wait_for_another_scud() {
    let mut shell = Shell::with_updates();
    let [first, second] = shell.turns();
    let line = shell.all("--wait 600");
    let lock = fs::File::create(shell.path("user-operations/lock")).unwrap();
    lock.lock().unwrap();
    let asked = Arc::new(AtomicUsize::new(0));
    let until = 40;
    let looks = asked.clone();
    shell.interrupted = Box::new(move || looks.fetch_add(1, Relaxed) >= until);
    let result = shell.ask(&line);
    let not_started = |id| (id, "rejected", "not-started");
    let expected = [first, second, "native".to_owned()].map(not_started);
    assert_eq!(ends(&result), expected);
    assert!(asked.load(Relaxed) > until);
    // The entry says which plan was about to be carried out.
    let plan = &result["payload"]["roots"][0]["payload"]["plan"]["id"];
    assert!(line.contains(plan.as_str().unwrap()));
    assert_eq!(shell.updated(), 0);
}

#[test]
fn after_a_kill_the_same_request_goes_on_with_the_others() {
    let mut shell = Shell::with_updates();
    let [first, second] = shell.turns();
    let line = shell.all("--request monthly");
    let updated = shell.world().applied.clone();
    shell.interrupted = Box::new(move || {
        assert!(updated.load(Relaxed) == 0, "Scud was killed");
        false
    });
    let killed = panic::catch_unwind(panic::AssertUnwindSafe(|| shell.ask(&line)));
    assert!(killed.is_err());
    assert_eq!(shell.updated(), 1);

    shell.interrupted = Box::new(|| false);
    let result = shell.ask(&line);
    assert_eq!(
        ends(&result),
        [
            (first, "unchanged", "none"),
            (second, "success", "none"),
            ("native".to_owned(), "unauthorized", "permission-denied"),
        ]
    );
    // The first entry is what was recorded then, and nothing was done to that root again.
    let done = &result["payload"]["roots"][0]["payload"]["receipt"]["outcome"];
    assert_eq!(
        (done["state"].as_str(), shell.updated()),
        (Some("succeeded"), 2)
    );
    assert_eq!(result["status"], "partial");
}

#[test]
fn everything_is_up_to_date_only_if_every_root_says_so() {
    let shell = Shell::with_updates();
    assert_eq!(shell.ask("update --all")["status"], "success", "a preview");
    let done = shell.ask(&shell.all(""));
    assert_eq!(done["status"], "partial");
    assert_eq!(
        shell.ask("update --all")["status"],
        "success",
        "the host is left"
    );
    shell.host_is_updated();
    let nothing = shell.ask("update --all");
    assert_eq!(
        (nothing["status"].as_str(), code(&nothing)),
        (Some("unchanged"), "none")
    );
    let text = shell.text("update --all");
    assert!(
        text.ends_with(
            "Roots: 3 nothing to do.\nThey are the environments of user 1000 and the host. \
         Environments of other users are not among them.\n"
        ),
        "{text}"
    );

    // A root that does not answer is neither up to date nor updated.
    shell.host.lock().unwrap().as_mut().unwrap()["environments"][0]["probeFailure"] =
        json!("unavailable");
    let result = shell.ask("update --all");
    assert_eq!(
        (result["status"].as_str(), code(&result)),
        (Some("failed"), "not-every-root")
    );
    assert_eq!(ends(&result)[2].2, "backend-unavailable");
    shell.host.lock().unwrap().as_mut().unwrap()["environments"][0]["probeFailure"] = Value::Null;

    // An environment that is not finished has its own entry too.
    shell.runtime.held().dies_at = Some("create");
    let line = "create half --distro ubuntu --release 24.04";
    assert!(panic::catch_unwind(panic::AssertUnwindSafe(|| shell.run(line))).is_err());
    shell.runtime.held().dies_at = None;
    let result = shell.ask("update --all");
    let codes: Vec<_> = ends(&result)
        .into_iter()
        .map(|(.., code)| code.to_owned())
        .collect();
    assert_eq!(codes.len(), 4);
    assert!(
        codes.contains(&"environment-not-ready".to_owned()),
        "{codes:?}"
    );
}

#[test]
fn a_record_of_environments_that_cannot_be_read_is_no_success() {
    let mut shell = Shell::with_updates();
    shell.host_is_updated();
    shell.world = None;
    fs::write(shell.path("user/registry.json"), "{").unwrap();
    let result = shell.ask("update --all");
    assert_eq!(
        ends(&result),
        [
            ("-".to_owned(), "failed", "environment-record-unusable"),
            ("native".to_owned(), "unchanged", "none"),
        ]
    );
    assert_eq!(result["status"], "failed");
}

#[test]
fn on_a_terminal_each_root_is_a_question_of_its_own() {
    let mut shell = Shell::with_updates();
    let [_, second] = shell.turns();
    shell.answer = Some(false);
    let words = ["update", "--all"];
    let (end, text, _) = shell.start(&words, true);
    assert_eq!(
        (end, shell.updated()),
        (End::Status(Status::Unauthorized), 0)
    );
    // The answer was about the plan that each entry shows.
    assert_eq!(text.matches("error[not-approved]").count(), 2, "{text}");
    assert_eq!(
        text.matches("upgrade ubuntu:noble/jq 1.0-1 -> 2.0-1")
            .count(),
        2,
        "{text}"
    );
    shell.answer = Some(true);
    let text = shell.text("update --all");
    assert_eq!(shell.updated(), 2);
    let question = shell.asked.lock().unwrap().clone();
    assert!(
        question.starts_with(&format!("update in {second},")),
        "{question}"
    );
    assert!(text.contains("Roots: 1 not as asked, 2 updated."), "{text}");
    assert!(text.contains("error[permission-denied]"), "{text}");
    assert!(
        text.contains("Package lists: extra of 2026-12-15T04:13:58Z"),
        "{text}"
    );
}

#[test]
fn each_root_shows_its_way_back_and_loses_it_only_on_demand() {
    let shell = Shell::with_updates();
    let recoveries = |result: &Value| {
        let roots = result["payload"]["roots"].as_array().unwrap().iter();
        let shown = roots.map(|root| {
            let payload = &root["payload"];
            let found = match payload.get("receipt") {
                Some(receipt) => &receipt["recovery"],
                None => &payload["recovery"],
            };
            let text = found["reason"].as_str().or(found["kind"].as_str());
            text.unwrap_or_else(|| panic!("{root:#}")).to_owned()
        });
        shown.collect::<Vec<_>>()
    };
    let kept = ["checkpoint", "checkpoint", "native-host"];
    let declined = ["declined", "declined", "native-host"];
    assert_eq!(recoveries(&shell.ask("update --all --dry-run")), kept);
    let options = "update --all --no-checkpoint --dry-run";
    assert_eq!(recoveries(&shell.ask(options)), declined);
    let text = shell.text(options);
    let plans = shell.plans();
    let again = format!(
        "scud update --all --no-checkpoint --plan {} --plan {}\n",
        plans[0].1, plans[1].1
    );
    assert!(text.ends_with(&again), "{text}");
    // Also where nobody has approved anything yet.
    let text = shell.text("update --all");
    assert_eq!(text.matches("error[not-approved]").count(), 2, "{text}");
    assert_eq!(text.matches("  way back: first a").count(), 2, "{text}");
    assert_eq!(text.matches("  no way back: ").count(), 1, "{text}");

    // A program runs, so there is no checkpoint, and nothing is changed without one.
    shell.runtime.held().programs = vec!["bash".to_owned()];
    let refused = shell.ask(&shell.all(""));
    let codes: Vec<_> = ends(&refused).into_iter().map(|(.., code)| code).collect();
    assert_eq!(
        codes,
        [
            "checkpoint-failed",
            "checkpoint-failed",
            "permission-denied"
        ]
    );
    assert_eq!(shell.updated(), 0);
    // The plans are the ones that were approved.
    assert_eq!(refused["diagnostics"].as_array().unwrap().len(), 1);
    assert_eq!(plans_of(&refused), shell.plans());
    let done = shell.ask(&shell.all("--no-checkpoint"));
    assert_eq!(recoveries(&done), declined);
    assert_eq!((shell.updated(), shell.runtime.held().images.len()), (2, 0));

    // Otherwise each root has a checkpoint of its own, and its operation leads back to it.
    let shell = Shell::with_updates();
    let done = shell.ask(&shell.all(""));
    assert_eq!(recoveries(&done), kept);
    assert_eq!((shell.updated(), shell.runtime.held().images.len()), (2, 2));
    for (root, environment) in shell.turns().iter().enumerate() {
        let receipt = &done["payload"]["roots"][root]["payload"]["receipt"];
        let operation = receipt["operationId"].as_str().unwrap();
        let back = shell.ask(&format!("rollback {operation}"));
        assert_eq!(back["target"]["environmentId"], *environment);
        assert_eq!(
            back["payload"]["checkpoint"], receipt["recovery"]["id"],
            "{back:#}"
        );
    }
}

#[test]
fn what_nobody_knows_about_one_root_does_not_stop_another() {
    let shell = Shell::with_updates();
    let [first, second] = shell.turns();
    let line = shell.all("");
    *shell.world().accident.write().unwrap() = Some(Accident::Killed);
    assert!(panic::catch_unwind(panic::AssertUnwindSafe(|| shell.ask(&line))).is_err());
    let result = shell.ask(&line);
    let found = ends(&result);
    assert_eq!(found[0].0, first);
    assert_ne!(found[0].1, "success");
    assert_eq!(found[1], (second, "success", "none"));
    // Nothing is claimed about the first one.
    assert_eq!(
        (result["status"].as_str(), code(&result)),
        (Some("partial"), "not-every-root")
    );
}

#[test]
fn a_root_is_let_go_before_the_next_one_has_its_turn() {
    let shell = Shell::with_world();
    let registry = EnvironmentRegistry::new(shell.path("user"), Owner::User { uid: 1000 }, "test");
    let apt = AptBackend::new(&*shell.runtime, registry);
    shell.calls();
    // Its scripts look at this machine and make no sense of it. Only the order counts here.
    for record in apt.environments().unwrap() {
        let settings = scud_core::EffectiveSettings::resolve(Vec::new());
        let settings = settings.within(record.environment_id);
        let backends: [&dyn Backend; 1] = [&apt];
        let router = scud_core::Router::new(&backends, &settings);
        let _ = router.inventory(&mut |_| {});
        apt.leave();
    }
    let calls = shell.calls();
    let order: Vec<_> = calls
        .iter()
        .filter_map(|call| call.split(' ').next())
        .filter(|call| ["start", "stop"].contains(call))
        .collect();
    assert_eq!(order, ["start", "stop", "start", "stop"], "{calls:?}");
}
