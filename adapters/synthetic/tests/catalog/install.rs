//! Which candidate `scud install` chooses, and what it says about the others.

use super::*;

/// The fixture where `arch` has jq and can plan its installation, beside configured sources.
fn planning(tables: &[String]) -> Shell {
    let shell = Shell {
        backend: SyntheticBackend::from_json(include_str!("../fixtures/change.json")).unwrap(),
        ..Shell::new()
    };
    shell.configure(tables);
    shell
}

/// Configures, approves and fetches sources that `key` signed.
fn sources(shell: &Shell, key: &Key, all: &[(&str, Published)]) {
    let tables: Vec<_> = all
        .iter()
        .map(|(id, published)| {
            published.publish(&shell.mirror(id), key);
            table(id, published, &[&shell.mirror(id)], key)
        })
        .collect();
    shell.configure(&tables);
    for (id, _) in all {
        shell.approve(id);
        let refreshed = shell.json(&format!("sources refresh --source {id}"));
        assert_eq!(refreshed["status"], "success", "{refreshed}");
    }
}

fn decisions(result: &Value) -> Vec<(String, String)> {
    let considered = result["payload"]["routing"]["considered"].as_array();
    let considered = considered.expect("a routing").iter();
    considered
        .map(|found| {
            let text = |field: &str| found[field].as_str().unwrap().to_owned();
            (text("sourceId"), text("decision"))
        })
        .collect()
}

fn pairs<const N: usize>(expected: [(&str, &str); N]) -> Vec<(String, String)> {
    let owned = expected.map(|(id, decision)| (id.to_owned(), decision.to_owned()));
    owned.into()
}

#[test]
fn a_plain_name_takes_the_native_package_and_names_the_others() {
    let (shell, key) = (planning(&[]), Key::new());
    let alone = shell.json("install jq --dry-run");
    assert_eq!(alone["payload"]["routing"], Value::Null);
    let plan = alone["payload"]["plan"].clone();

    // The order of the settings changes nothing.
    let mut later = noble();
    later.pages[0].1 = package("jq", "99-1", "");
    let mut all = [("vendor-a", noble()), ("vendor-b", later)];
    for _ in 0..2 {
        sources(&shell, &key, &all);
        let result = shell.json("install jq --dry-run");
        assert_eq!(result["payload"]["plan"], plan);
        let mut others = decisions(&result);
        others.sort();
        assert_eq!(
            others,
            pairs([
                ("arch", "selected"),
                ("vendor-a", "native-preferred"),
                ("vendor-b", "native-preferred")
            ])
        );
        all.reverse();
    }
    // The other output has the same root, changes and reasons.
    let plain = shell.run("install jq --dry-run").stdout;
    assert!(plain.starts_with("install jq in native, planned by synthetic:\n"));
    for action in plan["actions"].as_array().unwrap() {
        assert!(plain.contains(action["name"].as_str().unwrap()), "{plain}");
    }
    assert!(plain.contains(plan["id"].as_str().unwrap()));
    assert!(
        plain.contains(
            "Considered vendor-b:main/jq 99-1 amd64: native packages come first; name the source"
        ),
        "{plain}"
    );
}

