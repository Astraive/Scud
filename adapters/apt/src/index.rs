//! Which signed release each package list comes from.
//!
//! A repository signs its `InRelease` file. That names the digest of every package list, and a
//! package list names the digest of every package. No package is signed itself, and a file name
//! proves nothing.

use std::{
    collections::BTreeMap,
    time::{Duration, UNIX_EPOCH},
};

use scud_core::{BackendFailure, Digest, PackageIndex, Repository, SourceId, SourceTrust};

use crate::root::{Progress, Root, malformed};

type Result<T> = std::result::Result<T, BackendFailure>;

/// APT's own description of the package lists that it reads.
const TARGETS: [&str; 4] = [
    "/usr/bin/apt-get",
    "indextargets",
    "--format",
    "$(CREATED_BY)|$(REPO_URI)|$(RELEASE)|$(COMPONENT)|$(METAKEY)|$(FILENAME)",
];

/// For each pair of an `InRelease` file and a keyring: the digest of the file, the keys whose
/// signatures were accepted, when it was published, what it calls itself, and the digests that the
/// signed part names. A root has either `gpgv` or `sqv`, whichever its APT uses. Everything after
/// the digest is missing when no signature is accepted.
const RELEASES: &str = r#"field() { printf '%s\n' "$signed" | sed -n "s/^$1: //p" | head -n 1; }
while test $# -gt 0; do
    printf '\036'
    sha256sum < "$1" | cut -d ' ' -f 1
    signed=
    if command -v gpgv > /dev/null; then
        signed=$(gpgv --keyring "$2" --output - "$1" 2> /dev/null) || signed=
        keys=$(gpgv --status-fd 1 --keyring "$2" --output /dev/null "$1" 2> /dev/null |
            sed -n 's/^\[GNUPG:\] VALIDSIG \([0-9A-F]*\) .*/\1/p')
    else
        # It only writes to a file that is not there yet.
        directory=$(mktemp -d) || exit
        keys=$(sqv --keyring "$2" --cleartext --output "$directory/signed" "$1" 2> /dev/null) &&
            signed=$(cat "$directory/signed")
        rm -r "$directory"
    fi
    if test -n "$signed"; then
        echo $keys
        date -u -d "$(field Date)" +%s
        for name in Label Version Suite Codename; do echo "$(field $name)"; done
        printf '%s\n' "$signed" | sed -n '/^SHA256:/,/^[^ ]/s/^ //p'
    fi
    shift 2
done"#;

/// The digests of the lists themselves. APT may keep them compressed.
const LISTS: &str = r#"for list; do
    /usr/lib/apt/apt-helper cat-file "$list" | sha256sum | cut -d ' ' -f 1
done"#;

/// One release of one repository, with the package lists of the root that belong to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub suite: String,
    /// How APT names it when it says where a package comes from: `Debian:13.8/stable`.
    pub described: String,
    pub digest: Digest,
    pub published_at: Option<scud_core::Timestamp>,
    pub signed_by: Vec<String>,
}

/// Everything that a lookup or a plan reads.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Index {
    pub releases: BTreeMap<String, Release>,
    /// The suites without any package list.
    pub missing: Vec<String>,
    /// The lists of repositories that are not the approved ones. Nothing may be read then.
    pub unapproved: Vec<String>,
    /// Why some list does not belong to a signed release. Nothing may be installed then.
    pub problems: Vec<String>,
}

struct Listed<'t> {
    uri: &'t str,
    suite: &'t str,
    key: &'t str,
    file: &'t str,
}

impl Listed<'_> {
    fn is_of(&self, repository: &Repository, suite: &str) -> bool {
        let address = |uri: &str| uri.trim_end_matches('/').to_owned();
        self.suite == suite && address(self.uri) == address(&repository.uri)
    }

    /// APT names all files of a release alike, up to the last part.
    fn release_file(&self) -> Option<String> {
        let own = self.key.replace('/', "_");
        let start = self.file.rfind(&own)?;
        Some(format!("{}InRelease", &self.file[..start]))
    }
}

