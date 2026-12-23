//! Configured sources, against repositories that each test signs itself. `curl`, `gpg` and `gpgv`
//! are the real ones, sometimes behind a script that counts or delays them.

mod install;
mod rpm;

use std::{
    fmt::Write as _,
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, Instant, UNIX_EPOCH},
};

use scud_core::{Digest, Timestamp};
use serde_json::{Value, json};

use super::*;

const DAY: u64 = 86_400;

/// A signing key with a keyring of its own.
struct Key {
    home: TempDir,
}

impl Key {
    fn new() -> Self {
        let key = Self {
            home: tempfile::tempdir().unwrap(),
        };
        key.gpg(&[
            "--quick-gen-key",
            "Test <test@invalid>",
            "ed25519",
            "sign",
            "never",
        ]);
        key.gpg(&["--output", key.keyring().to_str().unwrap(), "--export"]);
        key
    }

    fn keyring(&self) -> PathBuf {
        self.home.path().join("public.gpg")
    }

    fn gpg(&self, arguments: &[&str]) {
        let status = Command::new("gpg")
            .env("GNUPGHOME", self.home.path())
            .args(["--batch", "--yes", "--quiet", "--pinentry-mode", "loopback"])
            .args(["--passphrase", ""])
            .args(arguments)
            .stderr(Stdio::null())
            .status();
        assert!(status.unwrap().success(), "gpg {arguments:?}");
    }
}

impl Drop for Key {
    fn drop(&mut self) {
        let _ = Command::new("gpgconf")
            .env("GNUPGHOME", self.home.path())
            .args(["--kill", "all"])
            .status();
    }
}

/// What a repository publishes. Each test changes what it is about.
#[derive(Clone)]
struct Published {
    origin: &'static str,
    suite: &'static str,
    codename: &'static str,
    version: &'static str,
    arch: &'static str,
    /// In days after 2020-01-01.
    date: u64,
    valid_until: Option<u64>,
    pages: Vec<(&'static str, String)>,
}

/// The fixtures are from this day on. The shell's clock is far later.
const EPOCH: u64 = 1_577_836_800;

fn package(name: &str, version: &str, more: &str) -> String {
    format!(
        "Package: {name}\nVersion: {version}\nArchitecture: amd64\nFilename: pool/{name}.deb\n\
         SHA256: {}\nDescription: The {name} tool\n{more}\n",
        Digest::of(format!("{name} {version}")),
    )
}

fn noble() -> Published {
    Published {
        origin: "Ubuntu",
        suite: "noble",
        codename: "noble",
        version: "24.04",
        arch: "amd64",
        date: 100,
        valid_until: None,
        pages: vec![(
            "main",
            package("jq", "1.7.1-3build1", "Size: 65538\nInstalled-Size: 112\n")
                + &package("jq-doc", "1.7.1-3build1", ""),
        )],
    }
}

fn gzip(text: &str, file: &Path) {
    let mut gzip = Command::new("gzip")
        .arg("-n")
        .stdin(Stdio::piped())
        .stdout(fs::File::create(file).unwrap())
        .spawn()
        .unwrap();
    let mut input = gzip.stdin.take().unwrap();
    input.write_all(text.as_bytes()).unwrap();
    drop(input);
    assert!(gzip.wait().unwrap().success());
}

impl Published {
    fn publish(&self, mirror: &Path, key: &Key) {
        let release = mirror.join("dists").join(self.suite);
        let date = |days: u64| {
            let time = UNIX_EPOCH + Duration::from_secs(EPOCH + days * DAY);
            httpdate::fmt_http_date(time).replace("GMT", "UTC")
        };
        let mut text = format!(
            "Origin: {}\nSuite: {}\nCodename: {}\nVersion: {}\nDate: {}\nArchitectures: {} all\n",
            self.origin,
            self.suite,
            self.codename,
            self.version,
            date(self.date),
            self.arch
        );
        if let Some(days) = self.valid_until {
            writeln!(text, "Valid-Until: {}", date(days)).unwrap();
        }
        text += "SHA256:\n";
        for (repository, page) in &self.pages {
            let directory = release.join(format!("{repository}/binary-{}", self.arch));
            fs::create_dir_all(&directory).unwrap();
            let file = directory.join("Packages.gz");
            gzip(page, &file);
            writeln!(
                text,
                " {} {} {repository}/binary-{}/Packages.gz",
                Digest::of_file(&file).unwrap(),
                fs::metadata(&file).unwrap().len(),
                self.arch
            )
            .unwrap();
        }
        let plain = release.join("Release");
        fs::write(&plain, text).unwrap();
        let signed = release.join("InRelease");
        key.gpg(&[
            "--output",
            signed.to_str().unwrap(),
            "--clearsign",
            plain.to_str().unwrap(),
        ]);
    }
}

/// One `[[sources]]` table for the release that `published` describes.
fn table(id: &str, published: &Published, mirrors: &[&Path], key: &Key) -> String {
    let mirrors: Vec<_> = mirrors
        .iter()
        .map(|path| format!("file://{}", path.display()))
        .collect();
    let repositories: Vec<_> = published.pages.iter().map(|(name, _)| name).collect();
    format!(
        "[[sources]]\nid = {id:?}\necosystem = \"apt\"\ndistribution = \"ubuntu\"\n\
         release = {:?}\nsuite = {:?}\norigin = {:?}\narch = {:?}\nrepositories = {repositories:?}\n\
         mirrors = {mirrors:?}\nkeyring = {:?}\n",
        published.version,
        published.suite,
        published.origin,
        published.arch,
        key.keyring(),
    )
}

impl Shell {
    fn mirror(&self, name: &str) -> PathBuf {
        self.directory.path().join("mirrors").join(name)
    }

    fn configure(&self, tables: &[String]) {
        let text = format!("schema = 1\n{}", tables.concat());
        fs::write(self.settings("user.toml"), text).unwrap();
    }

    fn approve(&self, id: &str) {
        let review = self.json(&format!("sources approve {id}"));
        let revision = review["payload"]["review"]["policyRevision"].clone();
        let revision = revision.as_str().unwrap();
        let approved = self.json(&format!("sources approve {id} --policy {revision}"));
        assert_eq!(approved["payload"]["review"]["approved"], true);
    }

