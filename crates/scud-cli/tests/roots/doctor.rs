//! `scud doctor`: one cause of each kind, made on purpose.

use super::*;

/// Every file of a directory with its contents, but not the locks, which are empty.
fn files(directory: PathBuf) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut found = BTreeMap::new();
    let mut open = vec![directory];
    while let Some(directory) = open.pop() {
        for entry in fs::read_dir(directory).into_iter().flatten().flatten() {
            match entry.path().is_dir() {
                true => open.push(entry.path()),
                false => drop(found.insert(entry.path(), fs::read(entry.path()).unwrap())),
            }
        }
    }
    found
}

impl Shell {
    /// Runs `scud doctor` and makes sure that it leaves everything as it was.
    fn examined(&self) -> Value {
        let before = files(self.directory.path().to_owned());
        let roots = self.runtime.held().containers.clone();
        self.calls();
        let result = self.ask("doctor");
        let calls = self.calls();
        let looks = |call: &&String| {
            !["state ", "probe ", "holds "]
                .iter()
                .any(|look| call.starts_with(look))
        };
        assert_eq!(calls.iter().find(looks), None, "{calls:?}");
        assert_eq!(files(self.directory.path().to_owned()), before);
        assert_eq!(self.runtime.held().containers, roots);
        // Nothing was looked at in vain, or the result says so.
        let findings = result["payload"]["findings"].as_array().unwrap();
        let is_complete = findings.iter().all(|finding| finding["examined"] == true);
        assert_eq!(
            result["status"],
            if is_complete { "success" } else { "failed" }
        );
        assert_eq!(
            code(&result),
            if is_complete {
                "none"
            } else {
                "insufficient-evidence"
            }
        );
        let text = self.text("doctor");
        assert_eq!(
            text.contains("Nothing needs attention."),
            findings.is_empty(),
            "{text}"
        );
        for finding in findings {
            let next = finding["next"].as_str().unwrap();
            assert!(text.contains(&format!("  next: {next}\n")), "{text}");
        }
        result
    }

    /// The code and the next command of every finding.
    fn found(&self) -> Vec<(String, String)> {
        let result = self.examined();
        let findings = result["payload"]["findings"].as_array().unwrap().iter();
        let text = |finding: &Value, field: &str| finding[field].as_str().unwrap().to_owned();
        findings
            .map(|one| (text(one, "code"), text(one, "next")))
            .collect()
    }

    /// The checkpoint that an update of this environment has just taken.
    fn checkpoint_of_update(&self, environment: &str) -> String {
        let done = self.change(&format!("update --env {environment}"));
        let id = &done["payload"]["receipt"]["recovery"]["id"];
        id.as_str().unwrap().to_owned()
    }

    fn message(&self) -> String {
        let result = self.examined();
        let message = &result["payload"]["findings"][0]["message"];
        message.as_str().unwrap().to_owned()
    }

    /// Runs a command that a finding names, as somebody would who copies it.
    fn follow(&self, next: &str) {
        let line = next.strip_prefix("sudo ").unwrap_or(next);
        let line = line
            .strip_prefix("scud ")
            .unwrap_or_else(|| panic!("{next}"));
        self.ask(line);
    }

    fn host_has(&self, field: &str, value: Value) {
        let mut host = self.host.lock().unwrap();
        host.as_mut().unwrap()["environments"][0][field] = value;
    }

    fn quietly(&self, line: &str) {
        let run = || drop(self.start(&line.split_whitespace().collect::<Vec<_>>(), false));
        assert!(
            panic::catch_unwind(panic::AssertUnwindSafe(run)).is_err(),
            "{line}"
        );
    }
}

fn one(code: &str, next: &str) -> Vec<(String, String)> {
    vec![(code.to_owned(), next.to_owned())]
}

#[test]
fn nothing_is_found_where_nothing_is_wrong() {
    let shell = Shell::with_updates();
    for name in ["work", "native"] {
        shell.installed(name);
    }
    assert!(shell.path("state/inventory/native.json").exists());
    assert_eq!(shell.found(), []);
    // Without any environment, nobody asks the runtime.
    let empty = Shell::new();
    empty.runtime.held().is_silent = true;
    assert_eq!(empty.found(), []);
    assert_eq!(empty.calls(), [""; 0]);
}

