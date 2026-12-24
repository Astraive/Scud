//! Who asked for a package, what keeps it, and what a removal takes with it.

use std::sync::atomic::Ordering::Relaxed;

use super::*;

/// The requesters that `why` names, with the reasons that keep the package.
fn why(shell: &Shell, line: &str) -> (Vec<String>, Vec<String>, Value) {
    let found = shell.ask(&format!("why {line}"));
    assert_eq!(found["status"], "success", "{found:#}");
    let retention = found["payload"]["retention"].clone();
    let texts = |list: &Value, field: Option<&str>| -> Vec<String> {
        let list = list.as_array().unwrap().iter();
        let text = list.map(|one| field.map_or(one, |field| &one[field]));
        text.map(|one| one.as_str().unwrap().to_owned()).collect()
    };
    let requesters = texts(&retention["intents"], Some("requester"));
    (requesters, texts(&retention["reasons"], None), retention)
}

fn applied(shell: &Shell) -> usize {
    shell.world().applied.load(Relaxed)
}

#[test]
fn an_interruption_after_the_change_loses_no_requester() {
    let shell = Shell::with_world();
    shell.change("install jq --env work");
    shell.ask("export jq --env work");
    // The export is looked at again after every change of its environment.
    *shell.world().version.write().unwrap() = "2.0-1".to_owned();
    let line = "install jq --env work --for profile:web";
    let plan = shell.ask(&format!("{line} --dry-run"))["payload"]["plan"]["id"].clone();
    *shell.world().accident.write().unwrap() = Some(world::Accident::KilledLater);
    let line = format!("{line} --plan {} --request r", plan.as_str().unwrap());
    let ended = panic::catch_unwind(panic::AssertUnwindSafe(|| shell.ask(&line)));
    assert!(ended.is_err());
    // What is left to do is not hidden behind an outcome.
    assert_eq!(code(&shell.ask(&line)), "operation-unresolved");
    assert_eq!(shell.ask("reconcile")["status"], "success");
    let again = shell.ask(&line);
    assert_eq!(again["status"], "unchanged", "{again:#}");
    assert_eq!(why(&shell, "jq --env work").0, ["manual", "profile:web"]);
    let export = shell.ask("exports jq-ubuntu-24.04")["payload"]["exports"][0].clone();
    assert_eq!(export["provider"]["versionRaw"], "2.0-1");
    assert_eq!(applied(&shell), 2);
}

#[test]
fn several_requests_keep_one_package() {
    let shell = Shell::with_world();
    shell.change("install jq --env work");
    assert_eq!(applied(&shell), 1);
    for requester in ["profile:web", "project:shop", "profile:web"] {
        let done = shell.decide(&format!("install jq --env work --for {requester}"));
        assert_eq!(done["status"], "unchanged", "{done:#}");
    }
    assert_eq!(applied(&shell), 1, "the package was not installed again");

    let (requesters, reasons, retention) = why(&shell, "jq --env work");
    assert_eq!(requesters, ["manual", "profile:web", "project:shop"]);
    assert_eq!(reasons, ["requested"]);
    let work = shell.environment("work");
    for intent in retention["intents"].as_array().unwrap() {
        assert_eq!(intent["environmentId"], work.as_str());
        assert_eq!(intent["instance"], retention["package"]);
        assert_eq!(intent["missingSince"], Value::Null);
    }
    assert_eq!(retention["package"]["reason"], "explicit");
    let history = shell.ask("history");
    let first = &history["payload"]["operations"][0]["operationId"];
    assert_eq!(&retention["installedBy"], first);

    // One edge goes, and nothing else. The export of the others still starts the program.
    shell.ask("export jq --env work");
    let preview = shell.ask("release jq --for project:shop --env work --dry-run");
    assert_eq!(preview["payload"]["release"]["applied"], false);
    assert_eq!(why(&shell, "jq --env work").0.len(), 3);
    let released = shell.ask("release jq --for project:shop --env work");
    let release = &released["payload"]["release"];
    assert_eq!(release["released"]["requester"], "project:shop");
    assert_eq!(release["retention"]["intents"].as_array().unwrap().len(), 2);
    assert_eq!(why(&shell, "jq --env work").0, ["manual", "profile:web"]);
    assert_eq!(shell.installed("work"), ["dpkg", "jq", "libjq1"]);
    assert_eq!(shell.launch(ALIAS, &["x"]).0, End::Program(7));

    // A removal for one of them has to wait for the other.
    let blocked = shell.ask("remove jq --for manual --env work --dry-run");
    assert_eq!(code(&blocked), "plan-blocked");
    let message = blocked["diagnostics"][0]["message"].as_str().unwrap();
    assert!(
        message.contains("scud release jq --for profile:web"),
        "{message}"
    );
    let again = shell.ask("release jq --for project:shop --env work");
    assert_eq!(code(&again), "intent-unknown");
    for bad in ["shop", "profile:", "project:a b", "root:x"] {
        let refused = shell
            .start(&["install", "jq", "--for", bad, "--json"], false)
            .1;
        assert_eq!(
            code(&serde_json::from_str(&refused).unwrap()),
            "invalid-identifier"
        );
    }
    assert_eq!(applied(&shell), 1);
}