    /// One published, configured, approved and fetched source.
    fn with_source(id: &str, published: &Published) -> (Self, Key) {
        let (shell, key) = (Self::new(), Key::new());
        published.publish(&shell.mirror(id), &key);
        shell.configure(&[table(id, published, &[&shell.mirror(id)], &key)]);
        shell.approve(id);
        let refreshed = shell.json(&format!("sources refresh --source {id}"));
        assert_eq!(refreshed["status"], "success", "{refreshed}");
        (shell, key)
    }

    fn source(&self, id: &str) -> Value {
        let sources = self.json("sources list")["payload"]["sources"].clone();
        let mut sources = sources.as_array().unwrap().clone().into_iter();
        sources.find(|source| source["sourceId"] == id).unwrap()
    }

    fn found(&self, line: &str) -> Vec<String> {
        let result = self.json(line);
        names(&result["payload"]["candidates"])
    }

    /// Puts scripts in front of the programs. `curl` runs `before` first.
    fn wrap_curl(&mut self, before: &str) {
        self.programs = self.directory.path().join("programs");
        fs::create_dir_all(&self.programs).unwrap();
        for name in ["curl", "gpgv", "gpg"] {
            let path = self.programs.join(name);
            let log = self.directory.path().join("programs.log");
            let before = if name == "curl" { before } else { "" };
            // `$address` is the last argument.
            let script = format!(
                "#!/bin/sh\nfor address; do :; done\necho \"start {name} $address\" >> {log}\n\
                 {before}\n/usr/bin/env -i HOME=/ PATH=/usr/local/bin:/usr/bin {name} \"$@\"\n\
                 status=$?\necho \"end {name}\" >> {log}\nexit $status\n",
                log = log.display()
            );
            fs::write(&path, script).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    fn started(&self) -> Vec<String> {
        let log = fs::read_to_string(self.directory.path().join("programs.log"));
        let log = log.unwrap_or_default();
        log.lines().map(str::to_owned).collect()
    }
}

/// `ubuntu-24.04:main/jq 1.7.1-3build1`
fn names(candidates: &Value) -> Vec<String> {
    let candidates = candidates.as_array().unwrap().iter();
    candidates
        .map(|found| {
            let text = |field: &str| found[field].as_str().unwrap().to_owned();
            format!(
                "{}:{}/{} {}",
                text("sourceId"),
                text("repository"),
                text("name"),
                text("versionRaw")
            )
        })
        .collect()
}

/// The codes of all diagnostics. Each one has to be in the reference.
fn codes(result: &Value) -> Vec<&str> {
    let reference = include_str!("../../../../docs/reference/command-line.md");
    let diagnostics = result["diagnostics"].as_array().unwrap().iter();
    let codes: Vec<_> = diagnostics.map(|d| d["code"].as_str().unwrap()).collect();
    for code in &codes {
        assert!(
            reference.contains(&format!("| `{code}` |")),
            "{code} is not documented"
        );
    }
    codes
}

/// The same text as a version of two authorities stays two packages, and what a source does not
/// say stays unknown.
#[test]
fn equal_names_of_two_authorities_stay_apart() {
    let mut published = noble();
    // The same version text as the fixture's `arch:extra/jq`.
    published.pages[0].1 = package("jq", "1.7.1-2", "Installed-Size: many\n");
    let (shell, _key) = Shell::with_source("ubuntu-24.04", &published);
    let result = shell.json("search jq");
    let candidates = &result["payload"]["candidates"];
    assert_eq!(
        names(candidates),
        [
            "arch:extra/jq 1.7.1-2",
            "aur:aur/jq-git 1.8.r12-1",
            "ubuntu-24.04:main/jq 1.7.1-2"
        ]
    );
    let (native, foreign) = (&candidates[0], &candidates[2]);
    for (field, one, other) in [
        ("ecosystem", json!("synthetic"), json!("apt")),
        ("distribution", Value::Null, json!("ubuntu")),
        ("release", Value::Null, json!("24.04")),
        // Each keeps its own spelling of the same CPU.
        ("arch", json!("x86_64"), json!("amd64")),
        ("cpu", json!("x86_64"), json!("x86_64")),
        ("environments", json!(["native"]), json!([])),
    ] {
        assert_eq!((&native[field], &foreign[field]), (&one, &other), "{field}");
    }
    // Being installed belongs to an environment. The candidate that never was has none.
    assert_eq!(native["installed"][0]["environmentId"], "native");
    assert_eq!(foreign["installed"], json!([]));

    let detail = shell.json("info ubuntu-24.04:jq")["payload"]["package"].clone();
    for unknown in [
        "licenses",
        "downloadSizeRaw",
        "installedSizeRaw",
        "url",
        "redistributable",
    ] {
        assert_eq!(detail[unknown], Value::Null, "{unknown}");
    }
    assert_eq!(detail["raw"]["adapter"], "apt");
    assert_eq!(detail["raw"]["format"], "deb822-1");
    assert_eq!(detail["raw"]["text"], published.pages[0].1.trim_end());
    let digest = Digest::of("jq 1.7.1-2");
    assert_eq!(detail["artifactSha256"], digest.as_str());
    let plain = shell.run("info ubuntu-24.04:jq").stdout;
    assert!(plain.contains("  licenses: unknown\n"), "{plain}");

    // The name alone is no choice between them.
    let several = shell.json("info jq");
    assert_eq!(codes(&several), ["package-ambiguous"]);
}

/// One candidate can be installed in several environments, and each of them is another package.
#[test]
fn one_candidate_has_an_instance_in_each_environment() {
    let mut fixture: Value = serde_json::from_str(include_str!("../fixtures/lab.json")).unwrap();
    let installed = |version: &str| json!([{ "name": "jq", "versionRaw": version, "arch": "amd64", "reason": "explicit" }]);
    fixture["environments"][1]["installed"] = installed("1.7.1-3ubuntu0.24.04.1");
    fixture["environments"][2]["installed"] = installed("1.7.1-3build1");
    let shell = |fixture: &Value| Shell {
        backend: SyntheticBackend::from_json(&fixture.to_string()).unwrap(),
        ..Shell::new()
    };
    // `offline` serves the same source and does not answer, so the state is not known.
    let one = shell(&fixture).json("search ubuntu:jq --env guest");
    assert_eq!(one["payload"]["candidates"][0]["installed"], Value::Null);
    let only = shell(&fixture).json("search ubuntu:jq --env guest --installed");
    assert_eq!(only["payload"]["candidates"], json!([]));
    assert_eq!(codes(&only), ["insufficient-evidence"]);

    fixture["environments"][2]["failure"] = Value::Null;
    let both = shell(&fixture).json("search ubuntu:jq --env guest --installed");
    let candidates = both["payload"]["candidates"].as_array().unwrap();
    assert_eq!(candidates.len(), 1);
    let instances = candidates[0]["installed"].as_array().unwrap();
    let instances: Vec<_> = instances
        .iter()
        .map(|found| (found["environmentId"].clone(), found["versionRaw"].clone()))
        .collect();
    assert_eq!(
        instances,
        [
            (json!("guest"), json!("1.7.1-3ubuntu0.24.04.1")),
            (json!("offline"), json!("1.7.1-3build1"))
        ]
    );
}

#[test]
fn a_version_is_compared_by_the_rules_of_its_own_source() {
    let mut published = noble();
    published.pages[0].1 = package("jq", "1.10-1", "") + &package("jq-old", "1.9~rc1-1", "");
    let (shell, _key) = Shell::with_source("ubuntu-24.04", &published);
    assert_eq!(
        shell.found("search ubuntu-24.04:jq>1.9-1"),
        ["ubuntu-24.04:main/jq 1.10-1"]
    );
    assert_eq!(
        shell.found("search ubuntu-24.04:jq<1.9"),
        ["ubuntu-24.04:main/jq-old 1.9~rc1-1"]
    );
    for line in [
        "search jq>=1.7",
        "info jq>=1.7",
        "install jq>=1.7 --dry-run",
    ] {
        let mixed = shell.json(line);
        assert_eq!(codes(&mixed), ["version-incomparable"], "{line}");
        assert_eq!(mixed["payload"], Value::Null);
    }
    // One environment is one package system.
    assert_eq!(
        shell.found("search arch:jq>=1.7"),
        ["arch:extra/jq 1.7.1-2"]
    );
}

#[test]
fn filters_all_apply_before_the_result_is_cut_into_pages() {
    let mut published = noble();
    let tools = |count: usize| -> String {
        (0..count)
            .map(|number| package(&format!("tool-{number}"), "1-1", ""))
            .collect()
    };
    published.pages = vec![("main", tools(5)), ("universe", tools(2))];
    let (shell, key) = Shell::with_source("ubuntu-24.04", &published);
    let mut arm = noble();
    (arm.arch, arm.pages) = ("arm64", vec![("main", String::new())]);
    arm.pages[0].1 = package("tool-9", "1-1", "").replace("amd64", "arm64")
        + &package("tool-data", "1-1", "").replace("amd64", "all");
    arm.publish(&shell.mirror("arm"), &key);
    shell.configure(&[
        table(
            "ubuntu-24.04",
            &published,
            &[&shell.mirror("ubuntu-24.04")],
            &key,
        ),
        table("ubuntu-arm", &arm, &[&shell.mirror("arm")], &key),
    ]);
    shell.approve("ubuntu-arm");
    shell.json("sources refresh --source ubuntu-arm");

    let all = shell.found("search tool");
    assert_eq!(all.len(), 9);
    let filtered = "search tool --source ubuntu-24.04 --source ubuntu-arm --arch x86_64";
    let expected: Vec<_> = all
        .iter()
        .filter(|name| !name.contains("tool-9"))
        .cloned()
        .collect();
    let mut pages = Vec::new();
    for offset in [0, 3, 6, 9] {
        let page = shell.json(&format!("{filtered} --limit 3 --offset {offset}"));
        assert_eq!(page["payload"]["total"], 8);
        pages.extend(names(&page["payload"]["candidates"]));
    }
    assert_eq!(pages, expected);
    assert_eq!(shell.found("search tool --arch arm64").len(), 2);
    assert_eq!(shell.found("search ubuntu-24.04:universe/tool").len(), 2);
    // Every filter has to hold, so this is empty and not one of the two.
    assert_eq!(shell.found("search tool --installed"), [""; 0]);
    assert_eq!(
        shell.found("search jq --installed"),
        ["arch:extra/jq 1.7.1-2"]
    );
    for (line, code) in [
        ("search arch:tool --source ubuntu-arm", "invalid-arguments"),
        ("search tool --source fedora", "unknown-source"),
    ] {
        assert_eq!(codes(&shell.json(line)), [code], "{line}");
    }
    // The page says that there is more.
    let plain = shell.run("search tool --limit 1").stdout;
    assert!(plain.contains("1 of 9 matches"), "{plain}");
}

#[test]
fn nothing_is_asked_of_a_source_before_exactly_its_policy_is_approved() {
    let (mut shell, key) = (Shell::new(), Key::new());
    shell.wrap_curl("");
    let mut published = noble();
    let tables: Vec<_> = ["vendor-a", "vendor-b"]
        .iter()
        .map(|id| {
            published.publish(&shell.mirror(id), &key);
            table(id, &published, &[&shell.mirror(id)], &key)
        })
        .collect();
    shell.configure(&tables);
    let refused = shell.json("sources refresh --source vendor-a");
    assert_eq!(refused["status"], "unauthorized");
    assert_eq!(codes(&refused), ["source-not-approved"]);
    assert_eq!(shell.started(), [""; 0]);

    // A look at it approves nothing, and neither does a no or another revision.
    let review = shell.json("sources approve vendor-a")["payload"]["review"].clone();
    assert_eq!(review["policy"]["suite"], "noble");
    assert_eq!(review["keys"].as_array().unwrap().len(), 1);
    let unasked = shell.run("sources approve vendor-a");
    assert_eq!(unasked.status, Status::Rejected);
    assert!(unasked.stdout.contains("Nothing was approved."));
    shell.answer = Some(false);
    let declined = shell.run("sources approve vendor-a");
    assert!(declined.stderr.contains("error[not-approved]"));
    let asked = shell.asked.borrow().clone();
    let key_text = review["keys"][0].as_str().unwrap();
    assert!(
        asked.contains(key_text) && asked.contains("suite noble"),
        "{asked}"
    );
    let other = shell.json(&format!(
        "sources approve vendor-a --policy {}",
        "0".repeat(64)
    ));
    assert_eq!(codes(&other), ["source-policy-changed"]);
    assert_eq!(shell.source("vendor-a")["trust"], "not-approved");

    shell.answer = Some(true);
    assert_eq!(
        shell.run("sources approve vendor-a").status,
        Status::Success
    );
    let source = shell.source("vendor-a");
    assert_eq!(source["trust"], "approved");
    assert_eq!(source["policyRevision"], review["policyRevision"]);
    assert_eq!(source["approval"]["actorUid"], 0);
    assert_eq!(source["approval"]["approvedAt"], "2026-12-23T04:26:40Z");
    assert_eq!(source["approval"]["policy"], review["policy"]);
    assert_eq!(shell.source("vendor-b")["trust"], "not-approved");
    // The rest of a refresh works, and the sibling is still nobody's choice.
    let refreshed = shell.json("sources refresh --source vendor-a --source vendor-b");
    assert_eq!(refreshed["status"], "partial");
    assert_eq!(codes(&refreshed), ["source-not-approved"]);
    assert_eq!(shell.found("search jq --source vendor-a").len(), 2);
    let sibling = shell.json("search vendor-b:jq");
    assert_eq!(sibling["payload"]["candidates"], json!([]));
    assert_eq!(
        codes(&sibling),
        ["source-not-approved", "insufficient-evidence"]
    );
    let started = shell.started();
    assert!(started.iter().any(|line| line.contains("vendor-a")));
    assert!(!started.iter().any(|line| line.contains("vendor-b")));

    // Another repository of the same source is another policy.
    published.pages.push(("universe", package("yq", "3-1", "")));
    published.publish(&shell.mirror("vendor-a"), &key);
    shell.configure(&[table(
        "vendor-a",
        &published,
        &[&shell.mirror("vendor-a")],
        &key,
    )]);
    assert_eq!(shell.source("vendor-a")["trust"], "changed");
}

#[test]
fn an_id_belongs_to_one_authority() {
    let (shell, key) = (Shell::new(), Key::new());
    let ubuntu = noble();
    let debian = Published {
        origin: "Debian",
        suite: "bookworm",
        version: "12",
        ..noble()
    };
    let mirror = shell.mirror("one");
    let one = table("vendor", &ubuntu, &[&mirror], &key);
    let other = table("vendor", &debian, &[&mirror], &key);

    shell.configure(&[one.clone(), other.clone()]);
    let twice = shell.json("sources list");
    assert_eq!(codes(&twice), ["settings-invalid"]);

    // A user cannot give a source of the system another meaning, or take the ID of a native one.
    fs::write(shell.settings("system.toml"), format!("schema = 1\n{one}")).unwrap();
    shell.configure(&[other]);
    let own = table("arch", &ubuntu, &[&mirror], &key);
    for tables in [None, Some(own)] {
        if let Some(own) = tables {
            fs::remove_file(shell.settings("system.toml")).unwrap();
            shell.configure(&[own]);
        }
        for line in [
            "sources list",
            "search jq",
            "sources refresh",
            "install jq --dry-run",
        ] {
            assert_eq!(codes(&shell.json(line)), ["source-id-reused"], "{line}");
        }
    }
    // The same source in both files is one source.
    fs::write(shell.settings("system.toml"), format!("schema = 1\n{one}")).unwrap();
    shell.configure(std::slice::from_ref(&one));
    assert_eq!(shell.source("vendor")["trust"], "not-approved");
    let configured = shell.json("settings")["payload"]["configuredSources"].clone();
    assert_eq!(configured.as_array().unwrap().len(), 1);
    assert_eq!(configured[0]["configuredBy"]["layer"], "system");

    for (part, instead) in [
        ("file:///", "ftp://"),
        ("file:///", "https://name:password@"),
        ("suite = \"noble\"", "suite = \"../noble\""),
        ("\"apt\"", "\"rpm\""),
        ("suite = \"noble\"\n", ""),
        ("\"apt\"", "\"pacman\""),
        ("keyring = \"/", "keyring = \""),
        ("repositories = [\"main\"]", "repositories = []"),
    ] {
        shell.configure(&[one.replacen(part, instead, 1)]);
        assert_eq!(
            codes(&shell.json("sources list")),
            ["settings-invalid"],
            "{instead}"
        );
    }
}

/// Every refusal names its reason, and the set of before stays in use.
#[test]
fn only_complete_and_current_metadata_of_the_right_release_replaces_a_set() {
    let first = noble();
    let (shell, key) = Shell::with_source("ubuntu-24.04", &first);
    let mirror = shell.mirror("ubuntu-24.04");
    let release = mirror.join("dists/noble");
    let before = shell.source("ubuntu-24.04");
    let now = (shell.now - EPOCH) / DAY;
    let newer = || {
        let mut newer = noble();
        newer.date = 200;
        newer.pages[0].1 = package("jq", "9-1", "");
        newer
    };
    let publish = |change: fn(&mut Published)| {
        let mut published = newer();
        change(&mut published);
        published.publish(&mirror, &key);
    };
    let truncate = |name: &str| {
        let path = release.join(name);
        let contents = fs::read(&path).unwrap();
        fs::write(&path, &contents[..contents.len() - 20]).unwrap();
    };
    let cases: [(&str, &dyn Fn()); 11] = [
        ("source-signature-invalid", &|| {
            newer().publish(&mirror, &Key::new())
        }),
        ("source-signature-invalid", &|| {
            publish(|_| {});
            let signed = release.join("InRelease");
            let text = fs::read_to_string(&signed).unwrap();
            fs::write(&signed, text.replace("Origin: Ubuntu", "Origin: Another")).unwrap();
        }),
        ("source-wrong-release", &|| publish(|p| p.origin = "Debian")),
        ("source-wrong-release", &|| publish(|p| p.version = "22.04")),
        ("source-wrong-release", &|| {
            // The updates of the release, served as the release itself.
            publish(|p| p.suite = "noble-updates");
            let other = mirror.join("dists/noble-updates");
            fs::copy(other.join("InRelease"), release.join("InRelease")).unwrap();
        }),
        ("source-metadata-expired", &|| {
            publish(|p| p.valid_until = Some(300))
        }),
        ("source-mirror-lags", &|| publish(|p| p.date = 99)),
        ("source-metadata-incomplete", &|| {
            publish(|_| {});
            truncate("main/binary-amd64/Packages.gz");
        }),
        ("source-metadata-incomplete", &|| {
            publish(|p| p.pages[0].1 += "Package: broken\nVersion: 1-1\n");
        }),
        ("source-identity-collision", &|| {
            publish(|p| {
                let digest = "0".repeat(64);
                let real = Digest::of("jq 9-1").to_string();
                p.pages[0].1 += &package("jq", "9-1", "").replace(&real, &digest);
            });
        }),
        ("source-unavailable", &|| {
            fs::remove_file(release.join("InRelease")).unwrap()
        }),
    ];
    for (code, publish) in cases {
        publish();
        let failed = shell.json("sources refresh --source ubuntu-24.04");
        assert_eq!(codes(&failed), [code], "{failed}");
        let source = shell.source("ubuntu-24.04");
        assert_eq!(source["snapshot"], before["snapshot"], "{code}");
        assert_eq!(source["freshness"], "retained");
        assert_eq!(shell.found("search ubuntu-24.04:jq").len(), 2, "{code}");
    }

    let repeated = || {
        let mut published = newer();
        published.valid_until = Some(now + 1);
        let page = published.pages[0].1.clone();
        published.pages[0].1 += &page;
        published
    };
    repeated().publish(&mirror, &key);
    let refreshed = shell.json("sources refresh --source ubuntu-24.04");
    assert_eq!(refreshed["status"], "success");
    let snapshot = &refreshed["payload"]["sources"][0]["snapshot"];
    assert_eq!(
        (&snapshot["records"], &snapshot["repeated"]),
        (&json!(1), &json!(1))
    );
    assert_eq!(
        shell.found("search ubuntu-24.04:jq"),
        ["ubuntu-24.04:main/jq 9-1"]
    );
    // One set is left, and nothing of the failed ones.
    let left = fs::read_dir(shell.settings("data/sources/ubuntu-24.04")).unwrap();
    let left = left.filter(|entry| entry.as_ref().unwrap().path().is_dir());
    assert_eq!(left.count(), 1);
}

/// The same signed file is still published, so only another copy of it can repair the set.
#[test]
fn a_changed_set_on_disk_is_not_believed_and_a_refresh_repairs_it() {
    let (shell, _key) = Shell::with_source("ubuntu-24.04", &noble());
    let set = || {
        let entries = fs::read_dir(shell.settings("data/sources/ubuntu-24.04")).unwrap();
        let mut paths = entries.map(|entry| entry.unwrap().path());
        paths.find(|path| path.is_dir()).unwrap()
    };
    let damages: [(&str, &dyn Fn()); 3] = [
        ("source-metadata-incomplete", &|| {
            fs::write(set().join("list-0.gz"), "").unwrap()
        }),
        ("source-record-unusable", &|| {
            fs::remove_file(set().join("list-0.gz")).unwrap()
        }),
        ("source-record-unusable", &|| {
            fs::remove_dir_all(set()).unwrap()
        }),
    ];
    for (code, damage) in damages {
        damage();
        assert_eq!(shell.source("ubuntu-24.04")["freshness"], "unavailable");
        let listed = shell.run("sources list").stdout;
        assert!(listed.contains("changed on the disk"), "{listed}");
        let result = shell.json("search ubuntu-24.04:jq");
        assert_eq!(result["payload"]["candidates"], json!([]));
        assert_eq!(codes(&result), [code, "insufficient-evidence"]);

        let refreshed = shell.json("sources refresh --source ubuntu-24.04");
        assert_eq!(refreshed["status"], "success", "{refreshed}");
        assert_eq!(shell.source("ubuntu-24.04")["freshness"], "fetched");
        assert_eq!(shell.found("search ubuntu-24.04:jq").len(), 2);
    }
}

/// An older list is refused only if the same keys signed a newer one for the same suite.
#[test]
fn dates_are_compared_within_one_authority() {
    let updates = Published {
        suite: "noble-updates",
        date: 200,
        ..noble()
    };
    let (shell, key) = Shell::with_source("vendor", &updates);
    let mirror = shell.mirror("vendor");
    let refresh = |published: &Published, key: &Key| {
        published.publish(&mirror, key);
        shell.configure(&[table("vendor", published, &[&mirror], key)]);
        shell.approve("vendor");
        let result = shell.json("sources refresh --source vendor");
        codes(&result).first().map(|code| (*code).to_owned())
    };
    let lags = Some("source-mirror-lags".to_owned());
    assert_eq!(refresh(&noble(), &key), None, "another suite");
    // Neither the suite between nor other repositories make the older list newer.
    let mut older = updates.clone();
    older.date = 150;
    assert_eq!(refresh(&older, &key), lags);
    older.pages.push(("universe", package("yq", "3-1", "")));
    assert_eq!(refresh(&older, &key), lags);
    assert_eq!(refresh(&older, &Key::new()), None, "another key");
}

/// Otherwise no real list could ever take its place.
#[test]
fn metadata_from_the_future_is_refused() {
    let (mut shell, key) = Shell::with_source("vendor", &noble());
    let mut ahead = noble();
    ahead.date = (shell.now - EPOCH) / DAY + 1;
    ahead.publish(&shell.mirror("vendor"), &key);
    let refused = shell.json("sources refresh --source vendor");
    assert_eq!(codes(&refused), ["source-metadata-not-yet-valid"]);
    // Clocks may differ by a few minutes.
    shell.now = EPOCH + ahead.date * DAY - 200;
    let refreshed = shell.json("sources refresh --source vendor");
    assert_eq!(refreshed["status"], "success", "{refreshed}");
}

#[test]
fn a_mirror_that_hangs_leaves_time_for_the_next_one() {
    let (mut shell, key) = (Shell::new(), Key::new());
    noble().publish(&shell.mirror("second"), &key);
    let mirrors = [&*shell.mirror("hangs"), &shell.mirror("second")];
    shell.configure(&[table("vendor", &noble(), &mirrors, &key) + "timeout_seconds = 4\n"]);
    shell.approve("vendor");
    shell.wrap_curl("case $address in */hangs/*) exec sleep 60 ;; esac");
    let ran = shell.run("sources refresh --source vendor");
    assert_eq!(ran.status, Status::Success, "{}", ran.stderr);
    assert!(
        ran.stderr
            .contains("hangs: the source did not answer in its time"),
        "{}",
        ran.stderr
    );
    assert_eq!(shell.found("search vendor:jq").len(), 2);
}

#[test]
fn each_source_has_a_set_of_its_own() {
    let (first, second) = (noble(), noble());
    let (shell, key) = Shell::with_source("vendor-a", &first);
    second.publish(&shell.mirror("vendor-b"), &key);
    shell.configure(&[
        table("vendor-a", &first, &[&shell.mirror("vendor-a")], &key),
        table("vendor-b", &second, &[&shell.mirror("vendor-b")], &key),
    ]);
    shell.approve("vendor-b");
    shell.json("sources refresh --source vendor-b");
    let other = shell.source("vendor-b");
    let mut newer = noble();
    (newer.date, newer.pages[0].1) = (200, package("jq", "1.8-1", ""));
    newer.publish(&shell.mirror("vendor-a"), &key);
    let before = shell.source("vendor-a");
    assert_eq!(
        shell.json("sources refresh --source vendor-a")["status"],
        "success"
    );
    assert_ne!(shell.source("vendor-a")["snapshot"], before["snapshot"]);
    assert_eq!(shell.source("vendor-b"), other);
    assert_eq!(shell.found("search vendor-b:jq").len(), 2);
    assert_eq!(
        shell.found("search vendor-a:jq"),
        ["vendor-a:main/jq 1.8-1"]
    );
}

/// Three sources and two workers. One source is slower than its time allows.
#[test]
fn a_slow_source_holds_up_nobody_and_is_no_empty_one() {
    let (mut shell, key) = (Shell::new(), Key::new());
    let mut empty = noble();
    empty.pages[0].1 = package("unrelated", "1-1", "").replace(" tool", "");
    let sources = [("slow", noble()), ("quick", noble()), ("empty", empty)];
    let tables: Vec<_> = sources
        .iter()
        .map(|(id, published)| {
            published.publish(&shell.mirror(id), &key);
            let limit = if *id == "slow" { 1 } else { 60 };
            table(id, published, &[&shell.mirror(id)], &key)
                + &format!("timeout_seconds = {limit}\n")
        })
        .collect();
    shell.configure(&tables);
    for (id, _) in &sources {
        shell.approve(id);
    }
    shell.wrap_curl("case $address in */slow/*) exec sleep 60 ;; *) sleep 0.2 ;; esac");
    let begin = Instant::now();
    let refreshed = shell.json("sources refresh --source slow --source quick --source empty");
    assert!(begin.elapsed() < Duration::from_secs(20));
    assert_eq!(refreshed["status"], "partial");
    assert_eq!(codes(&refreshed), ["source-timeout"]);

    let (mut running, mut most) = (0, 0);
    for line in shell.started().iter().filter(|line| line.contains("curl")) {
        // The slow one never writes its end, so it counts until the test is over.
        running += if line.starts_with("start") { 1 } else { -1 };
        most = most.max(running);
    }
    assert_eq!(most, 2, "{:?}", shell.started());

    assert_eq!(shell.found("search quick:jq").len(), 2);
    let none = shell.json("search empty:jq");
    assert_eq!(
        (&none["payload"]["total"], codes(&none)),
        (&json!(0), vec![])
    );
    let unknown = shell.json("search slow:jq");
    assert_eq!(unknown["payload"]["total"], 0);
    assert_eq!(
        codes(&unknown),
        ["source-unavailable", "insufficient-evidence"]
    );
    let attempt = &shell.source("slow")["lastAttempt"];
    assert_eq!(attempt["failure"]["code"], "timeout");
}

#[test]
fn a_failed_attempt_changes_no_age_and_old_metadata_says_so() {
    let (mut shell, _key) = Shell::with_source("ubuntu-24.04", &noble());
    let fetched = "2026-12-23T04:26:40Z";
    fs::rename(shell.mirror("ubuntu-24.04"), shell.mirror("away")).unwrap();
    shell.now += 3 * DAY;
    let failed = shell.json("sources refresh --source ubuntu-24.04");
    assert_eq!(
        (&failed["status"], codes(&failed)),
        (&json!("failed"), vec!["source-unavailable"])
    );
    shell.now += DAY;
    let source = shell.source("ubuntu-24.04");
    assert_eq!(source["freshness"], "retained");
    assert_eq!(source["fetchedAt"], fetched);
    assert_eq!(source["lastAttempt"]["at"], "2026-12-26T04:26:40Z");
    assert_eq!(source["lastAttempt"]["failure"]["code"], "unreachable");
    let found = shell.json("search ubuntu-24.04:jq");
    assert_eq!(found["payload"]["total"], 2);
    assert_eq!(codes(&found), ["source-metadata-old"]);
    let plain = shell.run("sources list").stdout;
    assert!(
        plain.contains(&format!(
            "fetched at {fetched}, kept because a later attempt failed"
        )) && plain.contains("the attempt at 2026-12-26T04:26:40Z failed"),
        "{plain}"
    );

    shell.now += 4 * DAY;
    assert_eq!(shell.source("ubuntu-24.04")["freshness"], "expired");
    let old = shell.run("search ubuntu-24.04:jq");
    assert!(
        old.stderr.contains("too old to say what there is now"),
        "{}",
        old.stderr
    );
    let absent = shell.json("info ubuntu-24.04:absent");
    assert_eq!(codes(&absent), ["insufficient-evidence"]);
}

/// Without a network and without any program, a search still answers from what it has.
#[test]
fn looking_something_up_starts_nothing_and_changes_nothing() {
    let (mut shell, _key) = Shell::with_source("ubuntu-24.04", &noble());
    fs::remove_dir_all(shell.mirror("ubuntu-24.04")).unwrap();
    shell.wrap_curl("exit 7");
    let state = || {
        let files = Command::new("find")
            .arg(shell.directory.path())
            .args(["-printf", "%p %s %T@ %C@\\n"])
            .output();
        String::from_utf8(files.unwrap().stdout).unwrap()
    };
    let before = state();
    let found = shell.json("search ubuntu-24.04:jq");
    assert_eq!(found["payload"]["total"], 2);
    let source = &found["payload"]["sources"][0];
    assert_eq!(source["fetchedAt"], "2026-12-23T04:26:40Z");
    shell.json("info ubuntu-24.04:jq");
    shell.json("search absent");
    let pending = shell.json("install ubuntu-24.04:jq --dry-run");
    assert_eq!(codes(&pending), ["environment-required"]);
    shell.json("sources list");
    assert_eq!(shell.started(), [""; 0]);
    assert_eq!(state(), before);
    assert_eq!(shell.backend.check_read_only(), Ok(()));

    // Its last attempt was a success, so the list is complete and can show an absence. A source
    // that has nothing cannot.
    let absent = shell.json("info ubuntu-24.04:absent");
    assert_eq!(codes(&absent), ["package-not-found"]);
    fs::remove_dir_all(shell.settings("data/sources/ubuntu-24.04")).unwrap();
    shell.approve("ubuntu-24.04");
    let unknown = shell.json("info ubuntu-24.04:absent");
    assert_eq!(codes(&unknown), ["source-unavailable"]);
}

#[test]
fn a_new_key_needs_a_new_approval_and_ends_what_the_old_one_proved() {
    let published = noble();
    let (shell, old_key) = Shell::with_source("vendor", &published);
    let old = shell.source("vendor");
    let new_key = Key::new();
    let mirror = shell.mirror("vendor");
    shell.configure(&[table("vendor", &published, &[&mirror], &new_key)]);

    let changed = shell.source("vendor");
    assert_eq!(changed["trust"], "changed");
    assert_ne!(changed["policyRevision"], old["policyRevision"]);
    assert_eq!(changed["approval"], Value::Null);
    assert_eq!(changed["replaced"], old["approval"]);
    let refused = shell.json("sources refresh --source vendor");
    assert_eq!(codes(&refused), ["source-policy-changed"]);
    let review = shell.json("sources approve vendor")["payload"]["review"].clone();
    assert_eq!(review["replaces"], old["approval"]);
    assert_eq!(review["policyRevision"], changed["policyRevision"]);

    // The new policy says nothing about a set that was checked under the old one.
    shell.approve("vendor");
    let approved = shell.source("vendor");
    assert_eq!(approved["freshness"], "unavailable");
    let retired = shell.json("search vendor:jq");
    assert_eq!(retired["payload"]["candidates"], json!([]));
    let retired = shell.json("install vendor:jq --dry-run");
    assert_eq!(codes(&retired), ["no-eligible-candidate"]);
    let considered = &retired["payload"]["routing"]["considered"][0];
    assert_eq!(considered["decision"], "policy-changed");

    // Metadata signed by the retired key is refused, and that of the new key names its policy.
    let refused = shell.json("sources refresh --source vendor");
    assert_eq!(codes(&refused), ["source-signature-invalid"]);
    published.publish(&mirror, &new_key);
    assert_eq!(
        shell.json("sources refresh --source vendor")["status"],
        "success"
    );
    let current = shell.source("vendor");
    assert_eq!(
        current["snapshot"]["policyRevision"],
        current["policyRevision"]
    );
    assert_ne!(current["snapshot"]["signedBy"], old["snapshot"]["signedBy"]);

    // Every earlier decision and validation is still on record.
    let log = fs::read_to_string(shell.settings("data/sources/vendor/log.jsonl")).unwrap();
    let events: Vec<Value> = log
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let kinds: Vec<_> = events
        .iter()
        .map(|event| event["event"].as_str().unwrap())
        .collect();
    assert_eq!(
        kinds,
        ["approved", "fetched", "approved", "failed", "fetched"]
    );
    assert_eq!(events[1]["snapshot"], old["snapshot"]);
    drop(old_key);
}

#[test]
fn a_mirror_is_only_another_place_for_the_same_signed_set() {
    let published = noble();
    let (shell, key) = Shell::with_source("vendor", &published);
    let before = shell.source("vendor");
    let (main, equal, lagging) = (
        shell.mirror("vendor"),
        shell.mirror("equal"),
        shell.mirror("lagging"),
    );
    fs::create_dir_all(&equal).unwrap();
    let copy = Command::new("cp")
        .arg("-r")
        .arg(main.join("dists"))
        .arg(&equal)
        .status();
    assert!(copy.unwrap().success());
    let mut old = noble();
    (old.date, old.pages[0].1) = (50, package("jq", "1.6-1", ""));
    old.publish(&lagging, &key);
    fs::remove_dir_all(&main).unwrap();

    // The source moved. It is the same authority, so its approval and its set still count.
    shell.configure(&[table("vendor", &published, &[&main, &equal], &key)]);
    assert_eq!(shell.source("vendor")["trust"], "approved");
    let refreshed = shell.json("sources refresh --source vendor");
    assert_eq!(refreshed["status"], "success");
    let after = shell.source("vendor");
    assert_eq!(
        after["snapshot"]["revision"],
        before["snapshot"]["revision"]
    );
    assert_eq!(after["snapshot"]["pages"], before["snapshot"]["pages"]);
    assert_eq!(after["policyRevision"], before["policyRevision"]);
    assert!(
        after["snapshot"]["mirror"]
            .as_str()
            .unwrap()
            .ends_with("/equal")
    );

    shell.configure(&[table("vendor", &published, &[&lagging], &key)]);
    let lag = shell.json("sources refresh --source vendor");
    assert_eq!(codes(&lag), ["source-mirror-lags"]);
    let message = lag["diagnostics"][0]["message"].as_str().unwrap();
    assert!(
        message.contains("2020-02-20") && message.contains("2020-04-10"),
        "{message}"
    );
    assert_eq!(shell.source("vendor")["snapshot"], after["snapshot"]);
    // Another mirror behind it is still asked.
    shell.configure(&[table("vendor", &published, &[&lagging, &equal], &key)]);
    let ran = shell.run("sources refresh --source vendor");
    assert_eq!(ran.status, Status::Success);
    assert!(ran.stderr.contains("lagging"), "{}", ran.stderr);
}

/// Disabling is about new packages. What is installed stays, with where it came from.
#[test]
fn a_disabled_source_keeps_its_packages_and_gives_no_new_ones() {
    let (shell, _key) = Shell::with_source("ubuntu-24.04", &noble());
    let packages = |shell: &Shell| shell.json("list")["payload"]["packages"].clone();
    let before = packages(&shell);

    let preview = shell.json("sources disable arch --dry-run");
    let switch = &preview["payload"]["switch"];
    assert_eq!(switch["applied"], false);
    assert_eq!(
        switch["blocked"],
        json!([{ "environmentId": "native", "changes": ["install", "update"] }])
    );
    // `pacman` and `ca-certificates` are in no source of the fixture.
    assert_eq!(switch["dependants"].as_array().unwrap().len(), 1);
    assert_eq!(switch["dependants"][0]["name"], "jq");
    assert_eq!(shell.source("arch")["trust"], "native");

    let applied = shell.json("sources disable arch");
    assert_eq!(applied["payload"]["switch"]["applied"], true);
    assert_eq!(shell.json("sources disable arch")["status"], "unchanged");
    assert_eq!(shell.source("arch")["trust"], "disabled");
    for line in [
        "search arch:jq",
        "info arch:jq",
        "install arch:jq",
        "update",
    ] {
        let refused = shell.json(line);
        assert_eq!(codes(&refused), ["source-refused"], "{line}");
        let message = refused["diagnostics"][0]["message"].as_str().unwrap();
        assert!(message.contains("scud sources disable"), "{message}");
    }
    assert_eq!(packages(&shell), before);
    assert_eq!(shell.backend.check_read_only(), Ok(()));
    assert_eq!(shell.json("sources enable arch")["status"], "success");
    assert_eq!(shell.json("sources enable arch")["status"], "unchanged");
    assert_eq!(shell.found("search arch:jq").len(), 1);

    let approval = shell.source("ubuntu-24.04")["approval"].clone();
    let disabled = shell.json("sources disable ubuntu-24.04");
    assert_eq!(disabled["payload"]["switch"]["dependants"], json!([]));
    let hidden = shell.json("search ubuntu-24.04:jq");
    assert_eq!(hidden["payload"]["total"], 0);
    assert_eq!(codes(&hidden), ["source-disabled", "insufficient-evidence"]);
    assert_eq!(
        codes(&shell.json("info ubuntu-24.04:jq")),
        ["source-disabled"]
    );
    let source = shell.source("ubuntu-24.04");
    assert_eq!(
        (&source["trust"], &source["approval"]),
        (&json!("disabled"), &approval)
    );
    shell.json("sources enable ubuntu-24.04");
    assert_eq!(shell.found("search ubuntu-24.04:jq").len(), 2);

    // A record that cannot be read may hold a decision, so nothing goes on without it.
    let log = shell.settings("data/sources/ubuntu-24.04/log.jsonl");
    let text = fs::read_to_string(&log).unwrap();
    fs::write(&log, format!("{text}{{\"event\":\"another\"}}\n")).unwrap();
    assert_eq!(codes(&shell.json("search jq")), ["source-record-unusable"]);
    // A line that a crash cut off is none.
    fs::write(&log, format!("{text}{{\"event\":\"disab")).unwrap();
    assert_eq!(shell.found("search ubuntu-24.04:jq").len(), 2);
    shell.json("sources disable ubuntu-24.04");
    assert_eq!(shell.source("ubuntu-24.04")["trust"], "disabled");
}

#[test]
fn only_listed_packages_are_the_same_application() {
    let mut published = noble();
    published.pages[0].1 = package("jqlang", "1.7-1", "") + &package("jq", "0.1-1", "");
    let (shell, key) = Shell::with_source("ubuntu-24.04", &published);
    let source = table(
        "ubuntu-24.04",
        &published,
        &[&shell.mirror("ubuntu-24.04")],
        &key,
    );
    let group = "[[applications]]\nid = \"json-tool\"\n\
                 packages = [\"arch:jq\", \"ubuntu-24.04:jqlang\"]\n";
    shell.configure(&[source.clone(), group.to_owned()]);
    let result = shell.json("search jq");
    let grouped: Vec<_> = result["payload"]["candidates"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|found| found["applications"] == json!(["json-tool"]))
        .map(|found| format!("{}:{}", found["sourceId"], found["name"]).replace('"', ""))
        .collect();
    // `ubuntu-24.04:jq` only has the same name.
    assert_eq!(grouped, ["arch:jq", "ubuntu-24.04:jqlang"]);
    for line in ["info json-tool", "install json-tool --dry-run"] {
        let refused = shell.json(line);
        assert_eq!(codes(&refused), ["application-no-package"], "{line}");
        let message = refused["diagnostics"][0]["message"].as_str().unwrap();
        assert!(
            message.contains("arch:jq, ubuntu-24.04:jqlang"),
            "{message}"
        );
    }
    shell.configure(&[source, group.replace("arch:jq", "jq")]);
    assert_eq!(codes(&shell.json("search jq")), ["settings-invalid"]);
}

#[test]
fn a_moment_is_read_as_debian_writes_it() {
    // Without the zero in front, as in Debian's own files.
    let (shell, key) = (Shell::new(), Key::new());
    let mut published = noble();
    published.date = 8;
    published.publish(&shell.mirror("vendor"), &key);
    let release = shell.mirror("vendor").join("dists/noble");
    let text = fs::read_to_string(release.join("Release")).unwrap();
    let text = text.replace("Thu, 09 Jan 2020", "Thu, 9 Jan 2020");
    fs::write(release.join("Release"), &text).unwrap();
    key.gpg(&[
        "--output",
        release.join("InRelease").to_str().unwrap(),
        "--clearsign",
        release.join("Release").to_str().unwrap(),
    ]);
    shell.configure(&[table(
        "vendor",
        &published,
        &[&shell.mirror("vendor")],
        &key,
    )]);
    shell.approve("vendor");
    shell.json("sources refresh --source vendor");
    let expected = Timestamp::from(UNIX_EPOCH + Duration::from_secs(EPOCH + 8 * DAY));
    let source = shell.source("vendor");
    assert_eq!(source["snapshot"]["publishedAt"], expected.to_string());
}
