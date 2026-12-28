//! `scud inspect`: what somebody else may read of an operation. A marker in every place of the
//! record that can hold text says what is shown, so a new field is found here.

use std::collections::BTreeSet;

use super::*;

const MARKER: &str = "marker0042";

impl Shell {
    /// One operation that needs repair, in an environment that shares a directory.
    fn with_record() -> (Self, String) {
        let mut shell = Self::with_world();
        shell.uid = fs::metadata(shell.directory.path()).unwrap().uid();
        fs::remove_dir_all(shell.path("user")).unwrap();
        let world = World::new(
            shell.path("roots"),
            shell.path("user"),
            shell.uid,
            shell.runtime.clone(),
        );
        world.offer("jq", Default::default());
        shell.world = Some(world);
        let project = shell.path(&format!("home/{MARKER}"));
        fs::create_dir_all(&project).unwrap();
        let project = fs::canonicalize(project).unwrap();
        let created = shell.json(&format!(
            "create {MARKER} --distro ubuntu --release 24.04 --yes --share project={}",
            project.display()
        ));
        assert_eq!(created["status"], "success", "{created:#}");
        let line = format!("install jq --env {MARKER} --for project:{MARKER} --request {MARKER}");
        *shell.world().accident.write().unwrap() = Some(Accident::Failed);
        let done = shell.decide(&line);
        assert_eq!(done["status"], "partial", "{done:#}");
        let id = &done["payload"]["receipt"]["operationId"];
        (shell, id.as_str().unwrap().to_owned())
    }

    /// Has the repositories offer this version of every package.
    fn offers(&self, version: &str) {
        version.clone_into(&mut self.world().version.write().unwrap());
    }

    fn record_of(&self, id: &str) -> PathBuf {
        self.path(&format!("user-operations/{id}.json"))
    }

    /// Everything that `scud inspect` prints about an operation, as text and as JSON.
    fn printed(&self, id: &str, options: &str) -> String {
        let line = format!("inspect {id} {options}");
        format!("{}{}", self.text(&line), self.ask(&line))
    }
}

/// The path of every text in a value, such as `/plan/actions/0/name`.
fn texts(value: &Value, path: &str, found: &mut Vec<String>) {
    match value {
        Value::String(_) => found.push(path.to_owned()),
        Value::Array(all) => {
            for (index, one) in all.iter().enumerate() {
                texts(one, &format!("{path}/{index}"), found);
            }
        }
        Value::Object(fields) => {
            for (name, one) in fields {
                texts(one, &format!("{path}/{}", name.replace('/', "~1")), found);
            }
        }
        _ => {}
    }
}

/// Puts a marker in one place after the other, and returns the places from which it is shown.
fn shown(shell: &Shell, id: &str, file: PathBuf, within: &str) -> BTreeSet<String> {
    let good: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    let mut places = Vec::new();
    texts(good.pointer(within).unwrap(), within, &mut places);
    let mut shown = BTreeSet::new();
    let mut read = 0;
    for place in places {
        let mut marked = good.clone();
        let text = marked.pointer_mut(&place).unwrap();
        // Something else than the marker that the record has anyway.
        *text = json!("other0042");
        fs::write(&file, marked.to_string()).unwrap();
        // Not every marker is what the schema expects there.
        let result = shell.text(&format!("inspect {id} --json"));
        if serde_json::from_str::<Value>(&result).unwrap()["status"] != "success" {
            // A digest, a state or an ID that belongs to others takes no such text.
            continue;
        }
        read += 1;
        let printed = result + &shell.text(&format!("inspect {id}"));
        if printed.contains("other0042") {
            let name = place.strip_prefix(within).unwrap();
            // The number in a list does not matter.
            let name: Vec<_> = name
                .split('/')
                .map(|part| {
                    if part.parse::<usize>().is_ok() {
                        "*"
                    } else {
                        part
                    }
                })
                .collect();
            shown.insert(name.join("/"));
        }
    }
    fs::write(&file, good.to_string()).unwrap();
    assert!(read > 10, "only {read} places took the marker");
    shown
}