#[test]
fn the_same_name_in_two_roots_is_two_packages() {
    let shell = Shell::with_world();
    shell.change("install jq --env work --for profile:web");
    shell.change("install jq --env play");
    assert_eq!(why(&shell, "jq --env work").0, ["profile:web"]);
    assert_eq!(why(&shell, "jq --env play").0, ["manual"]);
    let other = shell.ask("release jq --for profile:web --env play");
    assert_eq!(code(&other), "intent-unknown");
    // What needs a package is looked up in its own root.
    let (_, reasons, retention) = why(&shell, "libjq1 --env play");
    assert_eq!(reasons, ["required"]);
    assert_eq!(retention["requiredBy"][0]["requesters"], json!(["manual"]));
}

#[test]
fn a_dependency_stays_for_another_reason_than_a_request() {
    let shell = Shell::with_world();
    let suite = Offer {
        needs: vec!["jq"],
        ..Offer::default()
    };
    shell.world().offer("suite", suite);
    shell.change("install jq --env work");
    shell.change("install suite --env work --for project:shop");
    let (requesters, reasons, retention) = why(&shell, "libjq1 --env work");
    assert!(requesters.is_empty());
    assert_eq!(reasons, ["required"]);
    assert_eq!(retention["package"]["reason"], "dependency");
    let chain: Vec<_> = retention["requiredBy"]
        .as_array()
        .unwrap()
        .iter()
        .map(|one| (&one["name"], &one["needs"], &one["requesters"]))
        .collect();
    assert_eq!(
        chain,
        [
            (&json!("jq"), &json!("libjq1"), &json!(["manual"])),
            (&json!("suite"), &json!("jq"), &json!(["project:shop"])),
        ]
    );
    assert_eq!(why(&shell, "jq --env work").1, ["requested", "required"]);

    // Without a request it is still not up to Scud: the package manager says who needs it.
    shell.ask("release jq --for manual --env work");
    assert_eq!(why(&shell, "jq --env work").1, ["required"]);
    let blocked = shell.ask("remove jq --env work --dry-run");
    assert_eq!(code(&blocked), "plan-blocked");
    assert!(
        blocked["diagnostics"][0]["message"]
            .as_str()
            .unwrap()
            .contains("suite needs jq")
    );
    shell.ask("release suite --for project:shop --env work");
    let (_, reasons, _) = why(&shell, "suite --env work");
    assert!(reasons.is_empty(), "only this one could go");
    let text = shell.text("why suite --env work");
    assert!(text.contains("scud remove suite --env env-"), "{text}");
    assert_eq!(
        shell.ask("remove suite --env work --dry-run")["status"],
        "success"
    );
    assert_eq!(shell.installed("work").len(), 4);

    // What the package manager does not say is not left out.
    shell.world().is_silent.store(true, Relaxed);
    let (_, reasons, retention) = why(&shell, "suite --env work");
    assert_eq!(
        (reasons, &retention["requiredBy"]),
        (vec!["unknown".to_owned()], &Value::Null)
    );
    assert!(
        shell
            .text("why suite --env work")
            .contains("what needs it is unknown")
    );
}

#[test]
fn a_package_from_outside_scud_is_not_given_up() {
    let shell = Shell::with_world();
    let work = shell.environment("work");
    for name in ["libjq1", "jq"] {
        shell.world().outside(&format!("{work}-g1"), name, true);
    }
    let (requesters, reasons, retention) = why(&shell, "jq --env work");
    assert_eq!(
        (requesters.len(), reasons),
        (0, vec!["installed-outside".to_owned()])
    );
    assert_eq!(retention["installedBy"], Value::Null);

    // Nothing has to be approved for it.
    shell.text("install jq --env work --for profile:web");
    let (requesters, reasons, retention) = why(&shell, "jq --env work");
    assert_eq!(requesters, ["profile:web"]);
    assert_eq!(reasons, ["requested", "installed-outside"]);
    assert_eq!(retention["package"]["reason"], "explicit");
    shell.ask("release jq --for profile:web --env work");
    assert_eq!(why(&shell, "jq --env work").1, ["installed-outside"]);
    assert_eq!(applied(&shell), 0);
}

