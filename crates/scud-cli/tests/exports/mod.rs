//! Commands and desktop entries of the host, and who asked for the packages behind them. The
//! files are real, and so are the programs that they lead to. The package manager is not.

mod desktop;
mod intents;
pub mod world;

use std::os::unix::fs::MetadataExt;

use scud_core::EnvironmentState;
use world::Offer;

use super::*;

/// What jq has: one command that writes down how it was started.
fn jq() -> Offer {
    Offer {
        needs: vec!["libjq1"],
        commands: vec![(
            "/usr/bin/jq",
            "#!/bin/sh\nfor word; do printf '%s|' \"$word\"; done > \"$0.arguments\"\n\
             echo $# >> \"$0.arguments\"\nexit 7\n"
                .to_owned(),
        )],
        ..Offer::default()
    }
}

impl Shell {
    /// Two environments of one distribution, and packages for both.
    pub fn with_world() -> Self {
        let mut shell = Self::new();
        let world = World::new(
            shell.path("roots"),
            shell.path("user"),
            shell.uid,
            shell.runtime.clone(),
        );
        world.offer("jq", jq());
        world.offer("libjq1", Offer::default());
        shell.world = Some(world);
        for name in ["work", "play"] {
            assert_eq!(shell.create(name)["status"], "success");
        }
        shell
    }

    pub fn world(&self) -> &World {
        self.world.as_ref().unwrap()
    }

    /// Runs any command with `--json`.
    pub fn ask(&self, line: &str) -> Value {
        let words: Vec<_> = line.split_whitespace().chain(["--json"]).collect();
        self.seconds.fetch_add(1, Relaxed);
        let (end, stdout, _) = self.start(&words, false);
        let result = self.check(&stdout);
        if let End::Status(status) = end {
            assert_eq!(result["status"], status.name());
        }
        result
    }

    pub fn text(&self, line: &str) -> String {
        let words: Vec<_> = line.split_whitespace().collect();
        self.start(&words, false).1
    }

    /// Previews a change and tells Scud to do exactly that.
    pub fn decide(&self, line: &str) -> Value {
        let shown = self.ask(&format!("{line} --dry-run"));
        let payload = &shown["payload"];
        let plan = [&payload["plan"]["id"], &payload["receipt"]["plan"]["id"]];
        let plan = plan.into_iter().find_map(Value::as_str);
        let plan = plan.unwrap_or_else(|| panic!("no plan: {line}: {shown:#}"));
        self.ask(&format!("{line} --plan {plan}"))
    }

    pub fn change(&self, line: &str) -> Value {
        let done = self.decide(line);
        assert_eq!(done["status"], "success", "{line}: {done:#}");
        done
    }