#[test]
fn an_explicit_source_is_never_replaced_by_the_native_one() {
    let (shell, key) = (planning(&[]), Key::new());
    sources(&shell, &key, &[("ubuntu-24.04", noble())]);
    let calls = shell.backend.calls().len();
    let line = "install ubuntu-24.04:jq";
    let pending = shell.json(&format!("{line} --dry-run"));
    assert_eq!(pending["status"], "success");
    assert_eq!(pending["target"], Value::Null);
    assert_eq!(codes(&pending), ["environment-required"]);
    assert_eq!(decisions(&pending), pairs([("ubuntu-24.04", "selected")]));
    let preview = &pending["payload"]["pending"];
    assert_eq!(preview["solved"], false);
    assert_eq!(preview["package"]["versionRaw"], "1.7.1-3build1");
    assert_eq!(preview["package"]["downloadSizeRaw"], "65538 B");
    assert_eq!(
        preview["missing"],
        json!([{ "distribution": "ubuntu", "release": "24.04", "arch": "amd64" }])
    );
    // Without a solution there is no plan and no ID that somebody could approve.
    assert_eq!(pending["payload"]["plan"], Value::Null);
    let plain = shell.run(&format!("{line} --dry-run")).stdout;
    for part in [
        "not solved",
        "missing: an environment of ubuntu 24.04 for amd64",
        "which other packages it needs is unknown",
        "Incomplete preview without a plan ID. Nothing was created or changed.",
    ] {
        assert!(plain.contains(part), "{part}: {plain}");
    }
    let id = format!("1-{}", "0".repeat(8));
    for line in [line.to_owned(), format!("{line} --plan {id}")] {
        let refused = shell.run(&line);
        assert_eq!(refused.status, Status::Rejected, "{line}");
    }

    // The same CPU does not make the native environment one for it.
    let native = shell.json("install ubuntu-24.04:jq --env native --dry-run");
    assert_eq!(codes(&native), ["source-conflict"]);

    // The same when that source has nothing, cannot be used or does not know the package.
    let absent = shell.json("install ubuntu-24.04:ripgrep --dry-run");
    assert_eq!(codes(&absent), ["package-not-found"]);
    shell.json("sources disable ubuntu-24.04");
    let disabled = shell.json("install ubuntu-24.04:jq --dry-run");
    assert_eq!(codes(&disabled), ["no-eligible-candidate"]);
    assert_eq!(
        decisions(&disabled),
        pairs([("ubuntu-24.04", "source-disabled")])
    );
    assert_eq!(
        shell.backend.calls().len(),
        calls,
        "the native package manager was not asked"
    );
    assert!(!shell.settings("operations").exists());
}

#[test]
fn every_candidate_that_is_left_out_has_its_own_reason() {
    let (mut shell, key) = (planning(&[]), Key::new());
    let arm = Published {
        arch: "arm64",
        pages: vec![("main", package("yq", "3-1", "").replace("amd64", "arm64"))],
        ..noble()
    };
    let mut yq = noble();
    yq.pages[0].1 = package("yq", "3-1", "");
    let mut all: Vec<_> = ["changed", "disabled", "excluded", "fits", "stale"]
        .iter()
        .map(|id| (*id, yq.clone()))
        .collect();
    all.push(("wrong", arm));
    sources(&shell, &key, &all);
    shell.json("sources disable disabled");
    // Eight days later, all but one source are fetched again.
    shell.now += 8 * DAY;
    for id in ["fits", "wrong", "changed", "excluded"] {
        shell.json(&format!("sources refresh --source {id}"));
    }
    let other_key = Key::new();
    let tables = all.iter().map(|(id, published)| {
        let key = if *id == "changed" { &other_key } else { &key };
        table(id, published, &[&shell.mirror(id)], key)
    });
    let mut tables: Vec<_> = tables.collect();
    tables.push(
        "[policy]\nallowed_sources = [\"arch\", \"changed\", \"disabled\", \"fits\", \"stale\", \
         \"wrong\"]\n"
            .to_owned(),
    );
    shell.configure(&tables);
    let result = shell.json("install yq --dry-run");
    let expected = pairs([
        ("changed", "policy-changed"),
        ("disabled", "source-disabled"),
        ("excluded", "source-excluded"),
        ("fits", "selected"),
        ("stale", "stale-metadata"),
        ("wrong", "wrong-architecture"),
    ]);
    assert_eq!(decisions(&result), expected);
    assert_eq!(result["payload"]["pending"]["package"]["sourceId"], "fits");

    // Without the one that fits, the message is about the others and not about a missing package.
    shell.json("sources disable fits");
    let none = shell.json("install yq");
    assert_eq!(codes(&none), ["no-eligible-candidate"]);
    let message = none["diagnostics"][0]["message"].as_str().unwrap();
    assert!(
        message.contains("disabled:main/yq: its source is disabled")
            && message.contains("wrong:main/yq: it is for another CPU"),
        "{message}"
    );
    assert_eq!(
        codes(&shell.json("install fits:absent")),
        ["source-disabled"]
    );
}

