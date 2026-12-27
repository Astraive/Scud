//! A command for a package of a configured source that comes a second time with the same request.

use super::{exports::world::Accident, *};

impl Shell {
    /// Previews the installation and carries it out as a request.
    fn requested(&self, request: &str) -> (String, Value) {
        let shown = self.ask(&format!("{LINE} --dry-run"));
        let plan = shown["payload"]["plan"]["id"].as_str().unwrap();
        let line = format!("{LINE} --plan {plan} --request {request}");
        let done = panic::catch_unwind(panic::AssertUnwindSafe(|| self.ask(&line)));
        (line, done.unwrap_or_default())
    }

    pub fn operations(&self) -> Vec<Value> {
        let shown = self.ask("history");
        shown["payload"]["operations"].as_array().unwrap().clone()
    }

    fn fetch(&self) {
        let fetched = self.ask(&format!("sources refresh --source {ID}"));
        assert_eq!(fetched["status"], "success", "{fetched:#}");
    }

    fn applied(&self) -> usize {
        self.world().applied.load(Relaxed)
    }
}

#[test]
fn after_an_interruption_a_repeated_request_says_that_nobody_knows() {
    let shell = Shell::with_source(&["work"]);
    *shell.world().accident.write().unwrap() = Some(Accident::Killed);
    let (line, killed) = shell.requested("r");
    assert_eq!(killed, Value::Null);
    for line in [
        line.clone(),
        format!("{line} --env work"),
        format!("{LINE} --request r"),
        format!("{LINE} --request r --dry-run"),
    ] {
        let again = shell.ask(&line);
        assert_eq!(code(&again), "operation-unresolved", "{line}: {again:#}");
    }
    // Without the request it is a new question, and says why the environment does not fit.
    let new = shell.ask(LINE);
    assert_eq!(code(&new), "environment-required");
    let message = new["diagnostics"][0]["message"].as_str().unwrap();
    assert!(message.contains("`work`: it needs repair"), "{message}");
    assert_eq!((shell.applied(), shell.operations().len()), (1, 1));
}

#[test]
fn an_operation_that_needs_repair_is_the_answer_to_its_request() {
    let shell = Shell::with_source(&["work"]);
    *shell.world().accident.write().unwrap() = Some(Accident::Failed);
    let (line, first) = shell.requested("r");
    assert_eq!(code(&first), "needs-repair", "{first:#}");
    let again = shell.ask(&line);
    assert_eq!(code(&again), "needs-repair", "{again:#}");
    assert_eq!(again["payload"]["receipt"], first["payload"]["receipt"]);

    // Nothing that a repetition says can lead to a second installation. Only naming another
    // environment does.
    let new = shell.ask(&format!("{LINE} --dry-run"));
    let proposal = &new["payload"]["pending"]["proposal"]["id"];
    let accepted = format!(
        "{LINE} --new-env {} --request r",
        proposal.as_str().unwrap()
    );
    assert_eq!(code(&shell.ask(&accepted)), "needs-repair");
    assert_eq!((shell.applied(), shell.operations().len()), (1, 1));
    assert_eq!(shell.registry().read().unwrap().views().len(), 1);
    shell.create("other");
    let plan = shell.ask(&format!("{LINE} --env other --dry-run --request r"));
    let plan = plan["payload"]["plan"]["id"].as_str().unwrap();
    let other = shell.ask(&format!("{LINE} --env other --plan {plan} --request r"));
    assert_eq!(other["status"], "success", "{other:#}");
    // The first command is still about the first environment.
    assert_eq!(code(&shell.ask(&line)), "needs-repair");
    let named = shell.ask(&format!("{LINE} --env other --request r"));
    assert_eq!(named["status"], "unchanged");
    // A new root is not the one that the request was about.
    assert_eq!(shell.json("rebuild work")["status"], "success");
    assert_eq!(code(&shell.ask(&line)), "request-already-used");
    let id = shell.environment("work");
    shell.json("remove work --yes");
    for line in [
        line.clone(),
        format!("{LINE} --env {id} --request r"),
        format!("{LINE} --env work --request r"),
        "remove jq --env work --request r".to_owned(),
    ] {
        let gone = shell.ask(&line);
        assert_eq!(code(&gone), "request-already-used", "{line}: {gone:#}");
        let message = gone["diagnostics"][0]["message"].as_str().unwrap();
        assert!(message.contains("was removed"), "{message}");
        assert!(message.ends_with("use a new request ID"), "{message}");
    }
    // Only the name of its own environment, and a new one with that name is another one.
    let unknown = shell.ask(&format!("{LINE} --env never --request r"));
    assert_eq!(code(&unknown), "target-not-configured");
    let without = shell.ask(&format!("{LINE} --env work --request new"));
    assert_eq!(code(&without), "target-not-configured");
    shell.create("work");
    let new = shell.ask(&format!("{LINE} --env work --dry-run --request r"));
    assert_eq!(new["status"], "success", "{new:#}");
    assert_eq!((shell.applied(), shell.operations().len()), (2, 2));
}

#[test]
fn newer_lists_do_not_make_a_repeated_request_another_one() {
    let shell = Shell::with_source(&["work"]);
    let (line, first) = shell.requested("r");
    assert_eq!(first["status"], "success", "{first:#}");
    shell.list_version("2.0-1");
    shell.fetch();
    let info = shell.ask(&format!("info {ID}:jq"));
    let found = &info["payload"]["package"]["versionRaw"];
    assert_eq!(found, "2.0-1", "{info:#}");
    let again = shell.ask(&line);
    assert_eq!(again["status"], "unchanged", "{again:#}");
    assert_eq!(again["payload"]["receipt"], first["payload"]["receipt"]);
    for other in [
        "install jq".to_owned(),
        format!("{LINE}=2.0-1"),
        format!("{LINE} --for profile:web"),
        format!("{LINE} --scope system"),
        "remove jq --env work".to_owned(),
    ] {
        let refused = shell.ask(&format!("{other} --request r"));
        assert_eq!(code(&refused), "request-already-used", "{other}");
    }
    assert_eq!((shell.applied(), shell.operations().len()), (1, 1));
}