#[test]
fn a_record_shows_only_what_was_chosen() {
    let (shell, id) = Shell::with_record();
    // Everything that a plan and a report can have besides.
    let file = shell.record_of(&id);
    let mut record: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    let receipt = &mut record["receipt"];
    let plan = &mut receipt["plan"];
    plan["inputs"]["authority"] = json!({
        "apt": "2.8.3", "dpkg": "1.22.6", "configuration": "digest", "root": "scud-root"
    });
    plan["blockers"] = json!([{ "code": "held", "message": "text" }]);
    plan["remarks"] = json!(["text"]);
    plan["actions"][0]["beforeVersionRaw"] = json!("0.9-1");
    plan["trust"] =
        json!([{ "repository": "noble", "checks": ["text"], "signatureRequired": true }]);
    plan["leftovers"] = json!({ "unneeded": ["old"], "keptConfiguration": ["/etc/old"] });
    plan["impact"]["cached"] = json!(["jq"]);
    plan["impact"]["installedChangeRaw"] = json!("+1 MiB");
    plan["impact"]["services"] = json!(["service"]);
    plan["indexes"] = json!([
        { "sourceId": "ubuntu", "repository": "noble", "publishedAt": "2026-12-15T04:13:58Z" }
    ]);
    receipt["recovery"] = json!({
        "kind": "checkpoint", "id": "checkpoint", "excluded": ["/home", "/projects/x"], "bytes": 1,
        "problems": ["text"]
    });
    receipt["repairs"] = json!(["operation"]);
    receipt["completion"]["failedSteps"] = json!(["text"]);
    receipt["completion"]["newConfiguration"] = json!(["/etc/new"]);
    receipt["outcome"]["changes"][0]["after"]["incomplete"] = json!("unpacked");
    fs::write(&file, record.to_string()).unwrap();

    let from_record = shown(&shell, &id, file, "/receipt");
    let expected = [
        "/approval/approvedAt",
        "/events/*/at",
        "/events/*/authority/revision",
        "/outcome/changes/*/after/arch",
        "/outcome/changes/*/after/name",
        "/outcome/changes/*/after/versionRaw",
        "/outcome/observedAt",
        "/plan/actions/*/afterVersionRaw",
        "/plan/actions/*/arch",
        "/plan/actions/*/beforeVersionRaw",
        "/plan/actions/*/name",
        "/plan/inputs/authority/apt",
        "/plan/inputs/authority/dpkg",
        // Only the name in it, which is a package.
        "/plan/package",
        "/plan/target/backend",
        "/recovery/id",
        "/repairs/*",
        "/startedAt",
    ];
    // Exactly the names and versions of packages, and what Scud itself writes down.
    assert_eq!(
        from_record.iter().map(String::as_str).collect::<Vec<_>>(),
        expected
    );

    let from_registry = shown(
        &shell,
        &id,
        shell.path("user/registry.json"),
        "/environments/0/generations/0",
    );
    let expected = ["/arch", "/distribution", "/release"];
    assert_eq!(
        from_registry.iter().map(String::as_str).collect::<Vec<_>>(),
        expected
    );
}

#[test]
fn an_operation_of_the_host_shows_no_more_than_one_of_an_environment() {
    let mut shell = Shell::with_updates();
    shell.uid = 0;
    shell.world = None;
    fs::remove_dir_all(shell.path("user")).unwrap();
    // One package is not the planned one, and pacman and its hooks have said something.
    shell.host_has(
        "installedAfter",
        json!([{ "name": "jq", "versionRaw": "1.9-1", "arch": "x86_64", "reason": "explicit" }]),
    );
    let done = shell.ask(&shell.all(&format!("--request {MARKER}")));
    assert_eq!(done["status"], "partial", "{done:#}");
    let receipt = &done["payload"]["roots"][0]["payload"]["receipt"];
    let id = receipt["operationId"].as_str().unwrap();
    let file = shell.path(&format!("operations/{id}.json"));
    let mut record: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    let receipt = &mut record["receipt"];
    let plan = &mut receipt["plan"];
    plan["target"]["name"] = json!(MARKER);
    plan["inputs"]["authority"] = json!({ "pacman": "7.1.0-1", "configurationSha256": MARKER });
    plan["remarks"] = json!([MARKER]);
    plan["blockers"] = json!([{ "code": "conflict", "message": format!("/home/{MARKER}/x") }]);
    plan["leftovers"] =
        json!({ "unneeded": [MARKER], "keptConfiguration": [format!("/{MARKER}")] });
    receipt["completion"]["messages"] = json!([format!("hook: wrote /home/{MARKER}/x")]);
    receipt["completion"]["failedSteps"] = json!([MARKER]);
    receipt["completion"]["newConfiguration"] = json!([format!("/etc/{MARKER}.pacnew")]);
    receipt["outcome"]["problems"] = json!([MARKER]);
    fs::write(&file, record.to_string()).unwrap();

    assert!(shell.text(&format!("history {id} --json")).contains(MARKER));
    let printed = shell.printed(id, "");
    assert!(!printed.contains(MARKER), "{printed}");
    let inspected = shell.ask(&format!("inspect {id}"))["payload"].clone();
    assert_eq!(inspected["outcome"]["state"], "needs-repair");
    assert_eq!(inspected["findings"], json!(["needs-repair"]));
    assert_eq!(inspected["plan"]["actions"][0]["after"], "2.0-1");
    let from_record = shown(&shell, id, file, "/receipt");
    let expected = [
        "/approval/approvedAt",
        "/events/*/at",
        "/events/*/authority/revision",
        "/outcome/changes/*/after/arch",
        "/outcome/changes/*/after/name",
        "/outcome/changes/*/after/versionRaw",
        "/outcome/changes/*/before/versionRaw",
        "/outcome/observedAt",
        "/plan/actions/*/afterVersionRaw",
        "/plan/actions/*/arch",
        "/plan/actions/*/beforeVersionRaw",
        "/plan/actions/*/name",
        "/plan/inputs/authority/pacman",
        "/plan/target/backend",
        "/startedAt",
    ];
    assert_eq!(
        from_record.iter().map(String::as_str).collect::<Vec<_>>(),
        expected
    );
}

