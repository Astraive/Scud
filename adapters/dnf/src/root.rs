//! Questions to RPM and DNF in a started root.

use std::ops::Deref;

use scud_core::{BackendFailure, Digest, InstalledPackage, PackageIndex, SourceId, Timestamp};
use scud_runtime::dnf;
pub use scud_runtime::{Progress, malformed, unknown};

type Result<T> = std::result::Result<T, BackendFailure>;

pub const DNF: &str = "/usr/bin/dnf5";

/// Options for everything that Scud lets DNF do. The lists are the ones that `scud sources
/// refresh` fetched, a package file is kept so that the next step does not fetch it again, and a
/// stored file needs a signature like any other.
pub const OPTIONS: [&str; 5] = [
    "-y",
    "--setopt=cacheonly=metadata",
    "--setopt=cachedir=/var/cache/libdnf5",
    "--setopt=keepcache=1",
    "--setopt=localpkg_gpgcheck=1",
];

/// Prints every package that RPM knows, an empty line and DNF's reasons. RPM changes its database
/// one package after the other, so a look at it in between would show neither state. While it
/// does that it holds a lock, which the kernel lists by the number of the file.
const INSTALLED: &str = r#"locked() {
    for file in /usr/lib/sysimage/rpm/.rpm.lock /var/lib/dnf/system-repo.lock; do
        test -e "$file" && grep -q " WRITE .*:$(stat -c %i "$file") " /proc/locks && return
    done
    return 1
}
state() { stat -c '%n %i %s' /usr/lib/sysimage/rpm/rpmdb.sqlite; rpm --query --all | sha256sum; }
locked && exit 75
before=$(state)
rpm --query --all "$1" && echo && dnf5 --quiet repoquery --installed "$2" || exit
test "$(state)" = "$before" && ! locked || exit 75"#;

/// Prints for each cached repository its ID, the digest and the revision of its `repomd.xml`,
/// whether the metalink names that digest, and whether every list of packages is one that
/// `repomd.xml` names.
const LISTS: &str = r#"cd /var/cache/libdnf5 2> /dev/null || exit 0
for directory in */; do
    test -e "$directory/repodata/repomd.xml" || continue
    repomd=$(sha256sum < "$directory/repodata/repomd.xml" | cut -d ' ' -f 1)
    revision=$(sed -n 's/.*<revision>\(.*\)<\/revision>.*/\1/p' "$directory/repodata/repomd.xml")
    named=no
    grep -q "<hash type=\"sha256\">$repomd</hash>" "$directory/metalink.xml" && named=yes
    lists=no
    for list in "$directory"/repodata/*-primary.xml.*; do
        digest=$(sha256sum < "$list" | cut -d ' ' -f 1)
        grep -q "<checksum type=\"sha256\">$digest</checksum>" "$directory/repodata/repomd.xml" || { lists=no; break; }
        lists=yes
    done
    directory=${directory%/}
    printf '%s\t%s\t%s\t%s\t%s\n' "${directory%-*}" "$repomd" "$revision" "$named" "$lists"
done"#;

/// A started root whose packages DNF and RPM keep.
pub struct Root<'a>(pub scud_runtime::Root<'a>);

impl<'a> Deref for Root<'a> {
    type Target = scud_runtime::Root<'a>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

/// The lists of one repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Index {
    pub repository: String,
    /// The digest of `repomd.xml`, which names the digest of every list. `None` when there is none.
    pub digest: Option<Digest>,
    pub published_at: Option<Timestamp>,
    /// Why the lists are not the ones that the distribution offers.
    pub problem: Option<String>,
}

impl Index {
    pub fn described(&self, source: &SourceId) -> PackageIndex {
        PackageIndex {
            source_id: source.clone(),
            repository: self.repository.clone(),
            published_at: self.published_at.clone(),
        }
    }
}

/// Every package that is installed, while nobody changes them.
pub fn installed(root: &scud_runtime::Root, progress: Progress) -> Result<Vec<InstalledPackage>> {
    let text = root.script(INSTALLED, &[dnf::PACKAGES, dnf::REASONS], progress)?;
    let (packages, reasons) = text.split_once("\n\n").ok_or_else(malformed)?;
    dnf::inventory(packages, reasons).map_err(|_| malformed())
}

impl Root<'_> {
    /// The lists of the used repositories, in their order.
    pub fn indexes(&self, used: &[String], progress: Progress) -> Result<Vec<Index>> {
        lists(&self.script(LISTS, &[], progress)?, used)
    }

    /// Fetches the lists of every repository anew.
    pub fn refresh(&self, progress: Progress) -> Result<()> {
        let words = [DNF, "-y", OPTIONS[2], "--refresh", "makecache"];
        let done = self.execute(words, progress)?;
        if done.code == 0 {
            return Ok(());
        }
        for line in done.stderr.lines() {
            progress(&format!("dnf: {line}"));
        }
        Err(BackendFailure::Unavailable)
    }

    /// Runs DNF with Scud's options.
    pub fn dnf(&self, words: &[&str], progress: Progress) -> Result<scud_runtime::Finished> {
        let words = [DNF]
            .into_iter()
            .chain(OPTIONS)
            .chain(words.iter().copied());
        self.execute(words, progress)
    }
}

fn lists(text: &str, used: &[String]) -> Result<Vec<Index>> {
    let mut found = Vec::new();
    for line in text.lines() {
        let [id, digest, revision, named, lists] = line.split('\t').collect::<Vec<_>>()[..] else {
            return Err(malformed());
        };
        found.push((id, digest, revision, named, lists));
    }
    used.iter()
        .map(|id| {
            let mut own = found.iter().filter(|(one, ..)| one == id);
            let mut index = Index {
                repository: id.clone(),
                digest: None,
                published_at: None,
                problem: None,
            };
            let Some((_, digest, revision, named, lists)) = own.next() else {
                return Ok(index);
            };
            index.digest = Some((*digest).to_owned().try_into().map_err(|_| malformed())?);
            index.published_at = revision.parse().ok().map(|seconds| {
                (std::time::UNIX_EPOCH + std::time::Duration::from_secs(seconds)).into()
            });
            index.problem = if own.next().is_some() {
                Some(format!("there are two caches of the repository `{id}`"))
            } else if *named != "yes" {
                Some(format!(
                    "the lists of `{id}` are not the ones that its metalink names"
                ))
            } else if *lists != "yes" {
                Some(format!(
                    "the package list of `{id}` is not one that its repomd.xml names"
                ))
            } else {
                None
            };
            Ok(index)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_lists_that_the_metalink_leads_to_have_no_problem() {
        let digest = "a".repeat(64);
        let used = ["fedora", "updates"].map(str::to_owned);
        let line = |id: &str, named: &str, lists: &str| {
            format!("{id}\t{digest}\t1793218669\t{named}\t{lists}\n")
        };
        let good = lists(&line("fedora", "yes", "yes"), &used).unwrap();
        assert_eq!((&good[0].problem, good[0].digest.is_some()), (&None, true));
        let published = good[0].published_at.as_ref().unwrap().to_string();
        assert!(published.starts_with("2026-10-2"), "{published}");
        assert_eq!((&good[1].problem, &good[1].digest), (&None, &None));
        for bad in [
            line("fedora", "no", "yes"),
            line("fedora", "yes", "no"),
            line("fedora", "yes", "yes").repeat(2),
        ] {
            assert!(lists(&bad, &used).unwrap()[0].problem.is_some(), "{bad}");
        }
        assert!(lists("fedora\t1\n", &used).is_err());
    }
}
