//! What the package lists of a root offer.

use std::collections::{BTreeMap, BTreeSet};

use scud_core::{
    BackendFailure, Lookup, PackageCandidate, PackageDetail, PackageRequest, RawRecord, Relation,
    SourceId,
};

use crate::{
    index::Index,
    root::{Progress, Root, malformed},
};

type Result<T> = std::result::Result<T, BackendFailure>;

/// Prints the names that match a pattern, also in their descriptions.
const SEARCH: &str = r#"apt-cache search -- "$1" | sed 's/ - .*//'"#;

/// Prints which version APT would choose, and an empty line, and every version that a list has.
const VERSIONS: &str = r#"printf '%s\n' "$@" | xargs apt-cache policy -- |
    sed -n '/^[^ ]*:$/p; s/^  Candidate: //p' && echo && printf '%s\n' "$@" | xargs apt-cache madison --"#;

/// Prints the record of each `name=version`.
const RECORDS: &str = r#"printf '%s\n' "$@" | xargs apt-cache show --"#;

/// The most names in one question, because a command line has a limit.
const CHUNK: usize = 1000;

/// One version in one package list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    pub name: String,
    pub version: String,
    pub suite: String,
}

/// One paragraph of a package list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Record {
    fields: BTreeMap<String, String>,
    /// All of it, as the package list has it.
    text: String,
}

impl Record {
    fn parse_all(text: &str) -> Vec<Self> {
        text.split("\n\n")
            .map(|paragraph| {
                let fields = paragraph.lines().filter(|line| !line.starts_with(' '));
                let fields = fields
                    .filter_map(|line| line.split_once(':'))
                    .map(|(key, value)| (key.to_owned(), value.trim().to_owned()));
                Self {
                    fields: fields.collect(),
                    text: paragraph.trim_end().to_owned(),
                }
            })
            .filter(|record| !record.fields.is_empty())
            .collect()
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.fields.get(key).map(String::as_str)
    }

    pub fn required(&self, key: &str) -> Result<&str> {
        self.get(key).ok_or_else(malformed)
    }
}

fn versions(text: &str) -> Result<(BTreeMap<String, String>, Vec<Offer>)> {
    let (policy, madison) = text.split_once("\n\n").unwrap_or((text.trim_end(), ""));
    let mut candidates = BTreeMap::new();
    let mut name = None;
    for line in policy.lines() {
        match (line.strip_suffix(':'), name.take()) {
            (Some(next), _) => name = Some(next.to_owned()),
            (None, Some(name)) => {
                candidates.insert(name, line.to_owned());
            }
            (None, None) => return Err(malformed()),
        }
    }
    let mut offers = Vec::new();
    for line in madison.lines() {
        let [name, version, origin] = line.split(" | ").map(str::trim).collect::<Vec<_>>()[..]
        else {
            return Err(malformed());
        };
        let words: Vec<_> = origin.split(' ').collect();
        match words[..] {
            [_, place, _, "Packages"] => offers.push(Offer {
                name: name.to_owned(),
                version: version.to_owned(),
                suite: place.split('/').next().unwrap_or(place).to_owned(),
            }),
            [.., "Sources"] => {}
            _ => return Err(malformed()),
        }
    }
    Ok((candidates, offers))
}