#[test]
fn two_sources_that_fit_are_a_question_and_no_choice() {
    let (shell, key) = (planning(&[]), Key::new());
    let mut yq = noble();
    yq.pages[0].1 = package("yq", "3-1", "");
    sources(&shell, &key, &[("vendor-a", yq.clone()), ("vendor-b", yq)]);
    let result = shell.json("install yq");
    assert_eq!(codes(&result), ["package-ambiguous"]);
    let message = result["diagnostics"][0]["message"].as_str().unwrap();
    assert!(
        message.contains("vendor-a:main/yq, vendor-b:main/yq"),
        "{message}"
    );
    assert_eq!(
        decisions(&result),
        pairs([("vendor-a", "ambiguous"), ("vendor-b", "ambiguous")])
    );
    let chosen = shell.json("install vendor-b:yq --dry-run");
    assert_eq!(decisions(&chosen), pairs([("vendor-b", "selected")]));
    assert!(!shell.settings("operations").exists());
}

#[test]
fn a_native_package_that_cannot_run_here_comes_after_one_that_can() {
    let key = Key::new();
    let mut fixture: Value = serde_json::from_str(include_str!("../fixtures/change.json")).unwrap();
    fixture["environments"][0]["candidates"][0]["arch"] = "aarch64".into();
    let shell = Shell {
        backend: SyntheticBackend::from_json(&fixture.to_string()).unwrap(),
        ..Shell::new()
    };
    sources(&shell, &key, &[("ubuntu-24.04", noble())]);
    let result = shell.json("install jq --dry-run");
    assert_eq!(
        decisions(&result),
        pairs([("arch", "wrong-architecture"), ("ubuntu-24.04", "selected")])
    );
    assert_eq!(codes(&result), ["environment-required"]);
}

/// Two roots of one source, neither of which was named.
#[test]
fn two_roots_that_fit_are_a_question_too() {
    let mut fixture: Value = serde_json::from_str(include_str!("../fixtures/lab.json")).unwrap();
    for environment in [1, 2] {
        fixture["environments"][environment]["capabilities"] =
            json!(["info", "prepare", "apply", "inventory"]);
    }
    let shell = Shell {
        backend: SyntheticBackend::from_json(&fixture.to_string()).unwrap(),
        ..Shell::new()
    };
    let result = shell.json("install ubuntu:jq --scope user");
    assert_eq!(codes(&result), ["target-ambiguous"]);
    let message = result["diagnostics"][0]["message"].as_str().unwrap();
    assert!(
        message.contains("(guest, offline)") && message.contains("`--env`"),
        "{message}"
    );
    assert_eq!(shell.backend.calls(), []);
}

/// A conflict belongs to the root whose package manager found it. The way out is another choice by
/// the user, never a dependency from another root.
#[test]
fn a_conflict_is_explained_in_its_own_root() {
    let key = Key::new();
    let mut fixture: Value = serde_json::from_str(include_str!("../fixtures/change.json")).unwrap();
    let reason = "one-1-1 and other-1-1 are in conflict";
    let proposal = &mut fixture["environments"][0]["proposal"];
    proposal["actions"] = json!([]);
    proposal["blockers"] = json!([{ "code": "conflict", "message": reason }]);
    let shell = Shell {
        backend: SyntheticBackend::from_json(&fixture.to_string()).unwrap(),
        ..Shell::new()
    };
    sources(&shell, &key, &[("ubuntu-24.04", noble())]);
    let result = shell.json("install jq --dry-run");
    assert_eq!(codes(&result), ["plan-blocked"]);
    let plan = &result["payload"]["plan"];
    assert_eq!(plan["target"]["environmentId"], "native");
    assert_eq!(plan["blockers"][0]["message"], reason);
    // The request is still about the native package. The other source is an offer to ask again.
    assert_eq!(
        decisions(&result),
        pairs([("arch", "selected"), ("ubuntu-24.04", "native-preferred")])
    );
    assert_eq!(result["payload"]["pending"], Value::Null);
    let plain = shell.run("install jq --dry-run").stdout;
    for part in [
        "install jq in native, planned by synthetic:",
        "no complete set of changes",
        "Blocked: one-1-1 and other-1-1 are in conflict",
        "Considered ubuntu-24.04:main/jq",
    ] {
        assert!(plain.contains(part), "{part}: {plain}");
    }
    assert_eq!(shell.backend.check_read_only(), Ok(()));
}