#[test]
fn names_and_paths_are_left_out_and_counted() {
    let (shell, id) = Shell::with_record();
    // The root gets its packages from a mirror with a private address.
    let registry = shell.path("user/registry.json");
    let mut record: Value = serde_json::from_slice(&fs::read(&registry).unwrap()).unwrap();
    record["environments"][0]["generations"][0]["repositories"] = json!([{
        "uri": format!("https://{MARKER}:{MARKER}@mirror.example/{MARKER}/"),
        "suites": [MARKER],
        "components": ["main"],
        "signedBy": format!("/etc/{MARKER}.gpg"),
    }]);
    fs::write(&registry, record.to_string()).unwrap();
    let printed = shell.printed(&id, "");
    assert!(!printed.contains(MARKER), "{printed}");
    let home = shell.path("home").display().to_string();
    assert!(!printed.contains(&home), "{printed}");
    // The complete record still has all of it.
    let history = shell.ask(&format!("history {id}")).to_string();
    assert!(history.matches(MARKER).count() >= 4, "{history}");

    let inspected = shell.ask(&format!("inspect {id}"))["payload"].clone();
    assert_eq!(inspected["operationId"], *id);
    assert_eq!(inspected["plan"]["package"], "jq");
    assert_eq!(inspected["plan"]["actions"][0]["after"], "1.0-1");
    assert_eq!(inspected["outcome"]["state"], "needs-repair");
    assert_eq!(inspected["findings"], json!(["needs-repair"]));
    assert_eq!(inspected["place"]["system"]["release"], "24.04");
    assert_eq!(inspected["reportedSuccess"], false);
    assert_eq!(inspected["messages"], Value::Null);
    let states: Vec<_> = inspected["history"].as_array().unwrap().iter().collect();
    assert_eq!(
        (states.len(), &states[0]["seconds"], &states[1]["seconds"]),
        (5, &Value::Null, &json!(0))
    );
    let left_out = &inspected["leftOut"];
    // The name of the environment is that of the project too.
    for (kind, least) in [
        ("names", 2),
        ("users", 1),
        ("requests", 1),
        ("paths", 2),
        ("addresses", 1),
        ("messages", 2),
    ] {
        assert!(
            left_out[kind].as_u64().unwrap() >= least,
            "{kind}: {left_out}"
        );
    }
    assert!(
        shell
            .text(&format!("inspect {id}"))
            .contains("read this before you pass it on")
    );
    let absent = shell.ask("inspect absent");
    assert_eq!(code(&absent), "unknown-operation");
    // Another record that cannot be read may be the one.
    fs::write(shell.path("user-operations/20200101T000000Z-1.json"), "{").unwrap();
    assert_eq!(code(&shell.ask("inspect absent")), "journal-unusable");
    assert_eq!(shell.ask(&format!("inspect {id}"))["status"], "success");
}