#[test]
fn an_operation_without_an_end_is_found_until_it_is_settled() {
    let shell = Shell::with_updates();
    *shell.world().accident.write().unwrap() = Some(Accident::Killed);
    shell.quietly(&shell.all(""));
    // The record of the environment is in the middle of something too. It is the same cause.
    let found = shell.found();
    assert_eq!(found, one("operation-unresolved", "scud reconcile"));
    let id = &shell.examined()["payload"]["findings"][0]["environmentId"];
    assert_eq!(*id, shell.turns()[0]);
    shell.follow(&found[0].1);
    let after = shell.found();
    assert!(
        after.iter().all(|(code, _)| code != "operation-unresolved"),
        "{after:?}"
    );
}

#[test]
fn a_root_that_needs_repair_is_finished_with_its_own_package_manager() {
    let shell = Shell::with_updates();
    let [first, _] = shell.turns();
    *shell.world().accident.write().unwrap() = Some(Accident::Failed);
    shell.ask(&shell.all(""));
    let found = shell.found();
    assert_eq!(
        found,
        one("needs-repair", &format!("scud repair --env {first}"))
    );
    // The update has kept what was there before it, and that is another way on.
    let message = shell.message();
    let way_back = message
        .split('`')
        .find(|word| word.starts_with("scud rollback "));
    let preview = shell.ask(&way_back.unwrap()["scud ".len()..]);
    assert_eq!(preview["status"], "success", "{message}: {preview:#}");
    // So is a new root.
    assert!(message.contains(&format!("`scud env rebuild {first}`")));
    let done = shell.change(found[0].1.strip_prefix("scud ").unwrap());
    let receipt = &done["payload"]["receipt"];
    assert_eq!(receipt["outcome"]["state"], "succeeded", "{done:#}");
    let id = receipt["operationId"].as_str().unwrap();
    let report = shell.ask(&format!("inspect {id}"));
    assert_eq!(report["payload"]["repairs"], receipt["repairs"]);
    assert_eq!(receipt["repairs"].as_array().unwrap().len(), 1);
    assert_eq!(shell.found(), []);
}

#[test]
fn a_root_that_is_gone_is_one_finding_whatever_else_is_wrong_with_it() {
    let shell = Shell::with_updates();
    let [first, _] = shell.turns();
    *shell.world().accident.write().unwrap() = Some(Accident::Killed);
    shell.quietly(&shell.all(""));
    let gone = shell.root(&first);
    shell.runtime.held().containers.remove(&gone);
    let found = shell.found();
    assert_eq!(
        found,
        one("root-missing", &format!("scud env rebuild {first}"))
    );
    shell.follow(&found[0].1);
    // Nobody will ever know how the operation in the old root ended, so it stands in nobody's way.
    assert_eq!(shell.found(), []);
    let line = format!("install jq --env {first}");
    assert_eq!(shell.decide(&line)["status"], "success");
    // Whoever looks for open operations closes it.
    let closed = shell.ask("reconcile");
    let operations = closed["payload"]["operations"].as_array().unwrap();
    assert_eq!(operations.len(), 1, "{closed:#}");
    assert_eq!(operations[0]["outcome"]["state"], "needs-repair");
    assert_eq!(shell.ask("reconcile")["status"], "unchanged");
    assert_eq!(shell.found(), []);
}

#[test]
fn a_checkpoint_that_is_gone_is_found_until_it_is_forgotten() {
    let shell = Shell::with_updates();
    let [first, _] = shell.turns();
    let id = shell.checkpoint_of_update(&first);
    assert_eq!(shell.found(), []);
    // Podman does not say whether it has it.
    shell.runtime.held().fails_at = Some("holds");
    let image = shell.runtime.held().images.keys().next().unwrap().clone();
    let unknown = one(
        "checkpoint-unknown",
        &format!("podman image inspect {image}"),
    );
    assert_eq!(shell.found(), unknown);
    shell.runtime.held().fails_at = None;

    // Somebody has pruned the images.
    shell.runtime.held().images.clear();
    let gone = format!("scud env checkpoint {first} --remove {id}");
    let found = shell.found();
    assert_eq!(found, one("checkpoint-missing", &gone));
    let about = &shell.examined()["payload"]["findings"][0]["environmentId"];
    assert_eq!(*about, first);
    shell.follow(&found[0].1);
    assert_eq!(shell.found(), []);

    // One that is being made, or was cut off, is not something that is gone.
    shell.runtime.held().dies_at = Some("store");
    shell.quietly(&format!("env checkpoint {first}"));
    shell.runtime.held().dies_at = None;
    shell.runtime.held().images.clear();
    assert_eq!(shell.found(), []);
}