/// Nobody knows then whether the native package would have come first.
#[test]
fn a_native_package_manager_without_an_answer_is_no_reason_to_go_elsewhere() {
    let key = Key::new();
    let mut fixture: Value = serde_json::from_str(include_str!("../fixtures/change.json")).unwrap();
    fixture["environments"][0]["failure"] = "unavailable".into();
    fixture["environments"][0]["capabilities"] = json!(["info", "search", "prepare"]);
    let shell = Shell {
        backend: SyntheticBackend::from_json(&fixture.to_string()).unwrap(),
        ..Shell::new()
    };
    sources(&shell, &key, &[("ubuntu-24.04", noble())]);
    let result = shell.json("install jq --dry-run");
    assert_eq!(codes(&result), ["backend-unavailable"]);
    assert_eq!(result["status"], "failed");
    // A search still has the other half, and says which one is missing.
    let found = shell.json("search jq");
    assert_eq!(found["payload"]["total"], 2);
    assert_eq!(codes(&found), ["backend-unavailable"]);
}

/// The planning fixture beside Ubuntu roots that can install jq from the file with this digest.
fn with_guests(key: &Key, guests: &[&str], sha256: &Digest) -> Shell {
    with_changed_guests(key, guests, sha256, |_, _| {})
}

/// The same with a `change` of each root by its name.
fn with_changed_guests(
    key: &Key,
    guests: &[&str],
    sha256: &Digest,
    change: impl Fn(&str, &mut Value),
) -> Shell {
    let mut fixture: Value = serde_json::from_str(include_str!("../fixtures/change.json")).unwrap();
    let version = "1.7.1-3build1";
    let jq = json!({ "name": "jq", "versionRaw": version, "arch": "amd64", "reason": "explicit" });
    let mut guest = fixture["environments"][0].clone();
    let more = json!({
        "name": "Lab", "scope": "user", "ownerUid": 0, "sources": ["ubuntu"],
        "userland": {
            "distribution": "ubuntu", "release": "24.04", "arch": "amd64",
            "repositories": [{
                "suites": ["noble", "noble-updates"], "components": ["main", "universe"],
                "keyringSha256": Digest::of_file(&key.keyring()).unwrap()
            }]
        },
        "candidates": [{
            "name": "jq", "sourceId": "ubuntu", "repository": "noble", "versionRaw": version,
            "arch": "amd64"
        }],
        "installed": [], "installedAfter": [jq],
        "evidence": [{ "fileName": "jq.deb", "sha256": sha256, "signature": "trusted-release" }]
    });
    for (field, value) in more.as_object().unwrap() {
        guest[field] = value.clone();
    }
    let proposal = &mut guest["proposal"];
    proposal["requiresRoot"] = json!(false);
    proposal["trust"][0]["repository"] = json!("noble");
    proposal["trust"][0]["signatureRequired"] = json!(false);
    proposal["trust"][0]["releaseSigned"] = json!(true);
    proposal["actions"] = json!([{
        "effect": "install", "cause": { "kind": "requested" }, "name": "jq", "arch": "amd64",
        "beforeVersionRaw": null, "afterVersionRaw": version, "reason": "explicit",
        "artifact": {
            "sourceId": "ubuntu", "repository": "noble", "fileName": "jq.deb", "sha256": sha256
        }
    }]);
    for id in guests {
        guest["environmentId"] = json!(id);
        let mut guest = guest.clone();
        change(id, &mut guest);
        let environments = fixture["environments"].as_array_mut().unwrap();
        environments.push(guest);
    }
    Shell {
        backend: SyntheticBackend::from_json(&fixture.to_string()).unwrap(),
        ..Shell::new()
    }
}

