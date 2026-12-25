//! Which environment a package of a configured source goes into, and how a missing one is made.
//! The source is a signed one of this test, read by the real `curl` and `gpgv`.

mod requests;

use scud_core::{Digest, EnvironmentState};

use super::*;

const ID: &str = "ubuntu-24.04";
const LINE: &str = "install ubuntu-24.04:jq";

impl Shell {
    /// A configured, approved and fetched source with the jq that every root of the stand-in has.
    fn with_source(names: &[&str]) -> Self {
        let mut shell = Self::new();
        // Only what belongs to the user can be shared, and here that is whoever runs the tests.
        shell.uid = fs::metadata(shell.directory.path()).unwrap().uid();
        let world = World::new(
            shell.path("roots"),
            shell.path("user"),
            shell.uid,
            shell.runtime.clone(),
        );
        world.offer("jq", Default::default());
        shell.world = Some(world);

        let keyring = shell.path("public.gpg");
        shell.list_version("1.0-1");
        *shell.world().keys.write().unwrap() = Some(Digest::of_file(&keyring).unwrap());
        let settings = format!(
            "schema = 1\n[[sources]]\nid = \"{ID}\"\necosystem = \"apt\"\n\
             distribution = \"ubuntu\"\nrelease = \"24.04\"\nsuite = \"noble\"\n\
             origin = \"Ubuntu\"\narch = \"amd64\"\nrepositories = [\"main\"]\n\
             mirrors = [\"file://{}\"]\nkeyring = \"{}\"\nmax_age_days = 9999\n",
            shell.path("mirror").display(),
            keyring.display()
        );
        fs::write(shell.path("system.toml"), settings).unwrap();
        let review = shell.ask(&format!("sources approve {ID}"));
        let revision = review["payload"]["review"]["policyRevision"].as_str();
        let approve = format!("sources approve {ID} --policy {}", revision.unwrap());
        assert_eq!(shell.ask(&approve)["status"], "success");
        let fetched = shell.ask(&format!("sources refresh --source {ID}"));
        assert_eq!(fetched["status"], "success", "{fetched:#}");
        for name in names {
            assert_eq!(shell.create(name)["status"], "success");
        }
        shell.calls();
        shell
    }

    /// Makes the mirror offer this version. The keys stay the same.
    fn list_version(&self, version: &str) {
        let release = self.path("mirror/dists/noble");
        let pages = release.join("main/binary-amd64");
        fs::create_dir_all(&pages).unwrap();
        let listed = format!(
            "Package: jq\nVersion: {version}\nArchitecture: amd64\nFilename: jq.deb\nSHA256: {}\n\
             Description: jq\n\n",
            Digest::of("jq")
        );
        fs::write(pages.join("Packages"), listed).unwrap();
        // `Packages.gz` is what Scud fetches, and its digest is in the signed file.
        let script = r#"set -e
            gzip -nf main/binary-amd64/Packages
            file=main/binary-amd64/Packages.gz
            printf '%s\n' 'Origin: Ubuntu' 'Suite: noble' 'Codename: noble' 'Version: 24.04' \
                'Date: Thu, 25 Apr 2024 15:10:33 UTC' 'Architectures: amd64' 'SHA256:' \
                " $(sha256sum < $file | cut -d ' ' -f 1) $(stat -c %s $file) $file" > Release
            sign() { gpg --batch --yes --quiet --pinentry-mode loopback --passphrase '' "$@"; }
            test -e "$1" || sign --quick-gen-key 'Test <test@invalid>' ed25519 sign never
            sign --output "$1" --export
            sign --output InRelease --clearsign Release
            gpgconf --kill all"#;
        let home = self.path("gnupg");
        fs::create_dir_all(&home).unwrap();
        fs::set_permissions(&home, fs::Permissions::from_mode(0o700)).unwrap();
        let done = Command::new("/bin/sh")
            .args(["-c", script, "sh"])
            .arg(self.path("public.gpg"))
            .current_dir(&release)
            .env("GNUPGHOME", &home)
            .output()
            .unwrap();
        let errors = String::from_utf8_lossy(&done.stderr);
        assert!(done.status.success(), "{errors}");
    }

    fn registry(&self) -> EnvironmentRegistry {
        EnvironmentRegistry::new(self.path("user"), Owner::User { uid: self.uid }, "test")
    }

    /// The names of the environments with every reason against each.
    fn misfits(result: &Value) -> Vec<(String, Vec<String>)> {
        let fits = result["payload"]["routing"]["environments"].as_array();
        let text = |value: &Value| value.as_str().unwrap().to_owned();
        fits.unwrap()
            .iter()
            .map(|fit| {
                let reasons = fit["misfits"].as_array().unwrap().iter();
                (text(&fit["name"]), reasons.map(text).collect())
            })
            .collect()
    }
}