#[test]
fn a_root_and_the_checkpoint_that_it_was_made_from_can_both_be_gone() {
    let shell = Shell::with_updates();
    let [first, _] = shell.turns();
    let id = shell.checkpoint_of_update(&first);
    let back = shell.ask(&format!("rollback {id} --yes"));
    assert_eq!(back["status"], "success", "{back:#}");
    let root = shell.root(&first);
    shell.runtime.held().containers.remove(&root);
    let rebuild = one("root-missing", &format!("scud env rebuild {first}"));
    assert_eq!(shell.found(), rebuild);
    // As long as Podman has the checkpoint, the packages are not lost.
    let message = shell.message();
    assert!(
        message.contains(&format!("`scud rollback {id}`")),
        "{message}"
    );
    shell.runtime.held().images.clear();
    let forget = format!("scud env checkpoint {first} --remove {id}");
    let found = shell.found();
    assert_eq!(
        found,
        [one("checkpoint-missing", &forget), rebuild].concat()
    );
    let result = shell.examined();
    let message = result["payload"]["findings"][1]["message"]
        .as_str()
        .unwrap();
    assert!(!message.contains("scud rollback"), "{message}");
    for (_, next) in &found {
        shell.follow(next);
    }
    assert_eq!(shell.found(), []);
}

#[test]
fn an_environment_that_was_never_finished_is_cleaned_up() {
    for (step, state) in [("create", "provisioning"), ("remove", "removing")] {
        let shell = Shell::new();
        shell.create("work");
        let line = match step {
            "create" => "env create half --distro ubuntu --release 24.04",
            _ => "env remove work --yes",
        };
        shell.runtime.held().dies_at = Some(step);
        shell.quietly(line);
        shell.runtime.held().dies_at = None;
        let result = shell.examined();
        let findings = result["payload"]["findings"].as_array().unwrap();
        assert_eq!(findings.len(), 1, "{findings:?}");
        assert_eq!(findings[0]["code"], "environment-not-ready");
        assert!(findings[0]["message"].as_str().unwrap().contains(state));
        shell.follow(findings[0]["next"].as_str().unwrap());
        assert_eq!(shell.found(), [], "{state}");
    }
}

#[test]
fn a_change_of_the_host_stays_open_until_it_is_repaired() {
    let mut shell = Shell::with_updates();
    shell.uid = 0;
    shell.world = None;
    let native = shell.host.lock().unwrap().clone().unwrap();
    // pacman reports success, and one package is not the planned one.
    shell.host_has(
        "installedAfter",
        json!([
            { "name": "jq", "versionRaw": "1.9-1", "arch": "x86_64", "reason": "explicit" }
        ]),
    );
    fs::remove_dir_all(shell.path("user")).unwrap();
    let bad = shell.decide_all();
    assert_eq!(bad["status"], "partial", "{bad:#}");
    assert_eq!(shell.found(), one("needs-repair", "scud repair"));
    let id = &shell.examined()["payload"]["findings"][0]["environmentId"];
    assert_eq!(*id, "native");
    *shell.host.lock().unwrap() = Some(native);
    // A later update leaves a package alone that has the new version already.
    assert_eq!(shell.decide_all()["status"], "success");
    assert_eq!(shell.found(), one("needs-repair", "scud repair"));
    assert_eq!(shell.change("repair")["status"], "success");
    assert_eq!(shell.found(), []);
}

impl Shell {
    fn decide_all(&self) -> Value {
        self.ask(&self.all(""))
    }
}

#[test]
fn a_lock_of_the_host_is_told_from_one_that_was_left() {
    let shell = Shell::with_updates();
    let lock = "/var/lib/pacman/db.lck";
    shell.host_has(
        "examination",
        json!({ "lock": lock, "processes": [41, 42] }),
    );
    let held = one("native-lock-held", "ps -o pid,user,etime,args -p 41,42");
    assert_eq!(shell.found(), held);
    shell.host_has("examination", json!({ "lock": lock }));
    let left = one("native-lock-left", &format!("sudo fuser --verbose {lock}"));
    assert_eq!(shell.found(), left);
    // It says first how to find out whether somebody has it, and names no command to delete it.
    let message = shell.examined()["payload"]["findings"][0]["message"].clone();
    let message = message.as_str().unwrap();
    assert!(message.contains("Only if nothing has it open"), "{message}");
}

