//! Checkpoints before an update, and the way back to them. The runtime and the package manager are
//! stand-ins, and the records are real. What Podman stores is tested in `runtimes/oci-podman` and
//! `tests/foreign-root`.

use crate::exports::{code, world::Accident};

use super::*;

const VERSION: &str = "2.0-1";

impl Shell {
    /// Two environments. The one called `work` has jq in version 1.0-1, and 2.0-1 is offered.
    fn with_old_jq() -> Self {
        let shell = Self::with_world();
        shell.change("install jq --env work");
        shell.offer(VERSION);
        shell
    }

    fn offer(&self, version: &str) {
        version.clone_into(&mut self.world().version.write().unwrap());
    }

    /// What Scud recorded about `work`.
    fn work(&self) -> Value {
        self.json("inspect work")["payload"]["environment"].clone()
    }

    fn checkpoints(&self) -> Vec<Value> {
        self.work()["checkpoints"].as_array().unwrap().clone()
    }

    fn versions(&self) -> Vec<(String, String)> {
        let listed = self.ask("list --env work");
        let packages = listed["payload"]["packages"].as_array().unwrap();
        let text = |package: &Value, field: &str| package[field].as_str().unwrap().to_owned();
        let all = packages
            .iter()
            .map(|one| (text(one, "name"), text(one, "versionRaw")));
        all.collect()
    }

    fn images(&self) -> usize {
        self.runtime.held().images.len()
    }

    fn dies(&self, step: &'static str, line: &str) {
        self.runtime.held().dies_at = Some(step);
        let run = panic::AssertUnwindSafe(|| self.ask(line));
        assert!(panic::catch_unwind(run).is_err(), "{line} at {step}");
        self.runtime.held().dies_at = None;
    }
}

fn operation(done: &Value) -> String {
    let id = &done["payload"]["receipt"]["operationId"];
    id.as_str().unwrap_or_else(|| panic!("{done:#}")).to_owned()
}

fn jq(version: &str) -> Vec<(String, String)> {
    [
        ("dpkg", "1.22.6ubuntu6.5"),
        ("jq", version),
        ("libjq1", version),
    ]
    .map(|(name, version)| (name.to_owned(), version.to_owned()))
    .to_vec()
}

