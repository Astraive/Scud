//! The history of each operation, and requests that come a second time.

use std::path::PathBuf;

use scud_store::StoreError;

use super::*;

impl Shell {
    fn requested(&self, request: &str, line: &str) -> Value {
        let shown = self.json(&format!("{line} --dry-run"));
        let plan = shown["payload"]["plan"]["id"].as_str().unwrap().to_owned();
        self.json(&format!("{line} --plan {plan} --request {request}"))
    }

    fn record(&self, operation: &Value) -> PathBuf {
        let id = operation["operationId"].as_str().unwrap();
        self.settings(&format!("operations/{id}.json"))
    }
}

fn states(receipt: &Value) -> Vec<&str> {
    let events = receipt["events"].as_array().unwrap().iter();
    events
        .map(|event| event["state"].as_str().unwrap())
        .collect()
}

#[test]
fn a_repeated_request_is_answered_and_not_carried_out() {
    let shell = shell(|_| {});
    let plan = shell.plan_id();
    let line = format!("install jq --plan {plan} --request once");
    // By the second time, the plan would be another one.
    let results = [(); 3].map(|()| shell.json(&line));
    let first = &results[0]["payload"]["receipt"];
    assert_eq!(results[0]["status"], "success");
    assert_eq!(
        states(first),
        ["planned", "verified", "applied", "reconciled", "finalized"]
    );
    for again in &results[1..] {
        assert_eq!(again["status"], "unchanged");
        assert_eq!(again["payload"]["receipt"], *first);
    }
    assert_eq!((shell.applied(), shell.history().len()), (1, 1));

    // The same ID for something else is refused, and so is the same thing in a newer generation.
    for line in [
        "remove jq",
        "install oniguruma",
        "update",
        "install jq --for profile:web",
    ] {
        let other = shell.json(&format!("{line} --request once"));
        assert_eq!(code(&other), "request-already-used", "{line}");
    }
    let newer = shell.with(|e| e["generation"] = json!(2));
    assert_eq!(code(&newer.json(&line)), "request-already-used");
    assert_eq!((newer.applied(), newer.history().len()), (0, 1));
}

#[test]
fn a_request_whose_end_nobody_saw_is_never_carried_out_again() {
    let shell = interrupted(json!({ "kind": "ended" }));
    let open = shell.history().remove(0);
    let request = open["events"][0]["requestId"].as_str().unwrap().to_owned();
    let line = format!("install jq --request {request}");
    let unknown = shell.json(&line);
    assert_eq!(code(&unknown), "operation-unresolved");
    shell.json("reconcile");
    let known = shell.json(&line);
    assert_eq!(known["status"], "unchanged");
    let receipt = &known["payload"]["receipt"];
    assert_eq!(receipt["operationId"], open["operationId"]);
    // Nobody saw the report of the package manager, so there is none in the history.
    assert_eq!(
        states(receipt),
        ["planned", "verified", "reconciled", "finalized"]
    );
    assert_eq!(shell.applied(), 0);
}

#[test]
fn an_event_that_belongs_to_something_else_is_no_history() {
    let shell = shell(|_| {});
    let receipt = shell.requested("once", "install jq")["payload"]["receipt"].clone();
    let record = shell.record(&receipt);
    let good: Value = serde_json::from_slice(&fs::read(&record).unwrap()).unwrap();
    type Change<'a> = &'a dyn Fn(&mut Vec<Value>);
    let changes: [(Change, &str); 9] = [
        (&|events| events[2]["generation"] = json!(2), "generation"),
        (
            &|events| events[2]["environmentId"] = json!("work"),
            "environment",
        ),
        (&|events| events[2]["requestId"] = json!("twice"), "request"),
        (
            &|events| events[2]["transactionId"] = json!("other"),
            "transaction",
        ),
        (
            &|events| {
                let plan = events[2]["plan"].as_str().unwrap().replace("1-4", "1-5");
                events[2]["plan"] = json!(plan);
            },
            "another plan",
        ),
        // A gap, another order, a state twice and an end that is not there.
        (&|events| drop(events.remove(1)), "event 3 is at place 2"),
        (
            &|events| {
                events[1]["state"] = json!("reconciled");
                events[2]["state"] = json!("verified");
            },
            "cannot be reconciled after it was planned",
        ),
        (
            &|events| events[3]["state"] = json!("applied"),
            "cannot be applied after it was applied",
        ),
        (&|events| drop(events.pop()), "does not fit"),
    ];
    for (change, reason) in changes {
        let mut bad = good.clone();
        change(bad["receipt"]["events"].as_array_mut().unwrap());
        fs::write(&record, bad.to_string()).unwrap();
        // Nobody knows what happened, so nothing else is started either.
        for line in ["history", "remove jq --request new", "reconcile"] {
            let refused = shell.json(line);
            assert_eq!(code(&refused), "journal-unusable", "{line}");
            let message = refused["diagnostics"][0]["message"].as_str().unwrap();
            assert!(message.contains(reason), "{reason}: {message}");
        }
    }
    fs::write(&record, good.to_string()).unwrap();
    assert_eq!(shell.history(), [receipt]);
    assert_eq!(shell.applied(), 1);
}

#[test]
fn what_was_recorded_stays_and_older_records_get_no_history() {
    let shell = shell(|_| {});
    let receipt = shell.install()["payload"]["receipt"].clone();
    let journal = Journal::new(shell.settings("operations"), "test");
    let writer = journal.lock(Instant::now()).unwrap();
    let mut entry = journal.entries().unwrap().remove(0);
    let id = entry.receipt.operation_id.clone().unwrap();
    entry.receipt.events.truncate(2);
    entry.receipt.outcome = None;
    let shorter = writer.write(&id, &entry);
    assert!(matches!(shorter, Err(StoreError::Invalid { .. })));
    drop(writer);
    assert_eq!(shell.history(), std::slice::from_ref(&receipt));

    // The first format had no events. Its open end is found, and no past is made up for it.
    let record = shell.record(&receipt);
    let mut old: Value = serde_json::from_slice(&fs::read(&record).unwrap()).unwrap();
    assert_eq!(old["format"], 2);
    old["format"] = json!(1);
    old["receipt"].as_object_mut().unwrap().remove("events");
    old["receipt"]["outcome"] = Value::Null;
    fs::write(&record, old.to_string()).unwrap();
    let shell = shell.with(|e| e["installed"] = e["installedAfter"].clone());
    assert_eq!(shell.json("reconcile")["status"], "success");
    let found = shell.history().remove(0);
    assert_eq!(found["outcome"], receipt["outcome"]);
    assert_eq!(found["events"], json!([]));
    let written: Value = serde_json::from_slice(&fs::read(&record).unwrap()).unwrap();
    assert_eq!(written["format"], 1);
}