fn code(result: &Value) -> &str {
    result["diagnostics"][0]["code"].as_str().unwrap()
}

fn misfits_of<const N: usize>(expected: [(&str, &[&str]); N]) -> Vec<(String, Vec<String>)> {
    let owned = |words: &[&str]| words.iter().map(|word| (*word).to_owned()).collect();
    let rows = expected.map(|(name, reasons)| (name.to_owned(), owned(reasons)));
    rows.into()
}

#[test]
fn only_a_ready_root_that_reaches_nothing_more_is_taken_by_itself() {
    let shell = Shell::with_source(&["work", "broken"]);
    let project = shell.path("home/code/app");
    fs::create_dir_all(&project).unwrap();
    let project = fs::canonicalize(project).unwrap();
    let wide = format!(
        "create wide --distro ubuntu --release 24.04 --yes --share project={}",
        project.display()
    );
    assert_eq!(shell.json(&wide)["status"], "success");
    let registry = shell.registry();
    let id = shell.environment("broken").parse().unwrap();
    let snapshot = registry.read().unwrap();
    let view = snapshot.views().into_iter();
    let mut view = view.filter(|view| view.environment.environment_id == id);
    let lock = registry.claim(&view.next().unwrap().identity()).unwrap();
    for state in [EnvironmentState::Updating, EnvironmentState::NeedsRepair] {
        registry.advance(&lock, state).unwrap();
    }
    drop(lock);

    let shown = shell.ask(&format!("{LINE} --dry-run"));
    assert_eq!(
        Shell::misfits(&shown),
        misfits_of([
            ("work", &[]),
            ("broken", &["unfinished"]),
            ("wide", &["access"])
        ])
    );
    let target = &shown["payload"]["plan"]["target"];
    assert_eq!(target["environmentId"], shell.environment("work"));
    assert_eq!(target["generation"], 1);
    // Naming it accepts what it reaches, and never that it is not finished.
    let named = shell.ask(&format!("{LINE} --dry-run --env wide"));
    let target = &named["payload"]["plan"]["target"];
    assert_eq!(target["environmentId"], shell.environment("wide"));
    let refused = shell.ask(&format!("{LINE} --dry-run --env broken"));
    assert_eq!(code(&refused), "environment-unfit");

    // Without the one that fits, nothing takes its place.
    shell.json("remove work --yes");
    shell.calls();
    let pending = shell.ask(&format!("{LINE} --dry-run"));
    assert_eq!(code(&pending), "environment-required");
    assert_eq!(
        Shell::misfits(&pending),
        misfits_of([("broken", &["unfinished"]), ("wide", &["access"])])
    );
    let text = shell.text(&format!("{LINE} --dry-run"));
    assert!(
        text.contains("some of your directories; `--env` takes it all the same"),
        "{text}"
    );
    // Other keys are no reason to stop somebody who names the environment.
    shell.json("remove wide --yes");
    shell.create("work");
    *shell.world().keys.write().unwrap() = Some(Digest::of("other keys"));
    let other = shell.ask(&format!("{LINE} --dry-run"));
    assert_eq!(
        Shell::misfits(&other),
        misfits_of([("broken", &["unfinished", "keys"]), ("work", &["keys"])])
    );
    assert_eq!(code(&other), "environment-required");
    assert_eq!(shell.world().applied.load(Relaxed), 0);
}

#[test]
fn a_plan_belongs_to_the_generation_that_it_showed() {
    let shell = Shell::with_source(&["work"]);
    let line = format!("{LINE} --env work");
    let plan = shell.ask(&format!("{line} --dry-run"))["payload"]["plan"].clone();
    assert_eq!(plan["target"]["generation"], 1);
    assert_eq!(shell.json("rebuild work")["status"], "success");
    let old = format!("{line} --plan {}", plan["id"].as_str().unwrap());
    let stale = shell.ask(&old);
    assert_eq!(code(&stale), "stale-plan");
    assert_eq!(shell.world().applied.load(Relaxed), 0);
    let done = shell.change(&line);
    let target = &done["payload"]["receipt"]["plan"]["target"];
    assert_eq!(target["generation"], 2);
    assert_eq!(target["environmentId"], plan["target"]["environmentId"]);
}

