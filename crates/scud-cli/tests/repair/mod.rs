//! The way of a repair from an operation that did not end as planned to an environment that can be
//! used again. The package manager is a stand-in and the records are real. What the real ones can
//! finish is tested in `tests/arch-root` and `tests/foreign-root`.

use crate::exports::{code, world::Accident};

use super::*;

impl Shell {
    /// An environment called `work` whose update to 2.0-1 was cut off.
    fn with_half_an_update(accident: Accident) -> Self {
        let shell = Self::with_world();
        shell.change("install jq --env work");
        "2.0-1".clone_into(&mut shell.world().version.write().unwrap());
        shell.interrupted("update --env work", accident);
        shell
    }

    fn interrupted(&self, line: &str, accident: Accident) {
        let shown = self.ask(&format!("{line} --dry-run"));
        let plan = shown["payload"]["plan"]["id"].as_str().unwrap();
        *self.world().accident.write().unwrap() = Some(accident);
        let line = format!("{line} --plan {plan}");
        let run = panic::AssertUnwindSafe(|| self.ask(&line));
        assert_eq!(
            panic::catch_unwind(run).is_err(),
            accident == Accident::Halfway
        );
    }

    fn state_of_work(&self) -> String {
        let state = &self.json("inspect work")["payload"]["environment"]["state"];
        state.as_str().unwrap().to_owned()
    }
}

#[test]
fn a_repair_names_the_operation_that_it_finishes() {
    let shell = Shell::with_half_an_update(Accident::Halfway);
    let interrupted = shell.operations()[1]["operationId"].clone();
    // How it ended has to be known first.
    let early = shell.ask("repair --env work");
    assert_eq!(code(&early), "operation-unresolved", "{early:#}");
    assert_eq!(code(&shell.ask("reconcile")), "needs-repair");
    let left = shell.operations()[1].clone();
    assert_eq!(left["outcome"]["state"], "needs-repair");

    let state = shell.state_of_work();
    let shown = shell.ask("repair --env work --dry-run");
    assert_eq!(
        shown["payload"]["repairs"],
        json!([interrupted]),
        "{shown:#}"
    );
    assert_eq!(shown["payload"]["plan"]["change"], "repair");
    assert_eq!(shell.state_of_work(), state, "a preview changes nothing");
    let text = shell.text("repair --env work");
    let id = interrupted.as_str().unwrap();
    assert!(text.contains(&format!("finishes operation {id}")), "{text}");
    assert!(
        text.contains("To apply exactly this plan: scud repair --env"),
        "{text}"
    );

    let done = shell.change("repair --env work");
    let receipt = &done["payload"]["receipt"];
    assert_eq!(receipt["repairs"], json!([interrupted]));
    assert_eq!(receipt["outcome"]["state"], "succeeded");
    assert_eq!(shell.state_of_work(), "ready");
    let history = shell.operations();
    assert_eq!(
        (history.len(), &history[1]),
        (3, &left),
        "the old record is as it was"
    );
    // Nothing is left to repair, neither now nor for the next look.
    let again = shell.ask("repair --env work");
    assert_eq!(again["status"], "unchanged", "{again:#}");
    assert!(again["payload"]["receipt"].get("repairs").is_none());
    assert_eq!(shell.ask("reconcile")["status"], "unchanged");
}

#[test]
fn a_repair_that_was_interrupted_can_be_repaired() {
    let shell = Shell::with_half_an_update(Accident::Failed);
    shell.interrupted("repair --env work", Accident::Failed);
    shell.interrupted("repair --env work", Accident::Halfway);
    shell.ask("reconcile");
    let open: Vec<_> = shell.operations()[1..]
        .iter()
        .map(|one| one["operationId"].clone())
        .collect();
    assert_eq!(open.len(), 3);
    let done = shell.change("repair --env work");
    assert_eq!(done["payload"]["receipt"]["repairs"], json!(open));
    assert_eq!(shell.state_of_work(), "ready");
    assert_eq!(shell.ask("repair --env work")["status"], "unchanged");
}

#[test]
fn an_operation_that_a_repair_does_not_finish_stays_open() {
    let shell = Shell::with_half_an_update(Accident::Failed);
    shell.interrupted("repair --env work", Accident::Failed);
    let ids: Vec<_> = shell.operations()[1..]
        .iter()
        .map(|one| one["operationId"].as_str().unwrap().to_owned())
        .collect();
    let [first, second] = &ids[..] else {
        panic!("{ids:?}")
    };
    let whole = shell.ask("repair --env work --dry-run");
    *shell.world().leaves_open.write().unwrap() = vec![second.clone()];
    let shown = shell.ask("repair --env work --dry-run");
    let plan = &shown["payload"]["plan"];
    assert_eq!(shown["payload"]["repairs"], json!([first]), "{shown:#}");
    assert_eq!(plan["leftOpen"], json!([second]));
    // Whoever approves the one has not approved the other.
    assert_ne!(plan["id"], whole["payload"]["plan"]["id"]);
    let text = shell.text("repair --env work");
    assert!(
        text.contains(&format!("finishes operation {first}"))
            && !text.contains(&format!("finishes operation {second}")),
        "{text}"
    );
    let done = shell.change("repair --env work");
    assert_eq!(done["payload"]["receipt"]["repairs"], json!([first]));

    // The next repair is about the other one.
    shell.world().leaves_open.write().unwrap().clear();
    let shown = shell.ask("repair --env work --dry-run");
    assert_eq!(shown["payload"]["repairs"], json!([second]), "{shown:#}");
}

#[test]
fn a_new_root_has_nothing_to_repair_of_the_old_one() {
    let shell = Shell::with_half_an_update(Accident::Failed);
    assert_eq!(shell.ask("env rebuild work")["status"], "success");
    let nothing = shell.ask("repair --env work");
    assert_eq!(nothing["status"], "unchanged", "{nothing:#}");
    // And neither does another environment.
    assert_eq!(shell.ask("repair --env play")["status"], "unchanged");
}

#[test]
fn a_record_that_cannot_be_finished_stays_open() {
    let shell = Shell::with_world();
    let operations = shell.path("user-operations");
    *shell.world().full.write().unwrap() = Some(operations.clone());
    let done = shell.decide("install jq --env work");
    let codes: Vec<_> = done["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .map(|one| &one["code"])
        .collect();
    assert_eq!(
        codes,
        ["operation-unresolved", "journal-unusable"],
        "{done:#}"
    );
    assert_eq!(done["payload"]["receipt"]["outcome"], json!(null));
    assert_eq!(
        code(&shell.decide("remove jq --env work")),
        "operation-unresolved"
    );
    for entry in fs::read_dir(&operations).unwrap().flatten() {
        if entry.path().is_dir() {
            fs::remove_dir(entry.path()).unwrap();
        }
    }
    let settled = shell.ask("reconcile");
    let outcome = &settled["payload"]["operations"][0]["outcome"];
    assert_eq!(
        outcome["changes"].as_array().unwrap().len(),
        2,
        "{settled:#}"
    );
    assert_ne!(outcome["state"], "not-applied");
}