    pub fn environment(&self, name: &str) -> String {
        let found = self.json(&format!("inspect {name}"));
        found["target"]["environmentId"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    pub fn installed(&self, name: &str) -> Vec<String> {
        let listed = self.ask(&format!("list --env {name}"));
        let packages = listed["payload"]["packages"].as_array().unwrap().iter();
        packages
            .map(|package| package["name"].as_str().unwrap().to_owned())
            .collect()
    }

    /// Starts an export as its file does, and returns what it answered.
    fn launch(&self, name: &str, words: &[&str]) -> (End, String) {
        let (end, _, stderr) = self.start(&[&["launch", name, "--"], words].concat(), false);
        (end, stderr)
    }

    /// How the program of a root was started last.
    fn arguments(&self, environment: &str) -> Option<String> {
        let root = format!("{environment}/usr/bin/jq.arguments");
        fs::read_to_string(self.world().directory.join(root)).ok()
    }

    fn starts(&self) -> usize {
        let calls = self.calls();
        calls
            .iter()
            .filter(|call| call.starts_with("start "))
            .count()
    }
}

pub fn code(result: &Value) -> &str {
    let reference = include_str!("../../../../docs/reference/command-line.md");
    let code = result["diagnostics"][0]["code"].as_str().unwrap_or("none");
    let known = code == "none" || reference.contains(&format!("| `{code}` |"));
    assert!(known, "{code} is not documented");
    code
}

fn findings(shell: &Shell, name: &str) -> Vec<(String, String)> {
    let found = shell.ask(&format!("exports {name}"));
    let found = found["payload"]["exports"][0]["findings"]
        .as_array()
        .unwrap();
    let text = |finding: &Value, field: &str| finding[field].as_str().unwrap().to_owned();
    found
        .iter()
        .map(|finding| (text(finding, "code"), text(finding, "repair")))
        .collect()
}

const ALIAS: &str = "jq-ubuntu-24.04";

/// The name says where the program is from, so the host's own command stays what it was.
#[test]
fn a_command_leads_to_one_program_of_one_root() {
    let shell = Shell::with_world();
    let work = shell.environment("work");
    shell.change("install jq --env work");
    let proposed = shell.ask("export jq --env work --dry-run");
    assert_eq!(proposed["payload"]["change"]["effect"], "proposed");
    let bin = shell.places().commands;
    assert!(!bin.exists());

    let made = shell.ask("export jq --env work");
    let export = &made["payload"]["change"]["export"];
    assert_eq!(
        (&made["status"], &export["name"]),
        (&json!("success"), &json!(ALIAS))
    );
    let provider = &export["provider"];
    assert_eq!(provider["environmentId"], work.as_str());
    for (field, expected) in [
        ("generation", json!(1)),
        ("sourceId", json!("ubuntu")),
        ("package", json!("jq")),
        ("versionRaw", json!("1.0-1")),
    ] {
        assert_eq!(provider[field], expected, "{field}");
    }
    let file = bin.join(ALIAS);
    let written = fs::read_to_string(&file).unwrap();
    assert_eq!(
        fs::metadata(&file).unwrap().permissions().mode() & 0o777,
        0o755
    );
    assert_eq!(
        fs::read_dir(&bin).unwrap().count(),
        1,
        "nothing else was written"
    );
    assert_eq!(shell.ask("export jq --env work")["status"], "unchanged");

    // The file hands every argument on, and names nothing but the export.
    let id = export["id"].as_str().unwrap();
    let scud = shell.places().launcher;
    fs::write(
        &scud,
        "#!/bin/sh\nfor word; do printf '<%s>' \"$word\"; done\n",
    )
    .unwrap();
    fs::set_permissions(&scud, fs::Permissions::from_mode(0o755)).unwrap();
    let odd = [
        "",
        "a  b",
        "$(touch evil)",
        "it's \"x\"",
        "--json",
        "two\nlines",
    ];
    let ran = Command::new(&file).args(odd).output().unwrap();
    let expected: String = odd.iter().map(|word| format!("<{word}>")).collect();
    assert_eq!(
        String::from_utf8(ran.stdout).unwrap(),
        format!("<launch><{id}><-->{expected}")
    );

    // The program gets them too, and its exit code comes back.
    let (end, _) = shell.launch(id, &odd);
    assert_eq!(end, End::Program(7));
    let words: String = odd.iter().map(|word| format!("{word}|")).collect();
    assert_eq!(
        shell.arguments(&work).unwrap(),
        format!("{words}{}\n", odd.len())
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), written);

    // Without the record the file starts nothing.
    shell.ask(&format!("unexport {ALIAS}"));
    assert!(!file.exists());
    shell.calls();
    let (end, message) = shell.launch(id, &["."]);
    assert_eq!(end, End::Program(125));
    assert!(message.contains("export-unknown"), "{message}");
    assert_eq!(shell.starts(), 0);
}

#[test]
fn a_name_has_one_provider_and_others_have_to_choose() {
    let shell = Shell::with_world();
    for environment in ["work", "play"] {
        shell.change(&format!("install jq --env {environment}"));
    }
    shell.ask("export jq --env work");
    let before = shell.ask("exports");
    let taken = shell.ask("export jq --env play");
    assert_eq!(code(&taken), "export-name-taken");
    assert_eq!(shell.ask("exports"), before, "the first claim stays");
    let other = shell.ask("export jq --env play --as jq-play");
    assert_eq!(other["status"], "success");
    let all = shell.ask("exports");
    let providers: Vec<_> = all["payload"]["exports"]
        .as_array()
        .unwrap()
        .iter()
        .map(|export| {
            export["provider"]["environmentId"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect();
    // Sorted by name: `jq-play`, `jq-ubuntu-24.04`.
    assert_eq!(
        providers,
        [shell.environment("play"), shell.environment("work")]
    );
    for (name, environment) in [("jq-play", "play"), (ALIAS, "work")] {
        shell.launch(name, &[environment]);
        let id = shell.environment(environment);
        assert_eq!(shell.arguments(&id).unwrap(), format!("{environment}|1\n"));
    }

    // A file that is not Scud's is never replaced, and neither is a command of the host.
    let places = shell.places();
    let mine = places.commands.join("mine");
    fs::write(&mine, "my own").unwrap();
    let identity = || {
        let found = fs::metadata(&mine).unwrap();
        (found.ino(), found.mtime_nsec(), fs::read(&mine).unwrap())
    };
    let own = identity();
    let occupied = shell.ask("export jq --env work --as mine");
    assert_eq!(code(&occupied), "export-file-exists");
    assert_eq!(identity(), own);
    let host = places.search[1].join("jq");
    fs::create_dir_all(host.parent().unwrap()).unwrap();
    fs::write(&host, "#!/bin/sh\n").unwrap();
    fs::set_permissions(&host, fs::Permissions::from_mode(0o755)).unwrap();
    let shadow = shell.ask("export jq --env work --as jq");
    assert_eq!(code(&shadow), "export-would-shadow");
    assert!(!places.commands.join("jq").exists());
    let chosen = shell.ask("export jq --env work --as jq --override");
    assert_eq!(chosen["status"], "success");
    assert_eq!(fs::read_to_string(&host).unwrap(), "#!/bin/sh\n");
    let id = chosen["payload"]["change"]["export"]["id"].as_str();
    // The last one would be the name of one export and the ID of another.
    for bad in ["../jq", "-jq", "a/b", ".jq", id.unwrap()] {
        let refused = shell.ask(&format!("export jq --env work --as={bad}"));
        assert_eq!(code(&refused), "invalid-identifier", "{bad}");
    }
}

/// Both see a free name, and only one of them gets it.
#[test]
fn of_two_claims_at_once_one_wins() {
    let shell = Shell::with_world();
    let environments = ["work", "play"];
    for environment in environments {
        shell.change(&format!("install jq --env {environment}"));
    }
    for round in 0..20 {
        let name = format!("tool-{round}");
        let claims = thread::scope(|scope| {
            let claims = environments.map(|environment| {
                let line = format!("export jq --env {environment} --as {name}");
                scope.spawn({
                    let shell = &shell;
                    move || shell.ask(&line)
                })
            });
            claims.map(|claim| claim.join().unwrap())
        });
        let won: Vec<_> = claims
            .iter()
            .filter(|one| one["status"] == "success")
            .collect();
        let lost: Vec<_> = claims
            .iter()
            .filter(|one| one["status"] != "success")
            .collect();
        assert_eq!((won.len(), code(lost[0])), (1, "export-name-taken"));
        let kept = shell.ask(&format!("exports {name}"));
        let kept = &kept["payload"]["exports"][0];
        assert_eq!(
            kept["provider"],
            won[0]["payload"]["change"]["export"]["provider"]
        );
        assert_eq!(kept["findings"], json!([]));
        let id = kept["id"].as_str().unwrap();
        let file = fs::read_to_string(shell.places().commands.join(&name)).unwrap();
        assert!(file.contains(id), "the file belongs to the winner");
    }
}

/// Only commands that somebody can start are offered, and one is taken only if it is clear.
#[test]
fn only_the_commands_of_a_package_can_be_exported() {
    let shell = Shell::with_world();
    let script = || "#!/bin/sh\n".to_owned();
    let tools = Offer {
        commands: vec![("/usr/bin/one", script()), ("/usr/bin/two", script())],
        ..Offer::default()
    };
    shell.world().offer("tools", tools);
    for package in ["jq", "tools"] {
        shell.change(&format!("install {package} --env work"));
    }
    let library = shell.ask("export libjq1 --env work");
    assert_eq!(code(&library), "no-entry-point");
    let several = shell.ask("export tools --env work");
    assert_eq!(code(&several), "entry-point-ambiguous");
    let message = several["diagnostics"][0]["message"].as_str().unwrap();
    assert!(
        message.contains("one") && message.contains("two"),
        "{message}"
    );
    let helper = shell.ask("export tools --env work --entry /usr/lib/tools/helper");
    assert_eq!(code(&helper), "no-entry-point");
    assert_eq!(shell.ask("exports")["payload"]["exports"], json!([]));
    let chosen = shell.ask("export tools --env work --entry two");
    let provider = &chosen["payload"]["change"]["export"]["provider"];
    assert!(
        provider["executable"]
            .as_str()
            .unwrap()
            .ends_with("/usr/bin/two")
    );
}

#[test]
fn looking_reports_each_problem_and_writes_nothing() {
    let shell = Shell::with_world();
    shell.change("install jq --env work");
    for name in ["healthy", "missing", "edited"] {
        shell.ask(&format!("export jq --env work --as {name}"));
    }
    let commands = shell.places().commands;
    let written = fs::read(commands.join("missing")).unwrap();
    fs::remove_file(commands.join("missing")).unwrap();
    fs::write(commands.join("edited"), "my own").unwrap();
    shell.calls();
    let expect = |name: &str, code: &str, repair: &str| {
        assert_eq!(
            findings(&shell, name),
            [(code.to_owned(), repair.to_owned())]
        );
    };
    assert!(findings(&shell, "healthy").is_empty());
    expect("missing", "missing-file", "scud exports missing --repair");
    expect("edited", "edited-file", "scud unexport edited");
    assert_eq!(
        fs::read_to_string(commands.join("edited")).unwrap(),
        "my own"
    );
    assert!(!commands.join("missing").exists());
    assert_eq!(shell.starts(), 0);

    shell.ask("exports missing --repair");
    assert_eq!(fs::read(commands.join("missing")).unwrap(), written);
    let edited = shell.ask("exports edited --repair");
    assert_eq!(edited["status"], "unchanged");
    let retired = shell.ask("unexport edited");
    assert_eq!(
        retired["payload"]["change"]["keptFiles"],
        json!([commands.join("edited")])
    );
    assert_eq!(
        fs::read_to_string(commands.join("edited")).unwrap(),
        "my own"
    );
}

/// Whatever somebody puts in the place of a file stays, and no export hangs on it.
#[test]
fn an_export_goes_even_if_its_file_was_replaced() {
    let shell = Shell::with_world();
    shell.change("install jq --env work");
    let commands = shell.places().commands;
    fs::create_dir_all(&commands).unwrap();
    let own = shell.path("home/own");
    fs::write(&own, "my own").unwrap();
    let replace = |name: &str| {
        let made = shell.ask(&format!("export jq --env work --as {name}"));
        assert_eq!(made["status"], "success", "{made:#}");
        let file = commands.join(name);
        fs::remove_file(&file).unwrap();
        match name {
            "link" => std::os::unix::fs::symlink(&own, &file).unwrap(),
            _ => fs::create_dir(&file).unwrap(),
        }
        file
    };
    for name in ["link", "directory"] {
        let file = replace(name);
        let repair = format!("scud unexport {name}");
        assert_eq!(
            findings(&shell, name),
            [("unreadable-file".to_owned(), repair)]
        );
        let repaired = shell.ask(&format!("exports {name} --repair"));
        assert_eq!(repaired["status"], "unchanged");
        let retired = shell.ask(&format!("unexport {name}"));
        assert_eq!(retired["status"], "success", "{retired:#}");
        assert_eq!(retired["payload"]["change"]["keptFiles"], json!([file]));
        assert!(file.symlink_metadata().is_ok());
        let _ = fs::remove_file(&file).or_else(|_| fs::remove_dir(&file));
    }
    // A removal takes the untouched ones along.
    let replaced = [replace("link"), replace("directory")];
    shell.ask("export jq --env work --as untouched");
    let removed = shell.change("remove jq --env work");
    assert_eq!(removed["diagnostics"], json!([]));
    assert_eq!(removed["payload"]["exports"].as_array().unwrap().len(), 3);
    assert_eq!(shell.ask("exports")["payload"]["exports"], json!([]));
    assert!(!commands.join("untouched").exists());
    assert!(replaced.iter().all(|file| file.symlink_metadata().is_ok()));
    assert_eq!(fs::read_to_string(&own).unwrap(), "my own");
}

#[test]
fn an_export_follows_its_program_and_no_other() {
    let shell = Shell::with_world();
    let work = shell.environment("work");
    shell.change("install jq --env work");
    shell.change("install jq --env play");
    shell.ask("export jq --env work");
    let provider = || shell.ask("exports")["payload"]["exports"][0]["provider"].clone();
    let before = provider();

    // An update gives it the new version.
    *shell.world().version.write().unwrap() = "2.0-1".to_owned();
    let updated = shell.change("update --env work");
    assert_eq!(updated["payload"]["exports"][0]["effect"], "updated");
    assert_eq!(provider()["versionRaw"], "2.0-1");
    assert_eq!(provider()["executable"], before["executable"]);

    // A new root does not have the package yet, although the other environment does.
    shell.json("rebuild work");
    assert_eq!(findings(&shell, ALIAS)[0].0, "other-generation");
    let (end, message) = shell.launch(ALIAS, &["lost"]);
    assert_eq!(end, End::Program(125));
    assert!(message.contains("export-disabled"), "{message}");
    assert_eq!(findings(&shell, ALIAS)[0].0, "disabled");
    let play = shell.environment("play");
    assert_eq!(shell.arguments(&play), None, "the namesake was not started");
    shell.change("install jq --env work");
    assert_eq!(provider()["generation"], 2);
    assert!(findings(&shell, ALIAS).is_empty());
    assert_eq!(shell.launch(ALIAS, &["back"]).0, End::Program(7));
    assert_eq!(shell.arguments(&work).unwrap(), "back|1\n");

    // Another package that the new root does not have. Removing this one does not concern it.
    shell.world().offer("other", jq());
    shell.change("install other --env work");
    shell.ask("export other --env work --as other");
    shell.json("rebuild work");
    shell.change("install jq --env work");
    let removed = shell.change("remove jq --env work");
    let effects: Vec<_> = removed["payload"]["exports"]
        .as_array()
        .unwrap()
        .iter()
        .map(|change| (&change["export"]["name"], &change["effect"]))
        .collect();
    let expected = [(ALIAS, "retired"), ("other", "disabled")];
    let expected = expected.map(|(name, effect)| (json!(name), json!(effect)));
    assert_eq!(
        effects,
        expected.each_ref().map(|(name, effect)| (name, effect))
    );
    shell.change("install jq --env work");
    shell.ask("export jq --env work");

    // The package without its program.
    shell.world().offer(
        "jq",
        Offer {
            commands: Vec::new(),
            ..jq()
        },
    );
    *shell.world().version.write().unwrap() = "3.0-1".to_owned();
    let updated = shell.change("update --env work");
    assert_eq!(updated["payload"]["exports"][0]["effect"], "disabled");
    fs::remove_file(
        shell
            .world()
            .directory
            .join(format!("{work}/usr/bin/jq.arguments")),
    )
    .unwrap();
    let (end, message) = shell.launch(ALIAS, &["x"]);
    assert_eq!(end, End::Program(125));
    assert!(message.contains("/usr/bin/jq"), "{message}");
    assert_eq!(
        (shell.arguments(&work), shell.arguments(&play)),
        (None, None)
    );
}

#[test]
fn a_launch_starts_its_root_once_and_only_if_it_is_whole() {
    let shell = Shell::with_world();
    let work = shell.environment("work");
    shell.change("install jq --env work");
    shell.ask("export jq --env work");
    let found = shell.json("inspect work");
    let root = &found["payload"]["environment"]["generations"][0]["root"];
    let root = root.as_str().unwrap().to_owned();
    shell.calls();
    let id = || shell.ask("exports")["payload"]["exports"][0]["provider"].clone();
    let idle = id();
    shell.launch(ALIAS, &["idle"]);
    assert_eq!(shell.starts(), 1);
    // Somebody uses it already.
    shell.runtime.held().containers.get_mut(&root).unwrap().1 = "running".to_owned();
    shell.calls();
    shell.launch(ALIAS, &["running"]);
    assert_eq!(shell.starts(), 0);
    assert_eq!(id(), idle);
    assert_eq!(shell.arguments(&work).unwrap(), "running|1\n");
    shell.runtime.held().containers.get_mut(&root).unwrap().1 = "exited".to_owned();

    let registry = EnvironmentRegistry::new(shell.path("user"), Owner::User { uid: 1000 }, "test");
    let target = shell.json("inspect work")["target"].clone();
    let lock = registry
        .claim(&serde_json::from_value(target).unwrap())
        .unwrap();
    for state in [EnvironmentState::Updating, EnvironmentState::NeedsRepair] {
        registry.advance(&lock, state).unwrap();
    }
    drop(lock);
    shell.calls();
    let (end, message) = shell.launch(ALIAS, &["broken"]);
    assert_eq!(end, End::Program(125));
    assert!(message.contains("environment-not-ready"), "{message}");
    assert_eq!(shell.starts(), 0);
    assert_eq!(shell.arguments(&work).unwrap(), "running|1\n");
}

#[test]
fn an_export_that_did_not_work_is_tried_again_alone() {
    let shell = Shell::with_world();
    let commands = shell.places().commands;
    fs::create_dir_all(&commands).unwrap();
    fs::write(commands.join("tool"), "my own").unwrap();
    let done = shell.decide("install jq --env work --export --as tool");
    assert_eq!(
        (&done["status"], code(&done)),
        (&json!("partial"), "export-pending")
    );
    assert_eq!(done["payload"]["receipt"]["outcome"]["state"], "succeeded");
    assert_eq!(done["payload"]["exports"][0]["effect"], "pending");
    assert_eq!(shell.installed("work"), ["dpkg", "jq", "libjq1"]);
    assert_eq!(findings(&shell, "tool")[0].0, "pending");
    assert_eq!(shell.launch("tool", &["x"]).0, End::Program(125));

    let applied = || {
        shell
            .world()
            .applied
            .load(std::sync::atomic::Ordering::Relaxed)
    };
    let before = applied();
    let again = shell.ask("export jq --env work --as tool-2");
    assert_eq!(again["status"], "success");
    assert_eq!(applied(), before, "nothing was installed again");
    assert_eq!(fs::read_to_string(commands.join("tool")).unwrap(), "my own");
    let all = shell.ask("exports");
    let all = all["payload"]["exports"].as_array().unwrap();
    assert_eq!((all.len(), &all[0]["name"]), (1, &json!("tool-2")));
    assert_eq!(all[0]["id"], done["payload"]["exports"][0]["export"]["id"]);
    assert_eq!(shell.launch("tool-2", &["x"]).0, End::Program(7));
}