#[test]
fn a_missing_environment_is_shown_and_only_made_when_somebody_accepts_it() {
    let mut shell = Shell::with_source(&[]);
    let pending = shell.ask(&format!("{LINE} --dry-run"));
    let preview = &pending["payload"]["pending"];
    let proposal = &preview["proposal"];
    let image = &serde_json::from_str::<Value>(IMAGES).unwrap()["images"][0];
    assert_eq!(proposal["name"], "ubuntu-24.04");
    assert_eq!(proposal["ownerUid"], shell.uid);
    assert_eq!(proposal["image"]["indexDigest"], image["indexDigest"]);
    let reached = proposal["access"].as_array().unwrap().iter();
    assert!(reached.map(|row| &row["added"]).all(|added| added == false));
    assert_eq!(preview["solved"], false);
    let text = shell.text(&format!("{LINE} --dry-run"));
    let id = proposal["id"].as_str().unwrap().to_owned();
    assert!(text.contains(&format!("--new-env {id}")), "{text}");
    // The same question again has the same answer, and "no" is none that makes something.
    let again = shell.ask(LINE);
    assert_eq!(again["payload"]["pending"], *preview);
    shell.answer = Some(false);
    let (end, _, errors) = shell.start(&LINE.split(' ').collect::<Vec<_>>(), true);
    assert_eq!(end, End::Status(Status::Rejected), "{errors}");
    let asked = shell.asked.lock().unwrap().clone();
    assert!(asked.contains("Make this environment?"), "{asked}");
    shell.answer = None;
    assert_eq!(shell.calls(), Vec::<String>::new());
    assert_eq!(shell.registry().read().unwrap().revision(), 0);

    // Only this proposal, and only for the scope that it is about.
    let accept = format!("{LINE} --new-env {id}");
    for wrong in [
        format!("{LINE} --new-env new-{}", "0".repeat(32)),
        format!("{LINE} --new-env other"),
    ] {
        assert_eq!(code(&shell.ask(&wrong)), "stale-proposal", "{wrong}");
    }
    let system = shell.ask(&format!("{accept} --scope system"));
    assert_eq!(code(&system), "missing-capability");
    assert_eq!(shell.registry().read().unwrap().revision(), 0);

    let made = shell.ask(&accept);
    let environment = shell.environment("ubuntu-24.04");
    assert_eq!(made["payload"]["routing"]["created"], environment);
    let plan = &made["payload"]["plan"];
    assert_eq!(plan["target"]["environmentId"], environment);
    // The package has a plan of its own, which nobody has approved yet.
    assert_eq!(shell.world().applied.load(Relaxed), 0);
    let joined = shell.ask(&accept);
    assert_eq!(joined["payload"]["routing"]["created"], Value::Null);
    assert_eq!(joined["payload"]["plan"]["id"], plan["id"]);
    let done = shell.change(LINE);
    assert_eq!(done["target"]["environmentId"], environment);

    // It is not made a second time, and a new one is another proposal.
    shell.json("remove ubuntu-24.04 --yes");
    assert_eq!(code(&shell.ask(&accept)), "stale-proposal");
    let next = shell.ask(&format!("{LINE} --dry-run"));
    assert_ne!(next["payload"]["pending"]["proposal"]["id"], id);
}

#[test]
fn whoever_accepts_one_proposal_at_once_gets_one_environment() {
    let shell = Shell::with_source(&[]);
    let pending = shell.ask(&format!("{LINE} --dry-run"));
    let id = &pending["payload"]["pending"]["proposal"]["id"];
    let accept = format!("{LINE} --new-env {}", id.as_str().unwrap());
    let system = format!("{accept} --scope system");
    let lines = [&accept, &accept, &system, &accept];
    let results = thread::scope(|scope| {
        let ask = |line: &String| {
            let (shell, line) = (&shell, line.clone());
            scope.spawn(move || shell.ask(&line))
        };
        lines.map(ask).map(|job| job.join().unwrap())
    });
    let environment = shell.environment("ubuntu-24.04");
    let made = |result: &&Value| result["payload"]["routing"]["created"] == *environment;
    assert_eq!(results.iter().filter(made).count(), 1, "{results:#?}");
    for (line, result) in lines.into_iter().zip(&results) {
        if *line == system {
            assert_eq!(code(result), "missing-capability");
            continue;
        }
        let target = &result["payload"]["plan"]["target"];
        assert_eq!(target["environmentId"], environment, "{result:#}");
    }
    let calls = shell.calls();
    let created = calls.iter().filter(|call| call.starts_with("create "));
    assert_eq!(created.count(), 1, "{calls:?}");
    assert_eq!(shell.registry().read().unwrap().views().len(), 1);
}

#[test]
fn a_person_is_asked_about_the_environment_and_then_about_the_package() {
    let mut shell = Shell::with_source(&[]);
    shell.answer = Some(true);
    let (end, text, errors) = shell.start(&LINE.split(' ').collect::<Vec<_>>(), true);
    assert_eq!(end, End::Status(Status::Success), "{errors}");
    assert!(text.contains("jq") && text.contains("succeeded"), "{text}");
    // The last question was the one about the package.
    let asked = shell.asked.lock().unwrap().clone();
    assert!(asked.contains("Apply this plan?"), "{asked}");
    assert_eq!(shell.world().applied.load(Relaxed), 1);
    assert_eq!(shell.installed("ubuntu-24.04"), ["dpkg", "jq"]);
}
