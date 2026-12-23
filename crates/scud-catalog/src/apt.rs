//! Reads the metadata of a Debian-style repository: `InRelease` and `Packages`.

use std::{collections::BTreeMap, time::SystemTime};

use scud_core::{
    Ecosystem, RepositoryName, SourceDescriptor, SourceFailure, SourceProblem, Timestamp,
};

use crate::{
    failure,
    record::{Checksum, NamedFile, Record, damaged, may_mention},
};

/// The part of a verified `InRelease` that Scud needs.
pub struct Release {
    pub published_at: Timestamp,
    pub valid_until: Option<Timestamp>,
    files: BTreeMap<String, (Checksum, u64)>,
    by_hash: bool,
}

impl Release {
    /// Reads the signed text and makes sure that it is about the release of `source`.
    pub fn read(text: &str, source: &SourceDescriptor) -> Result<Self, SourceFailure> {
        let incomplete = |what: &str| {
            failure(
                SourceProblem::Incomplete,
                format!("the signed release file {what}"),
            )
        };
        let stanza = Stanza(text);
        let field = |name| stanza.field(name);
        let wrong = |field: &str, found: &str, wanted: &str| {
            Err(failure(
                SourceProblem::WrongRelease,
                format!("the metadata has the {field} `{found}` instead of `{wanted}`"),
            ))
        };
        let wanted = source.suite.as_deref().unwrap_or_default();
        let origin = field("Origin").unwrap_or_default();
        if origin != source.origin {
            return wrong("origin", origin, &source.origin);
        }
        // Debian's `Suite` moves on with each release, and its `Codename` stays. Ubuntu writes the
        // code name of the release into its `noble-updates` too, which is another suite.
        let (codename, suite) = (
            field("Codename").unwrap_or_default(),
            field("Suite").unwrap_or_default(),
        );
        let is_pocket = suite
            .strip_prefix(codename)
            .is_some_and(|rest| rest.starts_with('-'));
        if suite != wanted && (codename != wanted || is_pocket) {
            return wrong("suite", &format!("{suite}, {codename}"), wanted);
        }
        // `12` covers its point releases. A rolling release has no version.
        if let Some(version) = field("Version") {
            let rest = version.strip_prefix(source.release.as_str());
            if !rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('.')) {
                return wrong("version", version, &source.release);
            }
        }
        let has = |name, wanted: &str| {
            field(name).is_some_and(|list| list.split_whitespace().any(|item| item == wanted))
        };
        if !has("Architectures", &source.arch) {
            let found = field("Architectures").unwrap_or_default();
            return wrong("architectures", found, &source.arch);
        }
        let published_at = field("Date")
            .and_then(date)
            .ok_or_else(|| incomplete("has no date"))?;
        let valid_until = match field("Valid-Until") {
            Some(text) => Some(date(text).ok_or_else(|| incomplete("has no readable end date"))?),
            None => None,
        };
        let mut files = BTreeMap::new();
        for line in stanza.list("SHA256") {
            let mut words = line.split_whitespace();
            let (Some(sha256), Some(size), Some(path), None) =
                (words.next(), words.next(), words.next(), words.next())
            else {
                return Err(incomplete("has a damaged list of files"));
            };
            let checksum = Checksum::read("sha256", sha256);
            let (Some(checksum), Ok(size)) = (checksum, size.parse()) else {
                return Err(incomplete("has a damaged list of files"));
            };
            files.insert(path.to_owned(), (checksum, size));
        }
        Ok(Self {
            published_at,
            valid_until,
            files,
            by_hash: field("Acquire-By-Hash") == Some("yes"),
        })
    }

    /// The compressed package list of one repository. Every distribution offers it with gzip.
    pub fn page(
        &self,
        repository: &RepositoryName,
        arch: &str,
    ) -> Result<NamedFile, SourceFailure> {
        let directory = format!("{repository}/binary-{arch}");
        let path = format!("{directory}/Packages.gz");
        let (checksum, size) = self.files.get(&path).cloned().ok_or_else(|| {
            failure(
                SourceProblem::WrongRelease,
                format!("the release has no `{path}`"),
            )
        })?;
        Ok(NamedFile {
            // An address with the digest keeps working while the mirror gets a newer list.
            path: match checksum.sha256() {
                Some(sha256) if self.by_hash => {
                    format!("{directory}/by-hash/SHA256/{sha256}")
                }
                _ => path,
            },
            checksum,
            size,
        })
    }
}