#[test]
fn an_update_can_be_taken_back_once() {
    let shell = Shell::with_old_jq();
    let shown = shell.ask("update --env work --dry-run");
    let recovery = &shown["payload"]["recovery"];
    assert_eq!(
        *recovery,
        json!({"kind": "checkpoint", "id": null, "excluded": ["/home"], "bytes": 3_000_000})
    );
    assert_eq!(shell.images(), 0, "a preview stores nothing");
    // The way back is no part of what is approved.
    let without = shell.ask("update --no-checkpoint --env work --dry-run");
    assert_eq!(
        without["payload"]["plan"]["id"],
        shown["payload"]["plan"]["id"]
    );
    assert_eq!(
        without["payload"]["recovery"],
        json!({"kind": "none", "reason": "declined"})
    );

    let old = shell.root("work");
    shell.calls();
    let updated = shell.change("update --env work");
    let calls = shell.calls();
    let at = |name: &str| {
        calls
            .iter()
            .position(|call| *call == format!("{name} {old}"))
    };
    assert!(at("stop") < at("store") && at("stop").is_some());
    assert_eq!(shell.versions(), jq(VERSION));
    let [checkpoint] = &shell.checkpoints()[..] else {
        panic!("not one checkpoint")
    };
    let recovery = &updated["payload"]["receipt"]["recovery"];
    assert_eq!(recovery["id"], checkpoint["id"]);
    let stored = checkpoint["inventory"].as_array().unwrap();
    let versions: Vec<_> = stored.iter().map(|one| &one["versionRaw"]).collect();
    assert_eq!(versions, ["1.22.6ubuntu6.5", "1.0-1", "1.0-1"]);

    let id = operation(&updated);
    let before = shell.work();
    let preview = shell.ask(&format!("rollback {id}"));
    let payload = &preview["payload"];
    assert_eq!(payload["lost"][0]["operationId"], id.as_str());
    assert_eq!(payload["lost"].as_array().unwrap().len(), 1);
    assert_eq!(payload["keptRoot"], old.as_str());
    let changes = payload["packages"].as_array().unwrap();
    assert_eq!(changes.len(), 2, "{changes:#?}");
    assert_eq!(changes[0]["before"]["versionRaw"], VERSION);
    assert_eq!(changes[0]["after"]["versionRaw"], "1.0-1");
    assert_eq!(shell.work(), before, "a preview changes nothing");
    let text = shell.text(&format!("rollback {id}"));
    for expected in [
        format!("jq: {VERSION} explicit -> 1.0-1 explicit"),
        format!("taken back: update, operation {id}"),
        format!(
            "stays as it is now: {}",
            before["dataVolumes"][0].as_str().unwrap()
        ),
        format!("only in the old root, which stays: {old}"),
        "--generation 1 --yes".to_owned(),
    ] {
        assert!(text.contains(&expected), "{expected}: {text}");
    }

    let line = format!("rollback {id} --generation 1 --request back --yes");
    let back = shell.ask(&line);
    assert_eq!(back["status"], "success", "{back:#}");
    let now = shell.work();
    assert_eq!(
        (&now["state"], &now["current"]),
        (&json!("ready"), &json!(2))
    );
    let roots = now["generations"].as_array().unwrap();
    assert_eq!(roots[0]["state"], "superseded");
    assert_eq!(roots[1]["restoredFrom"], checkpoint["id"]);
    assert_eq!(roots[1]["image"], roots[0]["image"]);
    assert_eq!(now["dataVolumes"], before["dataVolumes"]);
    assert!(shell.runtime.held().containers.contains_key(&old));
    assert_eq!(shell.versions(), jq("1.0-1"));

    // The generation in it is an old one by now, and the answer is still that of the first time.
    let again = shell.ask(&line);
    assert_eq!(again["status"], "unchanged", "{again:#}");
    assert_eq!(shell.work(), now);
    // The same request means nothing else.
    assert_eq!(
        code(&shell.ask("env rebuild work --request back")),
        "request-already-used"
    );
    let other = shell.ask(&format!("rollback {id} --generation 1 --yes"));
    assert_eq!(code(&other), "stale-generation");
}

#[test]
fn nothing_is_updated_without_a_checkpoint_unless_somebody_says_so() {
    type Trouble = fn(&mut Held);
    let troubles: [(&str, Trouble); 5] = [
        (
            "programs run in it, which have to end first: bash",
            |held| {
                held.programs = vec!["bash".to_owned()];
            },
        ),
        ("too little room", |held| {
            held.no_room = Some("too little room")
        }),
        ("it could not be used again as it is", |held| {
            held.sources = Some(SOURCES.replace("Types: deb", "Types: deb\nTrusted: yes"));
        }),
        ("store failed", |held| held.fails_at = Some("store")),
        ("stop failed", |held| held.fails_at = Some("stop")),
    ];
    for (reason, trouble) in troubles {
        let shell = Shell::with_old_jq();
        trouble(&mut shell.runtime.held());
        let before = shell.world().applied.load(Relaxed);
        let refused = shell.decide("update --env work");
        assert_eq!(code(&refused), "checkpoint-failed", "{refused:#}");
        let message = refused["diagnostics"][0]["message"].as_str().unwrap();
        assert!(
            message.contains(reason) && message.contains("--no-checkpoint"),
            "{message}"
        );
        assert_eq!(shell.world().applied.load(Relaxed), before);
        assert_eq!(
            (shell.checkpoints().len(), shell.images()),
            (0, 0),
            "{reason}"
        );
        assert_eq!(shell.work()["state"], "ready");
        assert_eq!(shell.versions(), jq("1.0-1"));

        let done = shell.change("update --no-checkpoint --env work");
        let recovery = &done["payload"]["receipt"]["recovery"];
        assert_eq!(*recovery, json!({"kind": "none", "reason": "declined"}));
        let back = shell.ask(&format!("rollback {}", operation(&done)));
        assert_eq!(code(&back), "no-checkpoint");
    }
    // The preview says it before anybody agrees.
    let shell = Shell::with_old_jq();
    shell.runtime.held().no_room = Some("too little room");
    let shown = shell.ask("update --env work --dry-run");
    assert_eq!(
        shown["payload"]["recovery"]["problems"],
        json!(["too little room"])
    );
}

