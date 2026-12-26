//! `scud install` and `scud remove` over the synthetic adapter: what is dispatched, what is
//! recorded and what the user learns. The real pacman is in `tests/arch-root`.

mod history;

use std::{
    cell::RefCell,
    fs, thread,
    time::{Duration, Instant},
};

use scud_adapter_synthetic::SyntheticBackend;
use scud_core::{Capability, Plan, Status};
use scud_store::Journal;
use serde_json::{Value, json};

use super::{Shell, recorded};

const REVIEWED: [Capability; 2] = [Capability::Info, Capability::Prepare];

/// A shell whose environment differs from the fixture by `change`.
fn shell(change: impl FnOnce(&mut Value)) -> Shell {
    Shell {
        backend: backend(change),
        ..Shell::new()
    }
}

fn backend(change: impl FnOnce(&mut Value)) -> SyntheticBackend {
    let mut fixture: Value = serde_json::from_str(include_str!("../fixtures/change.json")).unwrap();
    change(&mut fixture["environments"][0]);
    SyntheticBackend::from_json(&fixture.to_string()).unwrap()
}

impl Shell {
    fn plan_id(&self) -> String {
        let preview = self.json("install jq --dry-run");
        assert_eq!(preview["status"], "success", "{preview}");
        preview["payload"]["plan"]["id"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    /// Previews the plan and applies it by its ID.
    fn install(&self) -> Value {
        self.json(&format!("install jq --wait 0 --plan {}", self.plan_id()))
    }

    fn dispatched(&self) -> Vec<Capability> {
        let calls = self.backend.calls();
        calls.iter().map(|call| call.operation).collect()
    }

    fn applied(&self) -> usize {
        let all = self.dispatched();
        all.iter()
            .filter(|call| **call == Capability::Apply)
            .count()
    }

    /// The same directories and user with another system state.
    fn with(self, change: impl FnOnce(&mut Value)) -> Self {
        Self {
            backend: backend(change),
            ..self
        }
    }

    fn history(&self) -> Vec<Value> {
        let history = self.json("history");
        history["payload"]["operations"].as_array().unwrap().clone()
    }
}

fn code(result: &Value) -> &str {
    result["diagnostics"][0]["code"]
        .as_str()
        .unwrap_or_default()
}

#[test]
fn a_preview_shows_every_effect_and_dispatches_no_change() {
    let shell = shell(|_| {});
    let preview = shell.json("install jq");
    assert_eq!(preview, recorded("install-preview.json"));
    assert_eq!(shell.dispatched(), REVIEWED);
    // A second preview from the same state is the same plan.
    assert_eq!(shell.json("install jq --dry-run"), preview);
    assert!(!shell.settings("operations").exists());

    let id = preview["payload"]["plan"]["id"].as_str().unwrap();
    let plain = shell.run("install jq").stdout;
    for line in [
        "install jq in native, planned by synthetic:",
        "  install arch:extra/oniguruma 6.9.10-1 x86_64, dependency",
        "  install arch:extra/jq 1.8.1-1 x86_64, requested",
        "  remove old-jq 1.6-1 x86_64, replaced by jq",
        "Signatures: extra needs one by a trusted key for every package",
        "Download: 1000 bytes, oniguruma already in the cache",
        "Installed size: +1.20 MiB, rounded",
        "Services that start or restart: unknown",
        "Restart needed: unknown",
        "Permission: applying it needs root",
        "Preview only. Nothing was changed.",
        &format!("To apply exactly this plan: scud install 'jq' --plan {id}"),
    ] {
        assert!(plain.lines().any(|found| found == line), "{line}\n{plain}");
    }
}

#[test]
fn an_unknown_effect_differs_from_none() {
    let shown = |restart: Value, services: Value| {
        let shell = shell(|environment| {
            environment["proposal"]["impact"]["restartRequired"] = restart;
            environment["proposal"]["impact"]["services"] = services;
        });
        let plain = shell.run("install jq").stdout;
        let line = |label: &str| {
            let line = plain.lines().find(|line| line.starts_with(label)).unwrap();
            line.rsplit(": ").next().unwrap().to_owned()
        };
        (line("Restart needed"), line("Services"))
    };
    let expect = |restart: &str, services: &str| (restart.to_owned(), services.to_owned());
    assert_eq!(
        shown(json!(null), json!(null)),
        expect("unknown", "unknown")
    );
    assert_eq!(shown(json!(false), json!([])), expect("no", "none"));
    assert_eq!(shown(json!(true), json!(["sshd"])), expect("yes", "sshd"));
}

#[test]
fn an_approved_plan_is_applied_once_and_its_result_is_observed() {
    let shell = shell(|_| {});
    let mut result = shell.install();
    assert_eq!(result["status"], "success", "{result}");
    let receipt = result["payload"]["receipt"].clone();
    // Two things are never the same again.
    for event in result["payload"]["receipt"]["events"]
        .as_array_mut()
        .unwrap()
    {
        event["requestId"] = json!("random");
        if event["authority"]["kind"] == "scud" {
            event["authority"]["revision"] = json!("0.0.0");
        }
    }
    assert_eq!(result, recorded("install-receipt.json"));
    assert_eq!(
        shell.dispatched(),
        [
            Capability::Info,
            Capability::Prepare,
            Capability::Info,
            Capability::Prepare,
            Capability::Verify,
            Capability::Info,
            Capability::Prepare,
            Capability::Inventory,
            Capability::Apply,
            Capability::Inventory,
        ]
    );
    assert_eq!(shell.history(), std::slice::from_ref(&receipt));
    let id = result["payload"]["receipt"]["operationId"]
        .as_str()
        .unwrap();
    let one = shell.json(&format!("history {id}"));
    assert_eq!(one["payload"]["operations"].as_array().unwrap().len(), 1);
    assert_eq!(code(&shell.json("history absent")), "unknown-operation");
    // There is no way back from it, and a refusal is all that happens.
    let back = shell.json(&format!("rollback {id} --yes"));
    assert_eq!(code(&back), "rollback-of-host", "{back}");
    let answers = back["diagnostics"][0]["message"].as_str().unwrap();
    assert!(answers.contains("administrator"), "{answers}");
    assert_eq!(shell.history(), std::slice::from_ref(&receipt));
    let shown = shell.run(&format!("history {id}")).stdout;
    assert!(
        shown.contains("no way back: Scud takes no checkpoint of the host"),
        "{shown}"
    );
}

#[test]
fn a_plan_is_refused_once_any_input_changed() {
    type Edit = fn(&mut Value);
    let changes: [(Edit, &str); 6] = [
        (
            |e| e["proposal"]["inputs"]["authority"]["synthetic"] = json!("2"),
            "the package manager or its configuration changed",
        ),
        (
            |e| e["installed"][0]["versionRaw"] = json!("2.43-1"),
            "the installed packages changed",
        ),
        (
            // Only the reason of a package that the plan does not even name.
            |e| e["installed"][0]["reason"] = json!("explicit"),
            "the installed packages changed",
        ),
        (
            |e| e["proposal"]["inputs"]["packageLists"]["extra"] = json!("d".repeat(64)),
            "the package lists changed",
        ),
        (
            // One file has other contents, and nothing else is different.
            |e| e["proposal"]["actions"][1]["artifact"]["sha256"] = json!("d".repeat(64)),
            "the request, target, policy or proposed changes changed",
        ),
        (
            |e| e["generation"] = json!(2),
            "the request, target, policy or proposed changes changed",
        ),
    ];
    for (change, component) in changes {
        let id = shell(|_| {}).plan_id();
        let later = shell(change);
        let result = later.json(&format!("install jq --plan {id}"));
        assert_eq!(
            (code(&result), &result["status"]),
            ("stale-plan", &json!("rejected"))
        );
        let message = result["diagnostics"][0]["message"].as_str().unwrap();
        assert!(message.contains(component), "{message}");
        // It never got further than looking, and the current plan can be approved instead.
        assert_eq!(later.dispatched(), REVIEWED);
        assert_ne!(result["payload"]["plan"]["id"], id);
        assert!(!later.settings("operations").exists());
    }
    // Consent to one package is none to another.
    let shell = shell(|_| {});
    let id = shell.plan_id();
    let other = shell.json(&format!("install arch:jq --plan {id}"));
    assert_eq!(code(&other), "stale-plan");
    assert_eq!(
        code(&shell.json("install jq --plan yes")),
        "invalid-arguments"
    );
    assert_eq!(shell.applied(), 0);
}

/// The same JSON with the keys of every object in reverse order.
fn reversed(value: &Value) -> String {
    match value {
        Value::Object(fields) => {
            let fields = fields.iter().rev();
            let fields: Vec<_> = fields
                .map(|(key, value)| format!("{}:{}", json!(key), reversed(value)))
                .collect();
            format!("{{{}}}", fields.join(","))
        }
        Value::Array(items) => {
            let items: Vec<_> = items.iter().map(reversed).collect();
            format!("[{}]", items.join(","))
        }
        other => other.to_string(),
    }
}

#[test]
fn the_order_of_keys_does_not_change_a_plan() {
    let plan = shell(|_| {}).json("install jq")["payload"]["plan"].clone();
    let text = reversed(&plan);
    assert!(text.starts_with("{\"trust\""), "{text}");
    let parsed: Plan = serde_json::from_str(&text).unwrap();
    assert_eq!(parsed.id, parsed.fingerprint());
    assert_eq!(parsed.id.to_string(), plan["id"]);

    // An ID that does not fit the contents approves nothing.
    let forged = Plan {
        package: Some("other".into()),
        ..parsed
    };
    assert_ne!(forged.id, forged.fingerprint());
}

#[test]
fn what_is_only_an_estimate_does_not_need_a_new_approval() {
    let id = shell(|_| {}).plan_id();
    // The file was downloaded in the meantime.
    let later = shell(|e| {
        e["proposal"]["impact"]["downloadBytes"] = json!(0);
        e["proposal"]["impact"]["cached"] = json!(["jq", "oniguruma"]);
    });
    assert_eq!(later.plan_id(), id);
}

#[test]
fn a_blocked_plan_cannot_be_approved() {
    let shell = shell(|e| {
        e["proposal"]["blockers"] = json!([
            { "code": "provider-choice", "message": "2 packages provide it" }
        ]);
        e["proposal"]["actions"] = json!([]);
    });
    let preview = shell.json("install jq");
    assert_eq!(
        (code(&preview), &preview["status"]),
        ("plan-blocked", &json!("rejected"))
    );
    let plan = &preview["payload"]["plan"];
    assert_eq!(plan["blockers"][0]["code"], "provider-choice");
    assert_eq!(plan["actions"], json!([]));
    let id = plan["id"].as_str().unwrap();
    assert_eq!(
        code(&shell.json(&format!("install jq --plan {id}"))),
        "plan-blocked"
    );
    let plain = shell.run("install jq").stdout;
    assert!(
        plain.contains("Blocked: 2 packages provide it\n"),
        "{plain}"
    );
    assert!(!plain.contains("--plan"), "{plain}");
    assert_eq!(shell.applied(), 0);
}

#[test]
fn a_person_approves_what_was_shown() {
    let shell = Shell {
        answer: Some(false),
        ..shell(|_| {})
    };
    let refused = shell.run("install jq");
    assert_eq!(refused.status, Status::Rejected);
    assert!(refused.stderr.contains("error[not-approved]"));
    assert!(shell.asked.borrow().contains("remove old-jq 1.6-1"));
    assert!(shell.asked.borrow().ends_with("Apply this plan? [y/N] "));
    assert_eq!(shell.dispatched(), REVIEWED);

    let shell = Shell {
        answer: Some(true),
        asked: RefCell::default(),
        ..shell
    };
    // JSON goes to a program, and nobody is asked.
    shell.json("install jq");
    shell.run("install jq --dry-run");
    assert_eq!(*shell.asked.borrow(), "");
    assert_eq!(shell.applied(), 0);

    assert_eq!(shell.run("install jq").status, Status::Success);
    let [receipt] = &shell.history()[..] else {
        panic!("one operation")
    };
    assert_eq!(receipt["approval"]["method"], "prompt");
    assert_eq!(receipt["approval"]["plan"], receipt["plan"]["id"]);
    assert_eq!(receipt["approval"]["actorUid"], 0);
}

#[test]
fn an_ordinary_user_can_preview_and_not_apply() {
    let shell = Shell {
        actor: 1000,
        answer: Some(true),
        ..shell(|_| {})
    };
    let result = shell.install();
    assert_eq!(
        (code(&result), &result["status"]),
        ("permission-denied", &json!("unauthorized"))
    );
    // Without an ID the plan is shown and nobody is asked, because nothing could follow. It was
    // not applied, so a script must not go on.
    let shown = shell.run("install jq");
    assert_eq!(shown.status, Status::Unauthorized);
    assert!(shown.stdout.contains("Preview only."), "{}", shown.stdout);
    assert_eq!(shell.run("install jq --dry-run").status, Status::Success);
    assert_eq!(*shell.asked.borrow(), "");
    assert_eq!(shell.applied(), 0);
    assert!(!shell.settings("operations").exists());
}

#[test]
fn without_a_person_or_an_id_nothing_is_approved() {
    let shell = shell(|_| {});
    let shown = shell.run("install jq");
    assert_eq!(shown.status, Status::Rejected);
    assert!(shown.stdout.contains("Preview only."), "{}", shown.stdout);
    assert!(shown.stderr.contains("error[not-approved]"));
    assert_eq!(shell.applied(), 0);
}

#[test]
fn reading_the_plan_does_not_use_up_the_waiting_time() {
    let shell = Shell {
        answer: Some(true),
        thinks_for: Duration::from_millis(1200),
        ..shell(|_| {})
    };
    let journal = Journal::new(shell.settings("operations"), "test");
    let other = journal.lock(Instant::now()).unwrap();
    // Another operation ends half a second after the answer.
    let ran = thread::scope(|scope| {
        scope.spawn(move || {
            thread::sleep(Duration::from_millis(1700));
            drop(other);
        });
        shell.run("install jq --wait 1")
    });
    assert_eq!(ran.status, Status::Success, "{}", ran.stderr);
}

#[test]
fn only_completely_verified_files_are_eligible() {
    type Edit = fn(&mut Value);
    let gaps: [Edit; 3] = [
        |e| e["evidence"] = json!([e["evidence"][1].clone()]),
        |e| e["evidence"][0]["signature"] = json!("missing"),
        |e| e["evidence"][0]["sha256"] = json!("d".repeat(64)),
    ];
    for gap in gaps {
        let shell = shell(gap);
        let result = shell.install();
        assert_eq!(result["status"], "verification-failed", "{result}");
        let message = result["diagnostics"][0]["message"].as_str().unwrap();
        assert!(message.contains("oniguruma.pkg"), "{message}");
        assert_eq!(shell.applied(), 0);
        assert_eq!(shell.history(), [Value::Null; 0]);
    }
    // A signature on the release that names the digest is as good, and has another name.
    let shell = shell(|e| {
        for index in 0..2 {
            e["evidence"][index]["signature"] = json!("trusted-release");
        }
    });
    assert_eq!(shell.install()["status"], "success");
}

#[test]
fn a_package_that_is_only_partly_installed_is_not_the_planned_one() {
    let shell = shell(|e| {
        let last = e["installedAfter"].as_array_mut().unwrap().last_mut();
        last.unwrap()["incomplete"] = json!("half-configured");
    });
    let result = shell.install();
    assert_eq!(result["status"], "partial", "{result:#}");
    let outcome = &result["payload"]["receipt"]["outcome"];
    assert_eq!(outcome["state"], "needs-repair");
    let problem = outcome["problems"][0].as_str().unwrap();
    assert!(problem.contains("only half-configured"), "{problem}");
}

#[test]
fn nothing_starts_without_a_readable_record() {
    let shell = shell(|_| {});
    // The directory cannot be made, so the intent cannot be stored.
    fs::write(shell.settings("operations"), "in the way").unwrap();
    let result = shell.install();
    assert_eq!(
        (code(&result), &result["status"]),
        ("journal-unusable", &json!("failed"))
    );
    assert_eq!(shell.applied(), 0);

    // The writer died before the record was in place: nothing had started, so it is no operation.
    fs::remove_file(shell.settings("operations")).unwrap();
    fs::create_dir(shell.settings("operations")).unwrap();
    fs::write(
        shell.settings("operations/20261222T000000Z-1.json.new"),
        "{\"format\":1,\"wri",
    )
    .unwrap();
    assert_eq!(shell.history(), [Value::Null; 0]);
    assert_eq!(shell.install()["status"], "success");

    // A record that cannot be read could be an open one.
    let broken = shell.settings("operations/20261222T000000Z-1.json");
    fs::write(&broken, "{").unwrap();
    let shell = shell.with(|_| {});
    assert_eq!(code(&shell.install()), "journal-unusable");
    assert_eq!(shell.applied(), 0);
}

#[test]
fn an_interrupted_change_stays_unresolved_until_it_is_inspected() {
    let shell = shell(|e| {
        e["apply"] = json!("pacman-interrupted");
        e["failureAfter"] = json!("busy");
    });
    let result = shell.install();
    assert_eq!(
        (code(&result), &result["status"]),
        ("operation-unresolved", &json!("failed"))
    );
    assert_eq!(result["diagnostics"][0]["retry"], "after-reconcile");
    let receipt = &result["payload"]["receipt"];
    assert_eq!(receipt["outcome"], Value::Null);
    assert_eq!(receipt["completion"]["succeeded"], false);
    assert_eq!(&shell.history()[..], std::slice::from_ref(receipt));
    assert!(shell.run("history").stdout.contains("outcome not known"));
    // While it cannot be inspected, it stays open.
    assert_eq!(code(&shell.json("reconcile")), "backend-busy");
    assert_eq!(&shell.history()[..], std::slice::from_ref(receipt));

    // Nothing else starts, although the environment answers again.
    let shell = shell.with(|_| {});
    let next = shell.install();
    assert_eq!(code(&next), "operation-unresolved");
    assert_eq!(shell.applied(), 0);

    // Only one of the two packages had arrived.
    let shell = shell.with(|e| {
        let half = e["installedAfter"].as_array().unwrap()[..2].to_vec();
        e["installed"] = json!(half);
    });
    let inspected = shell.json("reconcile");
    assert_eq!(
        (code(&inspected), &inspected["status"]),
        ("needs-repair", &json!("partial"))
    );
    let found = &inspected["payload"]["operations"][0];
    assert_eq!(found["outcome"]["state"], "needs-repair");
    assert_eq!(
        found["outcome"]["problems"],
        json!([
            "expected oniguruma 6.9.10-1 (dependency), found nothing",
            "why it stopped is unknown"
        ])
    );
    assert_eq!(shell.applied(), 0);
    assert_eq!(shell.json("reconcile")["status"], "unchanged");
    // The known state is a new start.
    assert_eq!(shell.with(|_| {}).install()["status"], "success");
}

/// What is left when Scud was killed after the native package manager had started, and what the
/// native log says about it.
fn interrupted(ending: Value) -> Shell {
    let shell = shell(|_| {});
    let result = shell.install();
    let id = &result["payload"]["receipt"]["operationId"];
    let record = shell.settings(&format!("operations/{}.json", id.as_str().unwrap()));
    let mut open: Value = serde_json::from_slice(&fs::read(&record).unwrap()).unwrap();
    open["receipt"]["completion"] = Value::Null;
    open["receipt"]["outcome"] = Value::Null;
    let events = open["receipt"]["events"].as_array_mut().unwrap();
    events.truncate(2);
    assert_eq!(events[1]["state"], "verified");
    fs::write(&record, open.to_string()).unwrap();
    shell.with(|e| {
        e["installed"] = e["installedAfter"].clone();
        e["ending"] = ending;
    })
}

#[test]
fn an_end_that_the_native_log_vouches_for_is_a_success() {
    let shell = interrupted(json!({ "kind": "ended" }));
    let inspected = shell.json("reconcile");
    assert_eq!(inspected["status"], "success", "{inspected:#}");
    let outcome = &inspected["payload"]["operations"][0]["outcome"];
    assert_eq!(outcome["state"], "succeeded");
}

#[test]
fn an_unheard_end_is_looked_up_in_the_native_log() {
    let logged = |hooks: &[&str]| json!({ "kind": "logged", "hooks": hooks });
    for (ending, expected) in [
        (
            logged(&["90-mkinitcpio-install.hook"]),
            "last hooks may not have finished: 90-mkinitcpio-install.hook",
        ),
        (logged(&[]), "last hooks may not have finished"),
        (
            json!({ "kind": "missing" }),
            "did not end properly, so scripts and hooks may not have run\nwhy it stopped is unknown",
        ),
    ] {
        let shell = interrupted(ending);
        let inspected = shell.json("reconcile");
        let found = &inspected["payload"]["operations"][0];
        // The log cannot say that everything ran, so this is never a plain success.
        assert_eq!(code(&inspected), "needs-repair");
        assert_eq!(found["outcome"]["state"], "needs-repair");
        let problems = found["outcome"]["problems"].as_array().unwrap();
        let problems: Vec<_> = problems.iter().filter_map(Value::as_str).collect();
        assert!(problems.join("\n").ends_with(expected), "{problems:?}");
        assert_eq!(found["completion"], Value::Null);
    }
}

#[test]
fn a_beginning_without_an_end_is_not_called_untouched() {
    for (ending, state, problems) in [
        ("started", "needs-repair", 5),
        ("prepared", "needs-repair", 5),
        ("missing", "not-applied", 4),
    ] {
        let shell = interrupted(json!({ "kind": ending }));
        let shell = shell.with(|e| e["ending"] = json!({ "kind": ending }));
        let inspected = shell.json("reconcile");
        let outcome = &inspected["payload"]["operations"][0]["outcome"];
        assert_eq!(outcome["state"], state, "{outcome:#}");
        assert_eq!(outcome["changes"], json!([]));
        assert_eq!(outcome["problems"].as_array().unwrap().len(), problems);
    }

    // The same when Scud itself saw the failure.
    let shell = shell(|e| {
        e["apply"] = json!("pacman-interrupted");
        e["installedAfter"] = e["installed"].clone();
        e["ending"] = json!({ "kind": "started" });
    });
    let outcome = &shell.install()["payload"]["receipt"]["outcome"];
    assert_eq!(outcome["state"], "needs-repair", "{outcome:#}");

    // And when it saw that, but the packages could be read only later, for example because of a
    // lock that was left behind.
    let shell = self::shell(|e| {
        e["apply"] = json!("pacman-interrupted");
        e["failureAfter"] = json!("busy");
    });
    assert_eq!(code(&shell.install()), "operation-unresolved");
    let shell = shell.with(|e| e["ending"] = json!({ "kind": "started" }));
    let inspected = shell.json("reconcile");
    let outcome = &inspected["payload"]["operations"][0]["outcome"];
    assert_eq!(outcome["changes"], json!([]));
    assert_eq!(outcome["state"], "needs-repair", "{outcome:#}");
}

#[test]
fn a_reported_success_without_the_planned_effects_needs_repair() {
    let shell = shell(|e| {
        e["installedAfter"].as_array_mut().unwrap().pop();
    });
    let result = shell.install();
    assert_eq!(
        (code(&result), &result["status"]),
        ("needs-repair", &json!("partial"))
    );
    let receipt = &result["payload"]["receipt"];
    assert_eq!(receipt["completion"]["succeeded"], true);
    assert_eq!(receipt["outcome"]["state"], "needs-repair");

    // An effect that nobody planned is no success either.
    let shell = self::shell(|e| e["installedAfter"][0]["versionRaw"] = json!("2.43-1"));
    let result = shell.install();
    assert_eq!(code(&result), "needs-repair");
    assert_eq!(
        result["payload"]["receipt"]["outcome"]["problems"],
        json!(["expected glibc 2.42-1 (dependency), found glibc 2.43-1 (dependency)"])
    );
}

#[test]
fn a_failure_is_told_apart_by_what_it_left() {
    // It failed and nothing is different: its own reason counts.
    let shell = shell(|e| {
        e["apply"] = json!("verification-failed");
        e["installedAfter"] = e["installed"].clone();
    });
    let result = shell.install();
    assert_eq!(result["status"], "verification-failed");
    assert_eq!(
        result["payload"]["receipt"]["outcome"]["state"],
        "not-applied"
    );

    // It reported a success and nothing is different.
    let shell = self::shell(|e| e["installedAfter"] = e["installed"].clone());
    let result = shell.install();
    assert_eq!(
        (code(&result), &result["status"]),
        ("not-applied", &json!("failed"))
    );

    // It reported a failure after every change was made.
    let shell = self::shell(|e| e["apply"] = json!("pacman-error"));
    let result = shell.install();
    assert_eq!(
        (code(&result), &result["status"]),
        ("needs-repair", &json!("partial"))
    );
}

#[test]
fn a_busy_backend_is_waited_for_and_then_reported() {
    let shell = shell(|e| {
        e["apply"] = json!("busy");
        e["installedAfter"] = e["installed"].clone();
    });
    let id = shell.plan_id();
    let started = Instant::now();
    let result = shell.json(&format!("install jq --wait 1 --plan {id}"));
    assert!(started.elapsed().as_secs() < 5);
    assert!(shell.applied() > 1, "it tried again while it waited");
    assert_eq!(
        (code(&result), &result["status"]),
        ("backend-busy", &json!("failed"))
    );
    assert_eq!(result["diagnostics"][0]["retry"], "safe");
    assert_eq!(
        result["payload"]["receipt"]["outcome"]["state"],
        "not-applied"
    );
    // After the other one has finished, the same plan is still good.
    let shell = shell.with(|_| {});
    let result = shell.json(&format!("install jq --plan {id}"));
    assert_eq!(result["status"], "success");
}

#[test]
fn a_second_operation_waits_for_the_first_one_and_no_longer() {
    let shell = shell(|_| {});
    let journal = Journal::new(shell.settings("operations"), "test");
    let first = journal.lock(Instant::now()).unwrap();
    let id = shell.plan_id();
    let line = format!("install jq --wait 0 --plan {id}");
    assert_eq!(code(&shell.json(&line)), "backend-busy");
    assert_eq!(shell.applied(), 0);
    drop(first);
    assert_eq!(shell.json(&line)["status"], "success");
}

#[test]
fn nothing_to_do_has_its_own_receipt() {
    let shell = shell(|e| {
        e["proposal"]["actions"] = json!([]);
        e["proposal"]["nothingToDo"] = json!(true);
    });
    // A preview records nothing.
    let preview = shell.json("remove jq");
    assert_eq!(preview["status"], "unchanged");
    assert_eq!(preview["payload"]["receipt"]["operationId"], Value::Null);
    assert!(!shell.settings("operations").exists());

    let id = preview["payload"]["receipt"]["plan"]["id"]
        .as_str()
        .unwrap();
    let first = shell.json(&format!("remove jq --plan {id}"));
    let second = shell.json(&format!("remove jq --plan {id}"));
    assert_eq!(first["payload"]["receipt"]["outcome"]["state"], "unchanged");
    assert_eq!(shell.history().len(), 2);
    assert_ne!(
        first["payload"]["receipt"]["operationId"],
        second["payload"]["receipt"]["operationId"]
    );
    assert_eq!(shell.applied(), 0);
}

#[test]
fn a_removal_takes_only_the_name_of_an_installed_package() {
    let shell = shell(|_| {});
    for line in ["remove extra/jq", "remove jq>=1"] {
        assert_eq!(code(&shell.json(line)), "invalid-arguments", "{line}");
    }
    assert_eq!(shell.backend.calls(), []);
}

#[test]
fn a_change_through_scud_is_not_called_external() {
    let shell = shell(|_| {});
    shell.json("list");
    shell.install();
    let changes = shell.json("list")["payload"]["changes"].clone();
    let causes: Vec<_> = changes
        .as_array()
        .unwrap()
        .iter()
        .map(|change| change["cause"].as_str().unwrap())
        .collect();
    assert_eq!(causes, ["operation"; 3], "{changes}");
    assert!(
        shell
            .run("list")
            .stdout
            .contains("  by Scud, added jq x86_64: absent -> 1.8.1-1")
    );
}

#[test]
fn an_update_is_planned_approved_and_applied_like_any_change() {
    let updated = |e: &mut Value| {
        e["proposal"]["synchronizes"] = json!(true);
        e["proposal"]["remarks"] = json!(["linux: ignoring package upgrade (1 => 2)"]);
        e["proposal"]["actions"][1]["cause"] = json!({ "kind": "update" });
        e["newConfiguration"] = json!(["/etc/jq.conf.pacnew"]);
    };
    let shell = shell(updated);
    let shown = shell.run("update --dry-run").stdout;
    for line in [
        "update in native, planned by synthetic:",
        "  install arch:extra/jq 1.8.1-1 x86_64, update",
        "  replace the native package lists: extra",
        "synthetic: linux: ignoring package upgrade (1 => 2)",
    ] {
        assert!(shown.lines().any(|found| found == line), "{line}\n{shown}");
    }
    let plan = shell.json("update")["payload"]["plan"].clone();
    assert_eq!(plan["package"], Value::Null);
    let command = format!("scud update --plan {}", plan["id"].as_str().unwrap());
    assert!(shown.contains(&command), "{shown}");
    // No package was looked up, and the ID belongs to this change alone.
    assert_eq!(shell.dispatched(), [Capability::Prepare; 2]);
    let line = format!("install jq --plan {}", plan["id"].as_str().unwrap());
    assert_eq!(code(&shell.json(&line)), "stale-plan");

    let result = shell.json(&command["scud ".len()..]);
    assert_eq!(result["status"], "success", "{result}");
    // A decision that is still open belongs to the result and to the record.
    assert_eq!(code(&result), "configuration-pending");
    assert_eq!(result["diagnostics"][0]["severity"], "warning");
    let history = shell.run("history").stdout;
    assert!(history.contains("update in native: succeeded"), "{history}");
    assert!(
        history.contains("compare and merge: /etc/jq.conf.pacnew"),
        "{history}"
    );
}

#[test]
fn an_update_that_did_not_happen_says_that_the_lists_may_be_new() {
    let shell = shell(|e| {
        e["proposal"]["synchronizes"] = json!(true);
        e["apply"] = json!("busy");
        e["installedAfter"] = e["installed"].clone();
    });
    let plan = shell.json("update")["payload"]["plan"]["id"].clone();
    let result = shell.json(&format!(
        "update --wait 0 --plan {}",
        plan.as_str().unwrap()
    ));
    let outcome = &result["payload"]["receipt"]["outcome"];
    assert_eq!(outcome["state"], "not-applied");
    let problem = outcome["problems"][0].as_str().unwrap();
    assert!(
        problem.contains("lists may be the new ones already"),
        "{problem}"
    );
}

#[test]
fn an_update_is_never_a_part_of_one() {
    let shell = shell(|_| {});
    assert_eq!(code(&shell.json("update jq")), "invalid-arguments");
    // Without one of its sources the environment cannot be updated completely.
    fs::write(
        shell.settings("system.toml"),
        "schema = 1\n[policy]\nallowed_sources = []\n",
    )
    .unwrap();
    for line in ["update", "sources refresh"] {
        assert_eq!(code(&shell.json(line)), "source-refused", "{line}");
    }
    assert_eq!(shell.dispatched(), []);
}

#[test]
fn fetching_lists_is_no_change_and_waits_for_one() {
    let lists = |e: &mut Value| {
        e["capabilities"] = json!(["refresh"]);
        e["indexes"] = json!([
            { "sourceId": "arch", "repository": "extra", "publishedAt": "2026-12-20T00:00:00Z" }
        ]);
    };
    let shell = shell(lists);
    let result = shell.json("sources refresh");
    assert_eq!(result["operation"], "refresh");
    assert_eq!(
        result["payload"]["indexes"][0]["publishedAt"],
        "2026-12-20T00:00:00Z"
    );
    assert_eq!(
        shell.run("sources refresh").stdout,
        "Fetched package lists in native: extra of 2026-12-20T00:00:00Z. The native ones were not \
         changed.\n"
    );
    assert_eq!(shell.dispatched(), [Capability::Refresh; 2]);
    assert_eq!(shell.history(), [Value::Null; 0]);

    // The lists that a running change uses stay as they are.
    let journal = Journal::new(shell.settings("operations"), "test");
    let running = journal.lock(Instant::now()).unwrap();
    assert_eq!(code(&shell.json("sources refresh")), "backend-busy");
    drop(running);
    let shell = Shell {
        actor: 1000,
        ..self::shell(lists)
    };
    assert_eq!(code(&shell.json("sources refresh")), "permission-denied");
    assert_eq!(shell.dispatched(), []);
}