fn listed() -> Digest {
    Digest::of("jq 1.7.1-3build1")
}

#[test]
fn an_explicit_candidate_goes_into_the_root_of_its_distribution() {
    let key = Key::new();
    let shell = with_guests(&key, &["work"], &listed());
    sources(&shell, &key, &[("ubuntu-24.04", noble())]);
    let refreshed = shell.json("sources refresh --source ubuntu-24.04");
    let source = &refreshed["payload"]["sources"][0];
    assert_eq!(source["environments"], json!(["work"]), "{refreshed}");
    let line = "install ubuntu-24.04:jq";
    let shown = shell.json(&format!("{line} --dry-run"));
    assert_eq!(
        (&shown["status"], codes(&shown)),
        (&json!("success"), vec![])
    );
    let plan = &shown["payload"]["plan"];
    assert_eq!(plan["target"]["environmentId"], "work");
    // The root's own name for exactly that candidate.
    assert_eq!(plan["package"], "ubuntu:noble/jq=1.7.1-3build1");
    assert_eq!(decisions(&shown), pairs([("ubuntu-24.04", "selected")]));
    assert_eq!(shown["payload"]["routing"]["request"], "ubuntu-24.04:jq");
    let considered = &shown["payload"]["routing"]["considered"][0];
    assert_eq!(considered["environments"], json!(["work"]));

    let id = plan["id"].as_str().unwrap();
    let done = shell.json(&format!("{line} --plan {id}"));
    assert_eq!(done["status"], "success", "{done}");
    let receipt = &done["payload"]["receipt"];
    assert_eq!(receipt["plan"]["target"]["environmentId"], "work");
    assert_eq!(receipt["outcome"]["state"], "succeeded");
    let applied = shell.backend.calls().into_iter();
    let applied = applied.filter(|call| call.operation == scud_core::Capability::Apply);
    let targets: Vec<_> = applied
        .map(|call| call.target.environment_id.to_string())
        .collect();
    assert_eq!(targets, ["work"]);

    // The native package is as before, and a name without a source still means that one.
    let plain = shell.json("install jq --dry-run");
    assert_eq!(
        plain["payload"]["plan"]["target"]["environmentId"],
        "native"
    );
    // The root's own ID leads to it as well, because nobody asked for another scope.
    let own = shell.json("install ubuntu:jq --dry-run");
    assert_eq!(own["payload"]["plan"]["target"]["environmentId"], "work");
    let scoped = shell.json("install ubuntu:jq --dry-run --scope system");
    assert_eq!(codes(&scoped), ["target-not-configured"]);
}

/// A native package of the same name is there in every case, and nobody asks for it.
#[test]
fn an_explicit_candidate_never_falls_back_to_the_host() {
    let key = Key::new();
    let shell = with_guests(&key, &["work"], &Digest::of("another file"));
    sources(&shell, &key, &[("ubuntu-24.04", noble())]);
    let line = "install ubuntu-24.04:jq --dry-run";
    let other = shell.json(line);
    assert_eq!(codes(&other), ["candidate-mismatch"]);
    assert_eq!(other["status"], "verification-failed");
    // The root's package manager does not have that version.
    let mut newer = noble();
    newer.date += 1;
    newer.pages[0].1 = package("jq", "9-1", "");
    newer.publish(&shell.mirror("ubuntu-24.04"), &key);
    shell.json("sources refresh --source ubuntu-24.04");
    let missing = shell.json(line);
    assert_eq!(codes(&missing), ["package-not-found"]);
    assert_eq!(missing["target"]["environmentId"], "work");
    let calls = shell.backend.calls().into_iter();
    let mut targets = calls.map(|call| call.target.environment_id.to_string());
    assert!(targets.all(|id| id == "work"));
    assert!(!shell.settings("operations").exists());
}

