//! The adapter against the real pacman 7, on a small database that each test makes for itself.
//!
//! These tests are ignored by default, because they need an Arch system. CI runs them in the root
//! that `tests/arch-root` pins. They never touch that root's own database. `SCUD_TEST_PROGRAMS`
//! names another directory with pacman's programs than `/usr/bin`.

use std::{
    collections::BTreeMap,
    env,
    fs::{self, File},
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use scud_adapter_pacman::PacmanBackend;
use scud_core::{
    Backend, EffectiveSettings, Error, InstallReason, InstalledPackage, LayerSettings, Lookup,
    PackageCandidate, PackageDetail, Router,
};
use tempfile::TempDir;

/// 2020-01-01. Both package lists are this old.
const PUBLISHED: u64 = 1_577_836_800;

struct Lab {
    directory: TempDir,
}

/// One entry of a package database, in pacman's own format.
fn entry(name: &str, version: &str, more: &[(&str, &str)]) -> (String, String) {
    let filename = format!("{name}-{version}-x86_64.pkg.tar.zst");
    let fixed = [
        ("FILENAME", filename.as_str()),
        ("NAME", name),
        ("VERSION", version),
        ("ARCH", "x86_64"),
    ];
    let desc = fixed
        .iter()
        .chain(more)
        .map(|(key, value)| format!("%{key}%\n{value}\n\n"))
        .collect();
    (format!("{name}-{version}"), desc)
}

impl Lab {
    fn new() -> Self {
        let lab = Self {
            directory: tempfile::tempdir().unwrap(),
        };
        let root = lab.directory.path().display();
        for path in ["db/local", "db/sync", "cache", "gnupg"] {
            fs::create_dir_all(lab.path(path)).unwrap();
        }
        let config = format!(
            "[options]\nRootDir = {root}\nDBPath = {root}/db\nCacheDir = {root}/cache\n\
             LogFile = {root}/pacman.log\nHookDir = {root}/hooks\nGPGDir = {root}/gnupg\n\
             Architecture = x86_64\nSigLevel = Never\nColor\n\
             [one]\nServer = file:///absent\n[two]\nServer = file:///absent\n"
        );
        fs::write(lab.path("pacman.conf"), config).unwrap();
        fs::write(lab.path("db/local/ALPM_DB_VERSION"), "9\n").unwrap();

        let full = [
            ("DESC", "Größe : JSON"),
            ("URL", "https://jq.example"),
            ("LICENSE", "MIT\nGPL-2.0-only WITH Classpath-exception-2.0"),
            ("CSIZE", "123456"),
            ("ISIZE", "654321"),
            ("OPTDEPENDS", "one: Name : trap\ntwo: more"),
        ];
        lab.publish(
            "one",
            &[
                entry("jq", "1.7.1-2", &full),
                entry("a.b+c", "1:1-1", &[]),
                entry("aXbcc", "1-1", &[]),
            ],
        );
        lab.publish(
            "two",
            &[
                entry("jq", "1.8.1-1", &[]),
                entry("gojq", "0.12-1", &[("DESC", "Not jq itself")]),
            ],
        );
        lab.install("jq", "1.7.1-2", &[]);
        lab.install("glibc", "2.42-1", &[("REASON", "1")]);
        lab.install("strange", "1-1", &[("REASON", "2")]);
        lab
    }

    fn path(&self, name: &str) -> PathBuf {
        self.directory.path().join(name)
    }

    /// Writes the package list of one repository.
    fn publish(&self, repository: &str, entries: &[(String, String)]) {
        let staging = tempfile::tempdir().unwrap();
        for (directory, desc) in entries {
            let directory = staging.path().join(directory);
            fs::create_dir(&directory).unwrap();
            fs::write(directory.join("desc"), desc).unwrap();
        }
        let list = self.path("db/sync").join(format!("{repository}.db"));
        let packed = Command::new("tar")
            .arg("-C")
            .arg(staging.path())
            .arg("-czf")
            .arg(&list)
            .args(entries.iter().map(|(directory, _)| directory))
            .status()
            .unwrap();
        assert!(packed.success());
        let published = UNIX_EPOCH + Duration::from_secs(PUBLISHED);
        let list = File::options().write(true).open(list).unwrap();
        list.set_modified(published).unwrap();
    }

    fn install(&self, name: &str, version: &str, more: &[(&str, &str)]) {
        let (directory, desc) = entry(name, version, more);
        let directory = self.path("db/local").join(directory);
        fs::create_dir_all(&directory).unwrap();
        fs::write(directory.join("desc"), desc).unwrap();
        fs::write(directory.join("files"), "%FILES%\n").unwrap();
    }

    fn ask<T>(&self, ask: impl FnOnce(&Router) -> Result<T, Error>) -> Result<T, Error> {
        let programs = env::var("SCUD_TEST_PROGRAMS").unwrap_or("/usr/bin".to_owned());
        let backend = PacmanBackend::new(programs, self.path("pacman.conf"), self.path("lists"));
        let backends: [&dyn Backend; 1] = [&backend];
        let settings = EffectiveSettings::resolve(vec![LayerSettings::invocation(None, None)]);
        ask(&Router::new(&backends, &settings))
    }

    fn search(&self, text: &str) -> Result<Lookup<PackageCandidate>, Error> {
        self.ask(|router| {
            router.search(&text.parse().unwrap(), &mut |message| {
                eprintln!("{message}")
            })
        })
        .map(|answer| answer.value)
    }

    fn identities(&self, text: &str) -> Vec<String> {
        let found = self.search(text).unwrap().found;
        found
            .iter()
            .map(|found| {
                format!(
                    "{}/{} {} {}",
                    found.repository, found.name, found.version_raw, found.arch
                )
            })
            .collect()
    }

    fn info(&self, text: &str) -> Result<Lookup<PackageDetail>, Error> {
        self.ask(|router| {
            router.info(&text.parse().unwrap(), &mut |message| {
                eprintln!("{message}")
            })
        })
        .map(|answer| answer.value)
    }

    fn installed(&self) -> Result<Vec<InstalledPackage>, Error> {
        self.ask(|router| router.inventory(&mut |message| eprintln!("{message}")))
            .map(|answer| answer.value)
    }

    /// Every path below the lab with its modification time and, for a file, its contents.
    fn fingerprint(&self) -> BTreeMap<PathBuf, (SystemTime, Option<Vec<u8>>)> {
        fn visit(path: &Path, seen: &mut BTreeMap<PathBuf, (SystemTime, Option<Vec<u8>>)>) {
            let modified = fs::metadata(path).unwrap().modified().unwrap();
            let contents = path.is_file().then(|| fs::read(path).unwrap());
            seen.insert(path.to_owned(), (modified, contents));
            if path.is_dir() {
                for child in fs::read_dir(path).unwrap() {
                    visit(&child.unwrap().path(), seen);
                }
            }
        }
        let mut seen = BTreeMap::new();
        visit(self.directory.path(), &mut seen);
        seen
    }
}

#[test]
#[ignore = "needs pacman 7"]
fn search_keeps_every_origin_and_says_what_it_read() {
    let lab = Lab::new();
    assert_eq!(
        lab.identities("jq"),
        [
            // Found by its description too, like in pacman's own search.
            "two/gojq 0.12-1 x86_64",
            "one/jq 1.7.1-2 x86_64",
            "two/jq 1.8.1-1 x86_64"
        ]
    );
    assert_eq!(lab.identities("one/jq"), ["one/jq 1.7.1-2 x86_64"]);
    // The name is not a regular expression.
    assert_eq!(lab.identities("a.b+c"), ["one/a.b+c 1:1-1 x86_64"]);

    let none = lab.search("absent").unwrap();
    assert_eq!(none.found, []);
    let ages: Vec<_> = none
        .indexes
        .iter()
        .map(|index| {
            let published = index.published_at.as_ref().unwrap().to_string();
            (index.repository.as_str(), published)
        })
        .collect();
    let published = "2020-01-01T00:00:00Z".to_owned();
    assert_eq!(ages, [("one", published.clone()), ("two", published)]);
}

#[test]
#[ignore = "needs pacman 7"]
fn versions_are_compared_by_pacman() {
    let lab = Lab::new();
    let nothing: [&str; 0] = [];
    assert_eq!(lab.identities("jq>=1.8"), ["two/jq 1.8.1-1 x86_64"]);
    assert_eq!(lab.identities("one/jq=1.7.1"), ["one/jq 1.7.1-2 x86_64"]);
    assert_eq!(lab.identities("one/jq<1.7.1-2"), nothing);
    // The epoch counts more than the rest of the version.
    assert_eq!(lab.identities("a.b+c>99"), ["one/a.b+c 1:1-1 x86_64"]);
    assert_eq!(lab.identities("a.b+c<=99"), nothing);
}

#[test]
#[ignore = "needs pacman 7"]
fn info_reads_one_record_and_leaves_unknown_fields_unknown() {
    let lab = Lab::new();
    let one = |text: &str| {
        let lookup = lab.info(text).unwrap();
        let [package] = lookup.found.as_slice() else {
            panic!("{text}: {:?}", lookup.found);
        };
        (package.clone(), lookup.indexes)
    };
    let (package, indexes) = one("arch:one/jq");
    assert_eq!(indexes.len(), 1);
    let raw = package.raw.as_ref().unwrap();
    assert!(raw.text.starts_with("Repository") && raw.text.contains(": 1.7.1-2\n"));
    assert_eq!(package.candidate.version_raw, "1.7.1-2");
    assert_eq!(
        package.candidate.description.as_deref(),
        Some("Größe : JSON")
    );
    assert_eq!(package.url.as_deref(), Some("https://jq.example"));
    assert_eq!(
        package.licenses.unwrap(),
        ["MIT", "GPL-2.0-only WITH Classpath-exception-2.0"]
    );
    assert_eq!(package.download_size_raw.as_deref(), Some("120.56 KiB"));
    assert_eq!(package.installed_size_raw.as_deref(), Some("638.99 KiB"));

    let (package, _) = one("two/jq");
    assert_eq!(package.candidate.version_raw, "1.8.1-1");
    assert_eq!(package.download_size_raw, None);
    assert_eq!(package.installed_size_raw, None);
    assert_eq!((package.url, package.licenses), (None, None));

    assert_eq!(lab.info("jq").unwrap().found.len(), 2);
    // A constraint that only one candidate meets is a choice.
    let (package, _) = one("jq>1.8");
    assert_eq!(package.candidate.repository, "two");
    assert_eq!(lab.info("absent/jq").unwrap().found, []);
}

#[test]
#[ignore = "needs pacman 7"]
fn a_damaged_or_missing_list_is_no_empty_result() {
    let lab = Lab::new();
    fs::remove_file(lab.path("db/sync/two.db")).unwrap();
    let partial = lab.search("jq").unwrap();
    assert_eq!(partial.found.len(), 1);
    assert_eq!(partial.indexes[1].published_at, None);

    fs::write(lab.path("db/sync/two.db"), "not an archive").unwrap();
    for text in ["jq", "absent"] {
        let error = lab.search(text).unwrap_err();
        assert_eq!(error.cause.code(), "unknown-backend-state", "{text}");
    }

    fs::remove_dir_all(lab.path("db/sync")).unwrap();
    let error = lab.search("jq").unwrap_err();
    assert_eq!(error.cause.code(), "backend-unavailable");
    assert!(!lab.path("db/sync").exists());
}

#[test]
#[ignore = "needs pacman 7"]
fn inventory_keeps_native_versions_and_reasons() {
    let lab = Lab::new();
    let installed = lab.installed().unwrap();
    let rows: Vec<_> = installed
        .iter()
        .map(|package| {
            (
                package.name.as_str(),
                package.version_raw.as_str(),
                package.reason,
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            ("glibc", "2.42-1", InstallReason::Dependency),
            ("jq", "1.7.1-2", InstallReason::Explicit),
            ("strange", "1-1", InstallReason::Unknown)
        ]
    );
}

#[test]
#[ignore = "needs pacman 7"]
fn an_unreadable_installed_database_is_an_error() {
    let lab = Lab::new();
    fs::remove_file(lab.path("db/local/jq-1.7.1-2/desc")).unwrap();
    lab.installed().unwrap_err();

    let lab = Lab::new();
    fs::rename(lab.path("db/local"), lab.path("db/away")).unwrap();
    let error = lab.installed().unwrap_err();
    assert_eq!(error.cause.code(), "backend-unavailable");
}

#[test]
#[ignore = "needs pacman 7"]
fn no_query_creates_an_installed_database() {
    let lab = Lab::new();
    let refused = |state: &str| {
        let before = lab.fingerprint();
        for error in [
            lab.search("jq").unwrap_err(),
            lab.info("one/jq").unwrap_err(),
            lab.installed().unwrap_err(),
        ] {
            assert_eq!(error.cause.code(), "backend-unavailable", "{state}");
        }
        assert_eq!(lab.fingerprint(), before, "{state}");
    };
    fs::rename(lab.path("db/local"), lab.path("db/away")).unwrap();
    refused("missing");
    fs::create_dir(lab.path("db/local")).unwrap();
    refused("empty");

    // Asked directly, pacman writes its version there, even for a search.
    let programs = env::var("SCUD_TEST_PROGRAMS").unwrap_or("/usr/bin".to_owned());
    let asked = Command::new(Path::new(&programs).join("pacman"))
        .arg("--config")
        .arg(lab.path("pacman.conf"))
        .args(["-Ss", "jq"])
        .status()
        .unwrap();
    assert!(asked.success());
    assert!(lab.path("db/local/ALPM_DB_VERSION").exists());
}

#[test]
#[ignore = "needs pacman 7"]
fn a_repository_that_pacman_does_not_search_is_not_called_searched() {
    let lab = Lab::new();
    let config = fs::read_to_string(lab.path("pacman.conf")).unwrap();
    fs::write(
        lab.path("pacman.conf"),
        config.replace("[two]\n", "[two]\nUsage = Sync Install\n"),
    )
    .unwrap();
    let none = lab.search("gojq").unwrap();
    assert_eq!(none.found, []);
    let searched: Vec<_> = none.indexes.iter().map(|index| &index.repository).collect();
    assert_eq!(searched, ["one"]);
    // It does have the package, so "not found" would be wrong.
    for error in [
        lab.info("two/gojq").unwrap_err(),
        lab.search("two/gojq").unwrap_err(),
    ] {
        assert_eq!(error.cause.code(), "missing-capability");
    }
}

#[test]
#[ignore = "needs pacman 7"]
fn no_query_changes_the_database_lists_or_configuration() {
    let lab = Lab::new();
    let before = lab.fingerprint();
    lab.search("jq").unwrap();
    lab.search("absent").unwrap();
    lab.info("one/jq").unwrap();
    lab.info("jq").unwrap();
    lab.installed().unwrap();
    assert_eq!(lab.fingerprint(), before);

    // The comparison does notice a list that was replaced.
    lab.publish("one", &[entry("jq", "1.9-1", &[])]);
    assert_ne!(lab.fingerprint(), before);
}