impl Root<'_> {
    /// Those of `names` that a package list has.
    pub fn offered(&self, names: &[String], progress: Progress) -> Result<BTreeSet<String>> {
        let mut found = BTreeSet::new();
        for some in names.chunks(CHUNK) {
            let names: Vec<_> = some.iter().map(String::as_str).collect();
            let (_, offers) = versions(&self.script(VERSIONS, &names, progress)?)?;
            found.extend(offers.into_iter().map(|offer| offer.name));
        }
        Ok(found)
    }

    pub fn records(&self, wanted: &[String], progress: Progress) -> Result<Vec<Record>> {
        let mut records = Vec::new();
        for some in wanted.chunks(CHUNK) {
            let names: Vec<_> = some.iter().map(String::as_str).collect();
            records.extend(Record::parse_all(&self.script(RECORDS, &names, progress)?));
        }
        Ok(records)
    }

    fn satisfies(
        &self,
        version: &str,
        request: &PackageRequest,
        progress: Progress,
    ) -> Result<bool> {
        let Some(constraint) = &request.version else {
            return Ok(true);
        };
        let relation = match constraint.relation {
            Relation::Equal => "eq",
            Relation::AtLeast => "ge",
            Relation::AtMost => "le",
            Relation::Newer => "gt",
            Relation::Older => "lt",
        };
        let compare = ["/usr/bin/dpkg", "--compare-versions", version, relation];
        let words = compare.into_iter().chain([constraint.version.as_str()]);
        match self.execute(words, progress)?.code {
            0 => Ok(true),
            1 => Ok(false),
            _ => Err(malformed()),
        }
    }

    /// The offer that `apt-get install` would take for the request. APT prefers its own candidate.
    /// If that does not fit, the newest version that does counts, which `madison` prints first.
    fn choose<'o>(
        &self,
        offers: &'o [Offer],
        candidate: Option<&String>,
        request: &PackageRequest,
        progress: Progress,
    ) -> Result<Option<&'o Offer>> {
        let fits = |offer: &&Offer| {
            let wanted = request.repository.as_ref();
            wanted.is_none_or(|wanted| wanted.as_str() == offer.suite)
        };
        let is_candidate = |offer: &&Offer| Some(&offer.version) == candidate;
        let first = offers.iter().filter(fits).filter(is_candidate);
        for offer in first.chain(offers.iter().filter(fits)) {
            if self.satisfies(&offer.version, request, progress)? {
                return Ok(Some(offer));
            }
        }
        Ok(None)
    }

    /// Finds the packages with exactly the requested name, or those that a search finds.
    pub fn lookup(
        &self,
        request: &PackageRequest,
        only_name: bool,
        index: &Index,
        progress: Progress,
    ) -> Result<Lookup<PackageDetail>> {
        let source: SourceId = self.record.distribution.clone();
        let mut indexes = index.described(&source);
        if let Some(repository) = &request.repository {
            indexes.retain(|one| one.repository == repository.as_str());
        }
        for problem in &index.problems {
            progress(problem);
        }
        if indexes.iter().all(|one| one.published_at.is_none()) && !indexes.is_empty() {
            progress(
                "This environment has no package lists yet. `scud sources refresh` gets them.",
            );
            return Err(BackendFailure::Unavailable);
        }
        let names = if only_name {
            vec![request.name.to_string()]
        } else {
            let pattern = literal(request.name.as_str());
            let found = self.script(SEARCH, &[&pattern], progress)?;
            found.lines().map(str::to_owned).collect()
        };
        let mut chosen = Vec::new();
        for some in names.chunks(CHUNK) {
            let names: Vec<_> = some.iter().map(String::as_str).collect();
            let (candidates, offers) = versions(&self.script(VERSIONS, &names, progress)?)?;
            let mut by_name: BTreeMap<&str, Vec<Offer>> = BTreeMap::new();
            for offer in &offers {
                by_name.entry(&offer.name).or_default().push(offer.clone());
            }
            for (name, offers) in by_name {
                let candidate = candidates.get(name);
                chosen.extend(self.choose(&offers, candidate, request, progress)?.cloned());
            }
        }
        let wanted: Vec<_> = chosen
            .iter()
            .map(|offer| format!("{}={}", offer.name, offer.version))
            .collect();
        let records = self.records(&wanted, progress)?;
        let records: BTreeMap<_, _> = records
            .iter()
            .map(|record| ((record.get("Package"), record.get("Version")), record))
            .collect();
        let found = chosen
            .iter()
            .map(|offer| {
                let key = (Some(offer.name.as_str()), Some(offer.version.as_str()));
                let record = *records.get(&key).ok_or_else(malformed)?;
                detail(offer.clone(), record, &source)
            })
            .collect::<Result<_>>()?;
        Ok(Lookup { found, indexes })
    }
}

fn detail(offer: Offer, record: &Record, source: &SourceId) -> Result<PackageDetail> {
    let description = record.get("Description-en").or(record.get("Description"));
    Ok(PackageDetail {
        candidate: PackageCandidate {
            arch: record.required("Architecture")?.to_owned(),
            name: offer.name,
            source_id: source.clone(),
            repository: offer.suite,
            version_raw: offer.version,
            description: description.map(str::to_owned),
        },
        url: record.get("Homepage").map(str::to_owned),
        // The package lists of Debian and Ubuntu do not name licenses.
        licenses: None,
        download_size_raw: record.get("Size").map(|size| format!("{size} B")),
        installed_size_raw: record
            .get("Installed-Size")
            .map(|size| format!("{size} KiB")),
        raw: Some(RawRecord {
            adapter: "apt".parse().expect("a valid identifier"),
            // As the catalog names the same format.
            format: "deb822-1".to_owned(),
            text: record.text.clone(),
        }),
    })
}

/// A regular expression that matches the name literally. Only `.` and `+` are special in it.
fn literal(name: &str) -> String {
    name.replace('.', "[.]").replace('+', "[+]")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_keep_their_suite() {
        let text = "jq:\n1.7.1-3ubuntu0.24.04.4\n\n\
            \x20       jq | 1.7.1-3ubuntu0.24.04.4 | http://archive.ubuntu.com/ubuntu noble-updates/main amd64 Packages\n\
            \x20       jq | 1.7.1-3build1 | http://archive.ubuntu.com/ubuntu noble/main amd64 Packages\n";
        let (candidates, offers) = versions(text).unwrap();
        assert_eq!(candidates["jq"], "1.7.1-3ubuntu0.24.04.4");
        let suites: Vec<_> = offers.iter().map(|offer| offer.suite.as_str()).collect();
        assert_eq!(suites, ["noble-updates", "noble"]);
        assert_eq!(versions("").unwrap(), (BTreeMap::new(), Vec::new()));
        assert!(versions("jq:\n1\n\n jq | 1\n").is_err());
    }

    #[test]
    fn a_record_is_one_paragraph_without_its_long_text() {
        let text =
            "Package: jq\nVersion: 1:1.7\nDescription-en: short\n long: text\n .\n\nPackage: a\n";
        let records = Record::parse_all(text);
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].get("Version"), Some("1:1.7"));
        assert_eq!(records[0].get(" long"), None);
        assert_eq!(records[0].text, &text[..text.find("\n\n").unwrap()]);
        assert!(records[1].required("Version").is_err());
    }
}