#[test]
fn a_checkpoint_is_shown_with_what_became_of_it() {
    let shell = Shell::with_updates();
    shell.offers("1.5-1");
    let first = shell.change("update --env work")["payload"]["receipt"].clone();
    let id = first["operationId"].as_str().unwrap();
    let is_now = |now: &str, text: &str| {
        let shown = shell.ask(&format!("inspect {id}"))["payload"]["recovery"].clone();
        let expected = json!({
            "kind": "checkpoint", "id": first["recovery"]["id"], "bytes": 3_000_000, "now": now
        });
        assert_eq!(shown, expected);
        let printed = shell.text(&format!("inspect {id}"));
        let line = format!(
            "  way back: checkpoint {} of 3 MiB, {text}\n",
            first["recovery"]["id"].as_str().unwrap()
        );
        assert!(printed.contains(&line), "{printed}");
    };
    is_now("kept", "which is still there");
    shell.runtime.held().fails_at = Some("holds");
    is_now(
        "unknown",
        "and nobody could find out whether it is still there",
    );
    shell.runtime.held().fails_at = None;
    let images = std::mem::take(&mut shell.runtime.held().images);
    is_now("missing", "which Podman does not have any more");
    let findings = shell.ask(&format!("inspect {id}"))["payload"]["findings"].clone();
    assert_eq!(findings, json!(["checkpoint-missing"]));
    shell.runtime.held().images = images;

    // The next update has a checkpoint of its own.
    shell.offers("2.0-1");
    let second = shell.change("update --no-checkpoint --env work")["payload"]["receipt"].clone();
    is_now("kept", "which is still there");
    let line = format!("inspect {}", second["operationId"].as_str().unwrap());
    assert_eq!(
        shell.ask(&line)["payload"]["recovery"],
        json!({"kind": "none", "reason": "declined"})
    );
    let text = shell.text(&line);
    assert!(
        text.contains("  no way back: no checkpoint was taken"),
        "{text}"
    );
    shell.offers("2.5-1");
    shell.change("update --env work");
    is_now(
        "removed",
        "which was removed since, or a newer one took its place",
    );
}

#[test]
fn free_text_is_shown_only_on_demand_and_without_what_is_known() {
    let (shell, id) = Shell::with_record();
    let file = shell.record_of(&id);
    let mut record: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    let home = shell.path("home");
    let project = fs::canonicalize(home.join(MARKER)).unwrap();
    record["receipt"]["completion"]["messages"] = json!([
        format!("postinst: wrote {}/notes.txt, and more", project.display()),
        format!("postinst: read '{}/{MARKER}.conf'", home.display()),
        format!("postinst: /projects/{MARKER}/src and /home/{MARKER}/x"),
        format!(
            "Get:1 https://{MARKER}:{MARKER}@mirror.example/{MARKER}/jq.deb?key={MARKER} [1 kB]"
        ),
        "hello from-the-script",
    ]);
    fs::write(&file, record.to_string()).unwrap();
    assert!(!shell.printed(&id, "").contains("from-the-script"));
    let text = shell.text(&format!("inspect {id} --messages"));
    assert!(!text.contains(MARKER), "{text}");
    for line in [
        "  message: postinst: wrote [shared directory], and more",
        "  message: postinst: read '[home]'",
        "  message: postinst: [shared directory] and [home]",
        "  message: Get:1 https://[...]@mirror.example/[...] [1 kB]",
        "  message: hello from-the-script",
    ] {
        assert!(text.lines().any(|found| found == line), "{line}\n{text}");
    }
    assert!(text.contains("Scripts can print anything"), "{text}");

    // The directories are still known when the environment is gone.
    let line = format!("inspect {id} --messages");
    let shown = |line: &str| {
        let payload = shell.ask(line)["payload"].clone();
        (payload["messages"].clone(), payload["leftOut"].clone())
    };
    let before = shown(&line);
    let removed = shell.json(&format!("remove {MARKER} --yes"));
    assert_eq!(removed["status"], "success", "{removed:#}");
    assert_eq!(shown(&line), before);
    // Without them, nothing is promised about the messages.
    let registry = shell.path("user/registry.json");
    let mut record: Value = serde_json::from_slice(&fs::read(&registry).unwrap()).unwrap();
    record["environments"] = json!([]);
    record["names"] = json!({});
    for (broken, expected) in [
        ("{".to_owned(), "environment-record-unusable"),
        (record.to_string(), "target-not-configured"),
    ] {
        fs::write(&registry, broken).unwrap();
        assert_eq!(code(&shell.ask(&line)), expected);
        assert_eq!(shell.ask(&format!("inspect {id}"))["status"], "success");
    }
}