#[test]
fn two_roots_of_one_distribution_ask_for_a_choice() {
    let key = Key::new();
    let shell = with_guests(&key, &["work", "play"], &listed());
    sources(&shell, &key, &[("ubuntu-24.04", noble())]);
    let several = shell.json("install ubuntu-24.04:jq");
    assert_eq!(codes(&several), ["target-ambiguous"]);
    let message = several["diagnostics"][0]["message"].as_str().unwrap();
    assert!(
        message.contains("work, play") && message.contains("--env"),
        "{message}"
    );
    assert_eq!(decisions(&several), pairs([("ubuntu-24.04", "selected")]));
    let line = "install ubuntu-24.04:jq --dry-run --env";
    let chosen = shell.json(&format!("{line} play"));
    assert_eq!(chosen["payload"]["plan"]["target"]["environmentId"], "play");
    let native = shell.json(&format!("{line} native"));
    assert_eq!(codes(&native), ["source-conflict"]);
    assert_eq!(shell.backend.check_read_only(), Ok(()));
}

/// An environment and a configured source may have one ID if they are the same source.
#[test]
fn one_id_can_be_the_same_source_twice() {
    let key = Key::new();
    let shell = with_guests(&key, &["work"], &listed());
    sources(&shell, &key, &[("ubuntu", noble())]);
    let found = shell.json("search ubuntu:jq");
    assert_eq!(
        names(&found["payload"]["candidates"])[0],
        "ubuntu:main/jq 1.7.1-3build1"
    );
    let shown = shell.json("install ubuntu:jq --dry-run");
    assert_eq!(shown["payload"]["plan"]["target"]["environmentId"], "work");
    let source = shell.source("ubuntu");
    assert_eq!(source["environments"], json!(["work"]));

    // Other keys are another authority.
    let other = Key::new();
    let mirror = shell.mirror("ubuntu");
    shell.configure(&[table("ubuntu", &noble(), &[&mirror], &other)]);
    assert_eq!(codes(&shell.json("search jq")), ["source-id-reused"]);
}

/// The root takes jq from its own source, which the configured one only describes.
#[test]
fn disabling_a_source_names_what_came_from_it_in_a_root() {
    let key = Key::new();
    let mut fixture: Value = serde_json::from_str(include_str!("../fixtures/change.json")).unwrap();
    let guest = &mut fixture["environments"][0];
    guest["userland"] = json!({
        "distribution": "ubuntu", "release": "24.04", "arch": "amd64",
        "repositories": [{ "suites": ["noble"], "components": ["main"], "keyringSha256": null }]
    });
    guest["installed"][1]["name"] = json!("jq-doc");
    let shell = Shell {
        backend: SyntheticBackend::from_json(&fixture.to_string()).unwrap(),
        ..Shell::new()
    };
    sources(&shell, &key, &[("ubuntu-24.04", noble())]);
    let preview = shell.json("sources disable ubuntu-24.04 --dry-run");
    let switch = &preview["payload"]["switch"];
    assert_eq!(
        switch["blocked"],
        json!([{ "environmentId": "native", "changes": ["install"] }])
    );
    assert_eq!(switch["dependants"].as_array().unwrap().len(), 1);
    assert_eq!(switch["dependants"][0]["name"], "jq-doc");
}