#[test]
fn an_interrupted_checkpoint_is_removed_and_never_offered() {
    for step in ["measure", "start", "run", "stop", "store"] {
        let shell = Shell::with_old_jq();
        let plan = shell.ask("update --env work --dry-run");
        let plan = plan["payload"]["plan"]["id"].as_str().unwrap().to_owned();
        let before = shell.world().applied.load(Relaxed);
        shell.dies(step, &format!("update --env work --plan {plan}"));
        assert_eq!(shell.world().applied.load(Relaxed), before, "{step}");
        assert_eq!(shell.work()["state"], "ready");
        assert_eq!(
            shell.ask("history")["payload"]["operations"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        let left = shell.checkpoints();
        assert_eq!(left.len(), usize::from(step == "store"), "{step}");
        if let [left] = &left[..] {
            assert_eq!((&left["stored"], shell.images()), (&Value::Null, 1));
            let id = left["id"].as_str().unwrap();
            assert_eq!(
                code(&shell.ask(&format!("rollback {id}"))),
                "checkpoint-unfinished"
            );
            // Whatever comes next removes it, also a look at the operations.
            assert_eq!(shell.ask("reconcile")["status"], "unchanged");
            assert_eq!((shell.checkpoints().len(), shell.images()), (0, 0));
        }
        shell.change("update --env work");
        assert_eq!((shell.checkpoints().len(), shell.images()), (1, 1));
    }
}

#[test]
fn an_unfinished_checkpoint_that_cannot_be_removed_is_reported() {
    let shell = Shell::with_old_jq();
    shell.dies("store", "env checkpoint work");
    shell.runtime.held().fails_at = Some("remove-image");
    let made = shell.ask("env create more --distro ubuntu --release 24.04");
    assert_eq!(
        (&made["status"], code(&made)),
        (&json!("success"), "cleanup-failed")
    );
    shell.runtime.held().fails_at = None;
    let made = shell.ask("env rebuild play");
    assert_eq!(
        (
            made["diagnostics"].as_array().unwrap().len(),
            shell.images()
        ),
        (0, 0)
    );
}

#[test]
fn a_checkpoint_of_an_update_that_was_not_made_does_not_stay() {
    let shell = Shell::with_old_jq();
    let first = operation(&shell.change("update --env work"));
    shell.offer("3.0-1");
    let kept = shell.checkpoints();
    for (step, expected) in [("verify", "verification-failed"), ("apply", "stale-plan")] {
        *shell.world().refuses.write().unwrap() = Some(step);
        let refused = shell.decide("update --env work");
        assert_eq!(code(&refused), expected);
        // The way back from the update before is still there.
        assert_eq!(
            (shell.checkpoints(), shell.images()),
            (kept.clone(), 1),
            "{step}"
        );
        if step == "apply" {
            let receipt = &shell.ask("history")["payload"]["operations"][2];
            assert_eq!(receipt["outcome"]["state"], "not-applied");
            assert_eq!(receipt["recovery"]["reason"], "nothing-changed");
        }
    }
    *shell.world().refuses.write().unwrap() = None;
    let back = shell.ask(&format!("rollback {first} --yes"));
    assert_eq!(back["status"], "success");
    assert_eq!(shell.versions(), jq("1.0-1"));
}

#[test]
fn only_the_newest_checkpoint_of_an_update_stays() {
    let shell = Shell::with_old_jq();
    let own = shell.ask("env checkpoint work");
    assert_eq!(own["payload"]["excluded"], json!(["/home"]));
    let own = own["payload"]["checkpoint"].as_str().unwrap().to_owned();
    let first = operation(&shell.change("update --env work"));
    assert_eq!(shell.images(), 2);
    shell.offer("3.0-1");
    let second = operation(&shell.change("update --env work"));
    let kept = shell.checkpoints();
    let requested: Vec<_> = kept.iter().map(|one| &one["requestedBy"]).collect();
    assert_eq!(
        (requested, shell.images()),
        (vec![&json!("user"), &json!("update")], 2)
    );
    assert_eq!(
        code(&shell.ask(&format!("rollback {first}"))),
        "checkpoint-gone"
    );

    // One that a root was made from is needed as long as there is that root.
    let back = shell.ask(&format!("rollback {second} --yes"));
    assert_eq!(back["status"], "success");
    assert_eq!(shell.versions(), jq(VERSION));
    let used = kept[1]["id"].as_str().unwrap();
    assert_eq!(
        code(&shell.ask(&format!("env checkpoint work --remove {used}"))),
        "checkpoint-in-use"
    );
    shell.change("update --env work");
    assert_eq!((shell.checkpoints().len(), shell.images()), (3, 3));

    // The room that all of them take is shown.
    let listed = shell.json("list");
    let storage = listed["payload"]["storage"].as_array().unwrap();
    let sizes: Vec<_> = storage
        .iter()
        .filter(|one| one["kind"] == "checkpoint")
        .collect();
    assert_eq!(sizes.len(), 3);
    assert!(sizes.iter().all(|one| one["bytes"] == 3_000_000));
    assert!(shell.text("env list").contains("checkpoints: 3, 9 MiB"));
    assert!(
        shell
            .text("env inspect work")
            .contains(&format!("checkpoint {own}: generation 1"))
    );

    let removed = shell.ask(&format!("env checkpoint work --remove {own}"));
    assert_eq!((&removed["status"], shell.images()), (&json!("success"), 2));
    assert_eq!(
        code(&shell.ask(&format!("env checkpoint work --remove {own}"))),
        "checkpoint-gone"
    );
    let preview = shell.json("remove work");
    assert_eq!(
        preview["payload"]["retirement"]["checkpoints"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let gone = shell.json("remove work --yes");
    assert_eq!((&gone["status"], shell.images()), (&json!("success"), 0));
    assert_eq!(
        code(&shell.ask(&format!("rollback {second}"))),
        "checkpoint-gone"
    );
}

#[test]
fn a_checkpoint_that_cannot_be_removed_is_reported_and_keeps_no_other() {
    let shell = Shell::with_old_jq();
    let codes = |answer: &Value| -> Vec<String> {
        let all = answer["diagnostics"].as_array().unwrap().iter();
        all.map(|one| one["code"].as_str().unwrap().to_owned())
            .collect()
    };
    shell.change("update --env work");
    let held = shell.checkpoints().remove(0);
    let image = held["image"].as_str().unwrap().to_owned();
    shell.runtime.held().stuck = vec![image];
    for version in ["3.0-1", "4.0-1", "5.0-1"] {
        shell.offer(version);
        let done = shell.change("update --env work");
        assert_eq!(codes(&done), ["cleanup-failed"]);
        let message = done["diagnostics"][0]["message"].as_str().unwrap();
        let id = held["id"].as_str().unwrap();
        assert!(
            message.contains(id) && message.contains("in use by a container"),
            "{message}"
        );
        // Only that one and the newest.
        assert_eq!((shell.checkpoints().len(), shell.images()), (2, 2));
    }

    // Why a command failed matters more than what it left.
    shell.offer("6.0-1");
    shell.runtime.held().stuck = vec![String::new()];
    *shell.world().refuses.write().unwrap() = Some("verify");
    let refused = shell.decide("update --env work");
    assert_eq!(codes(&refused), ["verification-failed", "cleanup-failed"]);
    *shell.world().refuses.write().unwrap() = None;
    shell.runtime.held().fails_at = Some("store");
    let refused = shell.decide("update --env work");
    assert_eq!(codes(&refused), ["checkpoint-failed"]);
    let message = refused["diagnostics"][0]["message"].as_str().unwrap();
    assert!(message.contains("store failed"), "{message}");

    shell.runtime.held().fails_at = None;
    shell.runtime.held().stuck.clear();
    let done = shell.change("update --env work");
    assert_eq!(done["diagnostics"], json!([]));
    assert_eq!((shell.checkpoints().len(), shell.images()), (1, 1));
}

#[test]
fn a_checkpoint_brings_back_an_environment_that_a_change_broke() {
    for accident in [Accident::Killed, Accident::Failed] {
        let shell = Shell::with_old_jq();
        let plan = shell.ask("update --env work --dry-run");
        let plan = plan["payload"]["plan"]["id"].as_str().unwrap().to_owned();
        let line = format!("update --env work --plan {plan}");
        *shell.world().accident.write().unwrap() = Some(accident);
        let _ = panic::catch_unwind(panic::AssertUnwindSafe(|| shell.ask(&line)));
        let operations = shell.ask("history")["payload"]["operations"].clone();
        let id = operations[1]["operationId"].as_str().unwrap().to_owned();
        assert_eq!(operations[1]["recovery"]["kind"], "checkpoint");
        if accident == Accident::Killed {
            // How it ended can still be seen now, and not once there is another root.
            let refused = shell.ask(&format!("rollback {id} --yes"));
            assert_eq!(code(&refused), "operation-unresolved");
            shell.ask("reconcile");
        }
        assert_eq!(shell.work()["current"], 1);
        assert_eq!(
            shell.ask(&format!("rollback {id} --yes"))["status"],
            "success"
        );
        assert_eq!(
            (&shell.work()["state"], shell.versions()),
            (&json!("ready"), jq("1.0-1"))
        );
    }
}

#[test]
fn a_checkpoint_brings_back_a_root_that_the_runtime_has_lost() {
    let shell = Shell::with_old_jq();
    let plan = shell.ask("update --env work --dry-run");
    let plan = plan["payload"]["plan"]["id"].as_str().unwrap().to_owned();
    *shell.world().accident.write().unwrap() = Some(Accident::Killed);
    let line = format!("update --env work --plan {plan}");
    assert!(panic::catch_unwind(panic::AssertUnwindSafe(|| shell.ask(&line))).is_err());
    let id = shell.ask("history")["payload"]["operations"][1]["operationId"].clone();
    let id = id.as_str().unwrap();
    let root = shell.root("work");
    shell.runtime.held().containers.remove(&root);

    // Nobody can look any more, so there is nothing to wait for.
    let back = shell.ask(&format!("rollback {id} --yes"));
    assert_eq!(back["status"], "success", "{back:#}");
    assert_eq!(shell.versions(), jq("1.0-1"));
    // And the operation does not stand in the way of others for ever.
    let settled = shell.ask("reconcile");
    let outcome = &settled["payload"]["operations"][0]["outcome"];
    assert_eq!(outcome["state"], "needs-repair", "{settled:#}");
    assert_eq!(shell.work()["state"], "ready");
    shell.change("update --env work");
}

#[test]
fn a_rollback_that_does_not_end_leaves_the_current_root() {
    for step in ["create", "start", "run", "stop"] {
        let shell = Shell::with_old_jq();
        let id = operation(&shell.change("update --env work"));
        let before = shell.work();
        shell.dies(step, &format!("rollback {id} --yes"));
        let now = shell.work();
        assert_eq!(
            (&now["state"], &now["current"]),
            (&json!("ready"), &json!(1))
        );
        assert_eq!(shell.versions(), jq(VERSION), "{step}");
        // The next command removes what there is of it.
        assert_eq!(shell.ask("env rebuild play")["status"], "success");
        let roots = shell.work()["generations"].clone();
        assert_eq!(
            (&roots[0], &roots[1]["state"]),
            (&before["generations"][0], &json!("failed"))
        );
        let unfinished = roots[1]["root"].as_str().unwrap();
        assert!(!shell.runtime.held().containers.contains_key(unfinished));
        assert_eq!(shell.runtime.held().volumes.len(), 2, "no data is lost");
        assert_eq!(
            shell.ask(&format!("rollback {id} --yes"))["status"],
            "success"
        );
    }
}

#[test]
fn a_rollback_is_refused_before_anything_is_built() {
    let shell = Shell::with_old_jq();
    let installed = shell.ask("history")["payload"]["operations"][0].clone();
    assert_eq!(installed["recovery"]["reason"], "only-before-updates");
    let installed = installed["operationId"].as_str().unwrap();
    let id = operation(&shell.change("update --env work"));
    let before = shell.work();
    let refused = |line: &str, expected: &str| {
        let result = shell.ask(line);
        assert_eq!(code(&result), expected, "{line}: {result:#}");
        assert_eq!(shell.work(), before, "{line}");
    };
    refused("rollback nothing --yes", "unknown-operation");
    refused(&format!("rollback {installed} --yes"), "no-checkpoint");
    refused(
        &format!("rollback {id} --generation 2 --yes"),
        "stale-generation",
    );

    // Something else is stored under the same name now.
    let kept = shell.runtime.held().images.clone();
    shell.runtime.held().images.clear();
    refused(&format!("rollback {id}"), "checkpoint-missing");
    refused(&format!("rollback {id} --yes"), "checkpoint-missing");
    shell.runtime.held().images.clone_from(&kept);

    let policy = "schema = 1\n[policy]\nallowed_sources = [\"arch\"]\n";
    fs::write(shell.path("system.toml"), policy).unwrap();
    refused(&format!("rollback {id} --yes"), "source-refused");
    fs::remove_file(shell.path("system.toml")).unwrap();

    // What comes back has to have the packages of the record.
    for (_, _, packages) in shell.runtime.held().images.values_mut() {
        packages.pop();
    }
    let changed = shell.ask(&format!("rollback {id} --yes"));
    assert_eq!(code(&changed), "guest-mismatch", "{changed:#}");
    let now = shell.work();
    assert_eq!(
        (&now["state"], &now["current"]),
        (&json!("ready"), &json!(1))
    );
    let failed = now["generations"][1]["root"].as_str().unwrap();
    assert!(!shell.runtime.held().containers.contains_key(failed));
}

#[test]
fn a_rollback_names_every_operation_whose_effect_is_lost() {
    let shell = Shell::with_world();
    let own = shell.ask("env checkpoint work");
    let own = own["payload"]["checkpoint"].as_str().unwrap().to_owned();
    let installed = operation(&shell.change("install jq --env work"));
    shell.offer(VERSION);
    let updated = operation(&shell.change("update --env work"));
    let lost = |reference: &str| -> Vec<String> {
        let shown = shell.ask(&format!("rollback {reference}"));
        let lost = shown["payload"]["lost"].as_array().unwrap().iter();
        lost.map(|one| one["operationId"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(lost(&updated), [&*updated]);
    assert_eq!(lost(&own), [installed.clone(), updated.clone()]);
    shell.ask(&format!("rollback {updated} --yes"));
    // The new root has the installation from its checkpoint, and the update no more.
    assert_eq!(lost(&own), [&*installed]);
    let again = operation(&shell.change("update --env work"));
    assert_eq!(lost(&updated), [&*again]);
    assert_eq!(lost(&own), [installed, again]);
}

#[test]
fn exports_and_requests_are_compared_with_the_restored_root() {
    let shell = Shell::with_world();
    let own = shell.ask("env checkpoint work");
    let own = own["payload"]["checkpoint"].as_str().unwrap().to_owned();
    shell.change("install jq --env work --export");
    let (end, _, stderr) = shell.start(&["launch", "jq-ubuntu-24.04"], false);
    assert_eq!(end, End::Program(7), "{stderr}");
    let back = shell.ask(&format!("rollback {own} --yes"));
    assert_eq!(back["status"], "success");
    assert_eq!(
        shell.installed("work"),
        ["dpkg"],
        "nothing is installed by itself"
    );
    // Its program is gone, and no other one is started instead.
    let (end, _, stderr) = shell.start(&["launch", "jq-ubuntu-24.04"], false);
    assert_eq!(end, End::Program(125), "{stderr}");
    let listed = shell.ask("list --env work");
    let request = &listed["payload"]["intents"][0];
    assert!(request["missingSince"].is_string(), "{listed:#}");
}