#[test]
fn one_full_disk_is_one_finding() {
    let shell = Shell::with_updates();
    let problem = |code: &str| RuntimeProblem {
        code: code.to_owned(),
        message: "there are 5 bytes left".to_owned(),
    };
    shell.runtime.held().storage = Some(shell.path("user"));
    shell.runtime.held().problems = ["storage-bytes-low", "storage-inodes-low"]
        .map(problem)
        .into();
    assert_eq!(shell.found(), one("room-low", "podman system df"));
    // `/proc` has no room at all, like a full disk.
    shell.runtime.held().problems.clear();
    shell.host_has("examination", json!({ "places": ["/proc", "/proc/1"] }));
    assert_eq!(shell.found(), one("room-low", "sudo pacman -Sc"));
    // Nobody can measure what is below a file.
    let place = "/proc/version/packages";
    shell.host_has("examination", json!({ "places": [place] }));
    assert_eq!(
        shell.found(),
        one("room-unknown", &format!("df -h {place}"))
    );
    assert_eq!(code(&shell.examined()), "insufficient-evidence");
}

#[test]
fn what_cannot_be_looked_at_is_a_finding_and_never_silence() {
    // The file of an operation is damaged, and the runtime does not answer.
    let shell = Shell::with_updates();
    let mut records = files(shell.path("user-operations")).into_keys();
    let damaged = records
        .find(|path| path.to_string_lossy().ends_with("-1.json"))
        .unwrap();
    fs::write(&damaged, "{").unwrap();
    shell.runtime.held().is_silent = true;
    shell.runtime.held().problems = vec![RuntimeProblem {
        code: "runtime-missing".to_owned(),
        message: "Podman is not installed".to_owned(),
    }];
    let path = damaged.display();
    let aside = format!("mv --no-clobber '{path}' '{path}'.unreadable");
    assert_eq!(
        shell.found(),
        [
            one("record-unreadable", &aside),
            one("runtime-not-ready", "scud env doctor")
        ]
        .concat()
    );
    fs::rename(&damaged, shell.path("aside")).unwrap();
    shell.runtime.held().problems.clear();
    shell.runtime.held().is_silent = false;
    assert_eq!(shell.found(), []);

    // One root whose state has no meaning for Scud.
    let [first, _] = shell.turns();
    let root = shell.root(&first);
    let state = |state: &str| {
        shell.runtime.held().containers.get_mut(&root).unwrap().1 = state.to_owned();
    };
    state("stopping");
    assert_eq!(
        shell.found(),
        one("root-unknown", &format!("podman inspect {root}"))
    );
    state("exited");

    // The host's package manager does not answer.
    shell.host_has("failure", json!("unavailable"));
    assert_eq!(shell.found(), one("native-unreadable", "scud list"));
    shell.host_has("failure", Value::Null);

    // Each of Scud's other records.
    for name in [
        "user-operations/../intents.json",
        "home/exports/registry.json",
    ] {
        let path = shell.path(name);
        let good = fs::read(&path).ok();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "{").unwrap();
        let found = shell.found();
        // In this test, the host and the user have one record of who asked for packages.
        assert!(!found.is_empty() && found.iter().all(|(code, _)| code == "record-unreadable"));
        match good {
            Some(good) => fs::write(&path, good).unwrap(),
            None => fs::remove_file(&path).unwrap(),
        }
    }
    let inventory = shell.path(&format!("state/inventory/{first}.json"));
    fs::create_dir_all(inventory.parent().unwrap()).unwrap();
    fs::write(&inventory, "{").unwrap();
    assert_eq!(shell.found()[0].0, "record-unreadable");
    fs::remove_file(&inventory).unwrap();
}

#[test]
fn a_registry_that_cannot_be_read_is_one_finding() {
    let mut shell = Shell::with_updates();
    shell.world = None;
    fs::write(shell.path("user/registry.json"), "{").unwrap();
    let found = one("record-unreadable", "podman ps --all --filter name=scud-");
    assert_eq!(shell.found(), found);
}