/// A root uses the kernel of the host and never boots.
#[test]
fn a_part_of_the_machine_goes_into_no_root() {
    let key = Key::new();
    let shell = with_guests(&key, &["work"], &listed());
    let mut published = noble();
    published.pages[0].1 += &package("linux-image-generic", "6.8.0-31.31", "Section: kernel\n");
    sources(&shell, &key, &[("ubuntu-24.04", published)]);
    let refused = shell.json("install ubuntu-24.04:linux-image-generic");
    assert_eq!(codes(&refused), ["no-eligible-candidate"]);
    assert_eq!(decisions(&refused), pairs([("ubuntu-24.04", "host-only")]));
    let message = refused["diagnostics"][0]["message"].as_str().unwrap();
    assert!(message.contains("a part of the machine"), "{message}");
    for line in [
        "install grub-efi-amd64 --env work",
        "install ubuntu:linux-image-generic",
    ] {
        let refused = shell.json(line);
        assert_eq!(codes(&refused), ["host-only"], "{line}");
        assert_eq!(refused["target"]["environmentId"], "work");
    }
    // What is installed was looked up for the candidate, and nothing was solved.
    let mut calls = shell.backend.calls().into_iter();
    assert!(calls.all(|call| call.operation == scud_core::Capability::Inventory));
    // It is still found, and a program goes on to the solver.
    assert_eq!(shell.found("search ubuntu-24.04:linux-image").len(), 1);
    let plan = shell.json("install ubuntu-24.04:jq --dry-run")["payload"]["plan"].clone();
    assert_eq!(plan["target"]["environmentId"], "work");
}

/// Native jq and Ubuntu's, each with its own list, and a native row that is there twice.
#[test]
fn two_sources_with_one_name_keep_two_candidates_in_every_order() {
    let key = Key::new();
    let mut fixture: Value = serde_json::from_str(include_str!("../fixtures/lab.json")).unwrap();
    let mut updates = noble();
    (updates.suite, updates.codename) = ("noble-updates", "noble");
    updates.pages[0].1 = package("yq", "3-1", "");
    let mut all = [("ubuntu-24.04", noble()), ("ubuntu-updates", updates)];
    let mut seen = Vec::new();
    for repeats in [0, 1] {
        let rows = fixture["environments"][0]["candidates"]
            .as_array_mut()
            .unwrap();
        for _ in 0..repeats {
            let row = rows.iter().find(|row| row["name"] == "jq").unwrap().clone();
            rows.insert(0, row);
        }
        for _ in 0..2 {
            let shell = Shell {
                backend: SyntheticBackend::from_json(&fixture.to_string()).unwrap(),
                ..Shell::new()
            };
            sources(&shell, &key, &all);
            // Importing the same list again adds nothing.
            shell.json("sources refresh --source ubuntu-24.04");
            let found = shell.json("search jq --source arch --source ubuntu-24.04");
            let names = names(&found["payload"]["candidates"]);
            let exact = names.into_iter().filter(|name| !name.contains("jq-"));
            seen.push(exact.collect::<Vec<_>>());
            all.reverse();
        }
    }
    let expected = [
        "arch:extra/jq 1.7.1-2",
        "ubuntu-24.04:main/jq 1.7.1-3build1",
    ];
    assert_eq!(seen, vec![expected.map(str::to_owned).to_vec(); 4]);
}

/// The same snapshot, once with a plain name and once with its source.
#[test]
fn a_plain_and_a_qualified_name_leave_their_own_trace() {
    let key = Key::new();
    let shell = with_guests(&key, &["work"], &listed());
    sources(&shell, &key, &[("ubuntu-24.04", noble())]);
    let revision = shell.source("ubuntu-24.04")["snapshot"]["revision"].clone();
    let plain = shell.json("install jq --dry-run");
    assert_eq!(plain["target"]["environmentId"], "native");
    assert_eq!(
        decisions(&plain),
        pairs([("arch", "selected"), ("ubuntu-24.04", "native-preferred")])
    );
    let qualified = shell.json("install ubuntu-24.04:jq --dry-run");
    assert_eq!(qualified["target"]["environmentId"], "work");
    assert_eq!(decisions(&qualified), pairs([("ubuntu-24.04", "selected")]));
    assert_eq!(
        shell.source("ubuntu-24.04")["snapshot"]["revision"],
        revision
    );

    // Without its metadata the chosen source has no answer, and the native one is not asked.
    fs::remove_dir_all(shell.settings("data/sources/ubuntu-24.04")).unwrap();
    shell.approve("ubuntu-24.04");
    let calls = shell.backend.calls().len();
    let missing = shell.json("install ubuntu-24.04:jq --dry-run");
    assert_eq!(codes(&missing), ["source-unavailable"]);
    assert_eq!(missing["target"], Value::Null);
    assert_eq!(shell.backend.calls().len(), calls);
    // Nor when the source is not configured at all.
    shell.configure(&[]);
    let unknown = shell.json("install ubuntu-24.04:jq --dry-run");
    assert_eq!(codes(&unknown), ["target-not-configured"]);
    assert_eq!(shell.backend.check_read_only(), Ok(()));
}