#[test]
fn a_package_that_somebody_removed_keeps_its_requests() {
    let shell = Shell::with_world();
    let work = shell.environment("work");
    shell.change("install jq --env work --for profile:web");
    shell.world().outside(&format!("{work}-g1"), "jq", false);
    let listed = shell.ask("list --env work");
    let intents = &listed["payload"]["intents"];
    assert_eq!(intents.as_array().unwrap().len(), 1);
    let lost = &intents[0];
    assert_eq!(lost["requester"], "profile:web");
    assert!(lost["missingSince"].is_string());
    assert_eq!(lost["instance"]["versionRaw"], "1.0-1");
    assert!(shell.text("list --env work").contains("profile:web"));
    assert_eq!(
        code(&shell.ask("why jq --env work")),
        "package-not-installed"
    );
    // Looking installs nothing. The request ends only when somebody says so.
    shell.ask("update --env work --dry-run");
    assert_eq!(shell.ask("list --env work")["payload"]["intents"], *intents);
    assert_eq!(applied(&shell), 1);
    let released = shell.ask("release jq --for profile:web --env work");
    assert_eq!(released["payload"]["release"]["retention"], Value::Null);
    assert_eq!(
        shell.ask("list --env work")["payload"]["intents"],
        json!([])
    );
}

#[test]
fn a_removal_takes_only_what_leads_to_the_package() {
    let shell = Shell::with_world();
    for environment in ["work", "play"] {
        shell.change(&format!(
            "install jq --env {environment} --for project:shop"
        ));
    }
    shell.ask("export jq --env work");
    shell.ask("export jq --env play --as jq-play");
    let commands = shell.places().commands;
    let preview = shell.ask("remove jq --env work --for project:shop --dry-run");
    let removal = &preview["payload"]["removal"];
    assert_eq!(removal["intents"].as_array().unwrap().len(), 1);
    assert_eq!(removal["exports"][0]["name"], ALIAS);
    assert_eq!(removal["exports"].as_array().unwrap().len(), 1);
    // Configuration has an owner. Nobody knows whose the files in the home directory are.
    assert_eq!(
        removal["keptData"],
        json!([
            { "path": "/etc/jq.conf", "owner": "jq", "mayBePurged": true },
            { "path": "/home", "owner": null, "mayBePurged": false },
        ])
    );

    // An uninstallation that fails leaves the package, and so everything that leads to it.
    let id = preview["payload"]["plan"]["id"].as_str().unwrap();
    let line = format!("remove jq --env work --for project:shop --plan {id}");
    shell.world().fails.store(true, Relaxed);
    let failed = shell.ask(&line);
    assert_ne!(failed["status"], "success");
    assert!(commands.join(ALIAS).exists());
    assert_eq!(shell.launch(ALIAS, &["x"]).0, End::Program(7));
    assert_eq!(why(&shell, "jq --env work").0, ["project:shop"]);

    let marker = shell.path("home/marker");
    fs::write(&marker, "mine").unwrap();
    let done = shell.change("remove jq --env work --for project:shop");
    assert_eq!(done["payload"]["exports"][0]["effect"], "retired");
    assert!(!commands.join(ALIAS).exists());
    assert_eq!(fs::read_to_string(marker).unwrap(), "mine");
    let (end, message) = shell.launch(ALIAS, &["x"]);
    assert_eq!(end, End::Program(125));
    assert!(message.contains("export-unknown"), "{message}");
    // The other root has everything that it had.
    let play = shell.environment("play");
    assert_eq!(shell.launch("jq-play", &["still"]).0, End::Program(7));
    assert_eq!(shell.arguments(&play).unwrap(), "still|1\n");
    assert_eq!(why(&shell, "jq --env play").0, ["project:shop"]);
    assert_eq!(shell.installed("work"), ["dpkg", "libjq1"]);

    // An environment that goes takes its exports along.
    shell.json("remove play --yes");
    assert!(!commands.join("jq-play").exists());
    assert_eq!(shell.ask("exports")["payload"]["exports"], json!([]));
}