/// `Thu, 25 Apr 2024 15:10:33 UTC`. Debian leaves out the zero of a day with one digit, and Ubuntu
/// the one of an hour.
fn date(text: &str) -> Option<Timestamp> {
    let words: Vec<_> = text.split_whitespace().collect();
    let [weekday, day, month, year, time, zone] = words.as_slice() else {
        return None;
    };
    if !matches!(*zone, "UTC" | "GMT" | "+0000") {
        return None;
    }
    let text = format!("{weekday} {day:0>2} {month} {year} {time:0>8} GMT");
    httpdate::parse_http_date(&text)
        .ok()
        .map(|time: SystemTime| time.into())
}

/// One block of `Name: value` lines. An indented line continues the one before.
#[derive(Clone, Copy)]
struct Stanza<'t>(&'t str);

impl<'t> Stanza<'t> {
    fn field(&self, name: &str) -> Option<&'t str> {
        self.0
            .lines()
            .find_map(|line| line.strip_prefix(name)?.strip_prefix(':'))
            .map(str::trim)
            .filter(|value| !value.is_empty())
    }

    /// The indented lines below a field.
    fn list(&self, name: &str) -> impl Iterator<Item = &'t str> {
        let start = format!("{name}:");
        self.0
            .lines()
            .skip_while(move |line| line.trim_end() != start)
            .skip(1)
            .take_while(|line| line.starts_with(' '))
    }
}

/// The packages of a list, all of them unless it is `about` one name.
pub fn records(
    text: &str,
    arch: &str,
    about: Option<&str>,
) -> impl Iterator<Item = Result<Record, SourceFailure>> {
    text.split("\n\n")
        .map(str::trim_end)
        .filter(move |block| !block.is_empty() && may_mention(block, about))
        .map(move |block| {
            record(block, arch)
                .ok_or_else(damaged)?
                .checked(Ecosystem::Apt)
        })
}

fn record(block: &str, arch: &str) -> Option<Record> {
    let stanza = Stanza(block);
    let field = |name| stanza.field(name).map(str::to_owned);
    let size = |name, unit: &str| {
        let number: u64 = stanza.field(name)?.parse().ok()?;
        Some(format!("{number} {unit}"))
    };
    Some(Record {
        name: field("Package")?,
        version: field("Version")?,
        arch: field("Architecture").filter(|found| [arch, "all"].contains(&found.as_str()))?,
        checksum: Checksum::read("sha256", stanza.field("SHA256")?)?,
        description: field("Description"),
        provides: field("Provides").unwrap_or_default(),
        url: field("Homepage"),
        // Debian keeps licenses in a file of the package, and not in the list.
        licenses: None,
        download_size: size("Size", "B"),
        installed_size: size("Installed-Size", "KiB"),
        raw: block.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_date_can_have_numbers_with_one_digit() {
        for (text, expected) in [
            ("Thu, 25 Apr 2024 15:10:33 UTC", "2024-04-25T15:10:33Z"),
            ("Wed, 02 Dec 2026  4:58:30 UTC", "2026-12-02T04:58:30Z"),
            ("Wed,  2 Dec 2026 04:58:30 +0000", "2026-12-02T04:58:30Z"),
        ] {
            assert_eq!(date(text).unwrap().to_string(), expected, "{text}");
        }
        for text in [
            "",
            "Wed, 02 Dec 2026 04:58:30 CET",
            "Wed, 02 Dec 2026 4 UTC",
        ] {
            assert_eq!(date(text), None, "{text}");
        }
    }
}