impl Index {
    /// Checks the lists of the repositories that the root uses. Every one of them is approved, but
    /// APT itself has to say that it has no lists of others.
    pub fn read(root: &Root, used: &[Repository], progress: Progress) -> Result<Self> {
        let approved = &root.record.repositories;
        let done = root.execute(TARGETS, progress)?;
        if done.code != 0 {
            return Err(malformed());
        }
        let listed = done
            .stdout
            .lines()
            .filter(|line| line.starts_with("Packages|"))
            .map(|line| match line.split('|').collect::<Vec<_>>()[..] {
                [_, uri, suite, _, key, file] => Ok(Listed {
                    uri,
                    suite,
                    key,
                    file,
                }),
                _ => Err(malformed()),
            })
            .collect::<Result<Vec<_>>>()?;

        let mut index = Self {
            unapproved: unapproved(&listed, used),
            ..Self::default()
        };
        if !index.unapproved.is_empty() {
            return Ok(index);
        }
        let mut releases = Vec::new();
        for repository in used {
            for suite in &repository.suites {
                let mut lists = listed.iter();
                let own = lists.find(|list| list.is_of(repository, suite));
                match own.map(Listed::release_file) {
                    None => index.missing.push(suite.clone()),
                    Some(None) => return Err(malformed()),
                    Some(Some(file)) => releases.push((repository, suite, file)),
                }
            }
        }
        if releases.is_empty() {
            return Ok(index);
        }
        let pairs = releases
            .iter()
            .flat_map(|(repository, _, file)| [file.as_str(), repository.signed_by.as_str()]);
        let signed = root.script(RELEASES, &pairs.collect::<Vec<_>>(), progress)?;
        let signed: Vec<_> = signed.split('\u{1e}').skip(1).collect();
        let files: Vec<_> = listed.iter().map(|list| list.file).collect();
        let digests = root.script(LISTS, &files, progress)?;
        let digests: Vec<_> = digests.lines().collect();
        if signed.len() != releases.len() || digests.len() != files.len() {
            return Err(malformed());
        }
        for ((repository, suite, _), text) in releases.into_iter().zip(signed) {
            let lists = listed.iter().zip(&digests);
            let own = lists.filter(|(list, _)| list.is_of(repository, suite));
            let lists: Vec<_> = own.map(|(list, digest)| (list.key, *digest)).collect();
            let snapshot = approved.iter().find_map(|one| one.snapshots.get(suite));
            let (release, problems) = check(repository, suite, snapshot, text, &lists)?;
            index.problems.extend(problems);
            if index.releases.insert(suite.clone(), release).is_some() {
                index
                    .problems
                    .push(format!("two repositories have a suite `{suite}`"));
            }
        }
        Ok(index)
    }

    pub fn digests(&self) -> BTreeMap<String, Digest> {
        let releases = self.releases.values();
        releases
            .map(|release| (release.suite.clone(), release.digest.clone()))
            .collect()
    }

    /// The one release that APT means. `None` when there is none or more than one.
    pub fn release(&self, described: &str) -> Option<&Release> {
        let mut releases = self.releases.values();
        let found = releases.find(|release| release.described == described)?;
        releases
            .all(|release| release.described != described)
            .then_some(found)
    }

    pub fn trust(&self, suite: &str) -> Option<SourceTrust> {
        let release = self.releases.get(suite)?;
        Some(SourceTrust {
            repository: release.suite.clone(),
            checks: vec![
                format!("InRelease signed by {}", release.signed_by.join(" ")),
                "SHA256 of Packages in InRelease".to_owned(),
                "SHA256 of the file in Packages".to_owned(),
            ],
            signature_required: false,
            release_signed: true,
        })
    }

    pub fn described(&self, source: &SourceId) -> Vec<PackageIndex> {
        let found = self.releases.values().map(|release| PackageIndex {
            source_id: source.clone(),
            repository: release.suite.clone(),
            published_at: release.published_at.clone(),
        });
        let missing = self.missing.iter().map(|suite| PackageIndex {
            source_id: source.clone(),
            repository: suite.clone(),
            published_at: None,
        });
        found.chain(missing).collect()
    }
}

/// The names of suites prove nothing, so a list has to be from the address of its repository too.
fn unapproved(listed: &[Listed], used: &[Repository]) -> Vec<String> {
    let is_approved = |list: &&Listed| {
        used.iter().any(|repository| {
            let mut suites = repository.suites.iter();
            suites.any(|suite| list.is_of(repository, suite))
        })
    };
    let others = listed.iter().filter(|list| !is_approved(list));
    let others = others.map(|list| {
        format!(
            "APT uses {} from {} {}, which is not approved",
            list.file, list.uri, list.suite
        )
    });
    others.collect()
}