/// One request in two roots. Each has a transaction of its own, which is complete without the
/// other one.
#[test]
fn one_request_has_a_history_in_each_root() {
    let key = Key::new();
    let shell = with_guests(&key, &["work", "play"], &listed());
    for name in ["work", "play"] {
        let line = format!("install jq --env {name}");
        let shown = shell.json(&format!("{line} --dry-run"));
        let plan = shown["payload"]["plan"]["id"].as_str().unwrap().to_owned();
        let done = shell.json(&format!("{line} --plan {plan} --request both"));
        assert_eq!(done["status"], "success", "{done}");
        // It is known by now, in this root and not in the other one.
        let again = shell.json(&format!("{line} --request both"));
        assert_eq!(again["status"], "unchanged");
        assert_eq!(again["payload"]["receipt"], done["payload"]["receipt"]);
    }
    let history = shell.json("history");
    let operations = history["payload"]["operations"].as_array().unwrap();
    let mut environments = Vec::new();
    for operation in operations {
        for (place, event) in operation["events"].as_array().unwrap().iter().enumerate() {
            assert_eq!(event["requestId"], "both");
            assert_eq!(event["ordinal"], place + 1);
            assert_eq!(event["transactionId"], operation["operationId"]);
            assert_eq!(
                event["environmentId"],
                operation["plan"]["target"]["environmentId"]
            );
        }
        environments.push(operation["plan"]["target"]["environmentId"].clone());
    }
    assert_eq!(environments, ["work", "play"]);
}

/// Four roots of the right release. Only one belongs to the user, is ready and reaches nothing.
#[test]
fn owner_state_and_access_decide_between_roots_of_one_release() {
    let key = Key::new();
    let guests = ["mine", "system", "wide", "broken"];
    let shell = with_changed_guests(&key, &guests, &listed(), |id, guest| match id {
        "system" => {
            guest["scope"] = json!("system");
            guest.as_object_mut().unwrap().remove("ownerUid");
        }
        "wide" => {
            guest["shares"] = json!([{
                "source": "/home/me/app", "target": "/projects/app", "readOnly": true
            }]);
        }
        "broken" => guest["state"] = json!("needs-repair"),
        _ => guest["state"] = json!("ready"),
    });
    sources(&shell, &key, &[("ubuntu-24.04", noble())]);
    let line = "install ubuntu-24.04:jq --dry-run --scope user";
    let shown = shell.json(line);
    let fits = shown["payload"]["routing"]["environments"].as_array();
    let fits = fits
        .unwrap()
        .iter()
        .map(|fit| (&fit["environmentId"], &fit["misfits"]));
    let expected = [
        json!([]),
        json!(["owner"]),
        json!(["access"]),
        json!(["unfinished"]),
    ];
    let ids = guests.map(|id| json!(id));
    assert!(fits.eq(ids.iter().zip(&expected)), "{shown:#}");
    let target = &shown["payload"]["plan"]["target"];
    assert_eq!(
        (&target["environmentId"], &target["generation"]),
        (&json!("mine"), &json!(1))
    );
    // Without a chosen scope, the one of the system could be meant too.
    let open = shell.json("install ubuntu-24.04:jq --dry-run");
    assert_eq!(codes(&open), ["target-ambiguous"]);
    for (name, code) in [("wide", None), ("broken", Some("environment-unfit"))] {
        let named = shell.json(&format!("{line} --env {name}"));
        assert_eq!(codes(&named), Vec::from_iter(code), "{name}");
    }
    assert_eq!(shell.backend.check_read_only(), Ok(()));
}