/// Compares the lists of one suite, each with its digest, with the signed release.
fn check(
    repository: &Repository,
    suite: &str,
    snapshot: Option<&Digest>,
    text: &str,
    lists: &[(&str, &str)],
) -> Result<(Release, Vec<String>)> {
    let mut lines = text.lines();
    let digest = lines.next().ok_or_else(malformed)?;
    let mut release = Release {
        suite: suite.to_owned(),
        described: String::new(),
        digest: digest.to_owned().try_into().map_err(|_| malformed())?,
        published_at: None,
        signed_by: Vec::new(),
    };
    let Some(keys) = lines.next() else {
        let problem = format!(
            "the release `{suite}` has no signature that {} accepts",
            repository.signed_by
        );
        return Ok((release, vec![problem]));
    };
    release.signed_by = keys.split_whitespace().map(str::to_owned).collect();
    let seconds = lines.next().and_then(|line| line.parse().ok());
    release.published_at =
        seconds.map(|seconds| (UNIX_EPOCH + Duration::from_secs(seconds)).into());
    let mut problems = Vec::new();
    let mut field = || lines.next().ok_or_else(malformed);
    let (label, version, archive, codename) = (field()?, field()?, field()?, field()?);
    release.described = [(label, ":"), (version, "/"), (archive, "")]
        .into_iter()
        .filter(|(name, _)| !name.is_empty())
        .map(|(name, end)| format!("{name}{end}"))
        .collect();
    // One key signs many releases, so the signature does not say that it is this one. Ubuntu's
    // `noble-updates` has the code name `noble` too.
    let is_another = archive != suite && repository.suites.iter().any(|one| one == archive);
    if is_another || ![archive, codename].contains(&suite) {
        problems.push(format!(
            "the release in the place of `{suite}` is `{archive}` with the code name `{codename}`"
        ));
    }
    if let Some(snapshot) = snapshot.filter(|snapshot| **snapshot != release.digest) {
        let published = release.published_at.as_ref();
        problems.push(format!(
            "`{suite}` is now the release of {}. This version of Scud was approved with the one \
             whose InRelease has the digest {snapshot}, so it installs nothing from it",
            published.map_or_else(|| "an unknown day".to_owned(), ToString::to_string),
        ));
    }
    let named: BTreeMap<_, _> = lines
        .filter_map(
            |line| match line.split_whitespace().collect::<Vec<_>>()[..] {
                [digest, size, path] => Some((path, (digest, size))),
                _ => None,
            },
        )
        .collect();
    for (key, digest) in lists {
        if named
            .get(key)
            .is_none_or(|(expected, _)| expected != digest)
        {
            problems.push(format!(
                "the package list {suite}/{key} is not the one that its signed release names"
            ));
        }
    }
    // The root's architecture is the same in every key.
    let arch = lists.first().and_then(|(key, _)| key.split('/').nth(1));
    for component in &repository.components {
        let key = format!("{component}/{}/Packages", arch.unwrap_or_default());
        let has_packages = named
            .get(key.as_str())
            .is_some_and(|(_, size)| *size != "0");
        if has_packages && !lists.iter().any(|(known, _)| *known == key) {
            problems.push(format!("the package list {suite}/{key} is missing"));
        }
    }
    Ok((release, problems))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIGEST: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    fn repository() -> Repository {
        Repository {
            uri: "http://archive.ubuntu.com/ubuntu/".to_owned(),
            suites: vec!["noble".to_owned(), "noble-updates".to_owned()],
            components: vec!["main".to_owned(), "universe".to_owned()],
            signed_by: "/usr/share/keyrings/ubuntu-archive-keyring.gpg".to_owned(),
            snapshots: BTreeMap::new(),
        }
    }

    fn found(text: &str, lists: &[(&str, &str)]) -> (Release, Vec<String>) {
        check(&repository(), "noble", None, text, lists).unwrap()
    }

    #[test]
    fn only_a_list_that_a_signed_release_names_counts() {
        let main = "main/binary-amd64/Packages";
        let universe = "universe/binary-amd64/Packages";
        let signed = format!(
            "{DIGEST}\nF6ECB3762474EDA9D21B7022871920D1991BC93C \n1714057833\n\
             Ubuntu\n24.04\nnoble\nnoble\n\
             1111 10 {main}\n2222 20 {universe}\n3333 5 main/binary-arm64/Packages\n"
        );
        let (release, problems) = found(&signed, &[(main, "1111"), (universe, "2222")]);
        assert_eq!(problems, Vec::<String>::new());
        assert_eq!(release.signed_by.len(), 1);
        assert_eq!(release.described, "Ubuntu:24.04/noble");
        assert_eq!(
            release.published_at.unwrap().to_string(),
            "2024-04-25T15:10:33Z"
        );
        // An older list, one that was left out, and an empty one that APT does not keep.
        assert!(found(&signed, &[(main, "9999"), (universe, "2222")]).1[0].contains("not the one"));
        assert!(found(&signed, &[(main, "1111")]).1[0].contains("universe"));
        let empty = signed.replace("2222 20", "2222 0");
        assert_eq!(found(&empty, &[(main, "1111")]).1, Vec::<String>::new());
        // Without an accepted signature there is nothing after the digest.
        let (release, problems) = found(&format!("{DIGEST}\n"), &[(main, "1111")]);
        assert!(release.signed_by.is_empty() && problems[0].contains("no signature"));
    }

    #[test]
    fn a_signed_release_has_to_be_the_one_of_its_suite() {
        let about = |names: &str, suite: &str, snapshot: Option<&str>| {
            let text = format!("{DIGEST}\nAB\n1714057833\n{names}\n");
            let snapshot = snapshot.map(|text| text.to_owned().try_into().unwrap());
            let mut repository = repository();
            repository.components.clear();
            repository
                .suites
                .extend(["trixie", "kali-last-snapshot"].map(str::to_owned));
            check(&repository, suite, snapshot.as_ref(), &text, &[]).unwrap()
        };
        let debian = "Debian\n13.8\nstable\ntrixie";
        let kali = "\n\nkali-last-snapshot\nkali-last-snapshot";
        assert_eq!(
            about(debian, "trixie", None).0.described,
            "Debian:13.8/stable"
        );
        for (names, suite, fits) in [
            (debian, "trixie", true),
            ("Debian\n12.9\noldstable\nbookworm", "trixie", false),
            ("Ubuntu\n24.04\nnoble-updates\nnoble", "noble-updates", true),
            ("Ubuntu\n24.04\nnoble-updates\nnoble", "noble", false),
            (kali, "kali-last-snapshot", true),
        ] {
            assert_eq!(about(names, suite, None).1.is_empty(), fits, "{suite}");
        }
        // The same name can lead to another snapshot one day.
        let (release, problems) = about(kali, "kali-last-snapshot", Some(DIGEST));
        assert_eq!(
            (release.described.as_str(), problems),
            ("kali-last-snapshot", Vec::new())
        );
        let later = about(kali, "kali-last-snapshot", Some(&"b".repeat(64))).1;
        assert!(
            later[0].contains("2024-04-25") && later[0].contains("bbbb"),
            "{later:?}"
        );
    }

    #[test]
    fn a_list_from_another_address_is_not_approved_by_its_suite() {
        let count = |uri, suite| {
            let (key, file) = ("main/binary-amd64/Packages", "/var/lib/apt/lists/a");
            let listed = Listed {
                uri,
                suite,
                key,
                file,
            };
            unapproved(&[listed], &[repository()]).len()
        };
        assert_eq!(count("http://archive.ubuntu.com/ubuntu", "noble"), 0);
        assert_eq!(count("http://archive.ubuntu.com/ubuntu/", "resolute"), 1);
        assert_eq!(count("http://archive.example.invalid/ubuntu/", "noble"), 1);
    }

    #[test]
    fn the_release_file_is_the_one_beside_the_list() {
        fn release_file(file: &str) -> Option<String> {
            let (uri, suite) = ("", "noble");
            let key = "main/binary-amd64/Packages";
            Listed {
                uri,
                suite,
                key,
                file,
            }
            .release_file()
        }
        let prefix = "/var/lib/apt/lists/archive.ubuntu.com_ubuntu_dists_noble_";
        for end in ["", ".lz4"] {
            let file = format!("{prefix}main_binary-amd64_Packages{end}");
            let expected = Some(format!("{prefix}InRelease"));
            assert_eq!(release_file(&file), expected);
        }
        assert_eq!(release_file("/elsewhere"), None);
    }
}
