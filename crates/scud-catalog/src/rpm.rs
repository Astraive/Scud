//! Reads the metadata of an RPM repository: `repomd.xml` and the `primary` list that it names.

use std::{
    collections::BTreeSet,
    time::{Duration, UNIX_EPOCH},
};

use roxmltree::{Document, Node};
use scud_core::{Ecosystem, SourceDescriptor, SourceFailure, SourceProblem, Timestamp};

use crate::{
    failure,
    record::{Checksum, NamedFile, Record, damaged, may_mention},
};

/// The part of a verified `repomd.xml` that Scud needs.
pub struct Index {
    pub published_at: Timestamp,
    pub primary: NamedFile,
}

impl Index {
    /// Reads the signed text and makes sure that it is about the distribution of `source`.
    pub fn read(text: &str, source: &SourceDescriptor) -> Result<Self, SourceFailure> {
        let incomplete = |what: &str| {
            failure(
                SourceProblem::Incomplete,
                format!("the signed `repomd.xml` {what}"),
            )
        };
        let document = Document::parse(text).map_err(|_| incomplete("cannot be read"))?;
        let nodes = || document.descendants().filter(Node::is_element);
        let distributions: Vec<_> = nodes()
            .filter(|node| node.has_tag_name_of("distro"))
            .filter_map(|node| node.attribute("cpeid"))
            .collect();
        if !distributions.contains(&source.origin.as_str()) {
            return Err(failure(
                SourceProblem::WrongRelease,
                format!(
                    "the metadata is for `{}` instead of `{}`",
                    distributions.join(", "),
                    source.origin
                ),
            ));
        }
        let primary = nodes()
            .find(|node| node.has_tag_name_of("data") && node.attribute("type") == Some("primary"))
            .ok_or_else(|| incomplete("names no list of packages"))?;
        let value = |name| primary.child(name).and_then(|node| node.text());
        let named = || {
            let seconds: f64 = value("timestamp")?.parse().ok()?;
            let published_at =
                UNIX_EPOCH.checked_add(Duration::try_from_secs_f64(seconds).ok()?)?;
            let checksum = primary.checksum()?;
            let path = primary.child("location")?.attribute("href")?;
            Some(Self {
                published_at: published_at.into(),
                primary: NamedFile {
                    path: path.to_owned(),
                    checksum,
                    size: value("size")?.parse().ok()?,
                },
            })
        };
        let index =
            named().ok_or_else(|| incomplete("does not fully name its list of packages"))?;
        // The signature covers the path too, and still nothing else than a file below the
        // repository is ever asked for.
        let plain = |part: &str| {
            !part.is_empty()
                && !part.starts_with('.')
                && part
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "._+~-".contains(c))
        };
        if index.primary.path.split('/').all(plain) {
            Ok(index)
        } else {
            Err(incomplete("names a file outside the repository"))
        }
    }
}

/// Nothing that is signed says which architecture a repository is for, only its packages do. So a
/// list for other machines must not look like one that lacks a package.
pub fn check_architecture(text: &str, source: &SourceDescriptor) -> Result<(), SourceFailure> {
    let found: BTreeSet<_> = text
        .split("<package ")
        .skip(1)
        .filter_map(|record| record.split_once("<arch>")?.1.split_once("</arch>"))
        .map(|(arch, _)| arch.trim())
        .collect();
    let machine = |arch: &&str| !["noarch", "src", "nosrc"].contains(arch);
    let fits = found.contains(source.arch.as_str())
        || (found.contains("noarch") && !found.iter().any(machine));
    if fits || found.is_empty() {
        return Ok(());
    }
    let found: Vec<_> = found.into_iter().collect();
    Err(failure(
        SourceProblem::WrongRelease,
        format!(
            "it has packages for {} and none for {}",
            found.join(", "),
            source.arch
        ),
    ))
}

/// The packages of a `primary` list for this architecture, all of them unless it is `about` one
/// name. The list can have other architectures too.
pub fn records(
    text: &str,
    arch: &str,
    about: Option<&str>,
) -> impl Iterator<Item = Result<Record, SourceFailure>> {
    const END: &str = "</package>";
    text.split("<package ").skip(1).filter_map(move |rest| {
        let Some(length) = rest.find(END).map(|at| at + END.len()) else {
            return Some(Err(damaged()));
        };
        if !may_mention(&rest[..length], about) {
            return None;
        }
        let raw = format!("<package {}", &rest[..length]);
        match record(&raw, arch) {
            Some(Some(record)) => Some(record.checked(Ecosystem::Rpm)),
            Some(None) => None,
            None => Some(Err(damaged())),
        }
    })
}

/// `Some(None)` for a package that is for another architecture, or is source code.
fn record(raw: &str, arch: &str) -> Option<Option<Record>> {
    // One record is a complete document once its prefix has a meaning.
    let text = format!("<m xmlns:rpm=\"rpm\">{raw}</m>");
    let document = Document::parse(&text).ok()?;
    let package = document.root_element().first_element_child()?;
    let value = |name| {
        let text = package.child(name)?.text()?.trim();
        (!text.is_empty()).then(|| text.to_owned())
    };
    let found = value("arch")?;
    if ![arch, "noarch"].contains(&found.as_str()) {
        return Some(None);
    }
    let version = package.child("version")?;
    let part = |name| version.attribute(name);
    let epoch = part("epoch").filter(|epoch| *epoch != "0");
    let version = format!(
        "{}{}-{}",
        epoch.map_or_else(String::new, |epoch| format!("{epoch}:")),
        part("ver")?,
        part("rel")?
    );
    let format = package.child("format");
    let size = |name| {
        let bytes: u64 = package.child("size")?.attribute(name)?.parse().ok()?;
        Some(format!("{bytes} B"))
    };
    let provides = format.and_then(|format| format.child("provides"));
    let provides: Vec<_> = provides
        .iter()
        .flat_map(|provides| provides.children())
        .filter_map(|entry| entry.attribute("name"))
        .collect();
    Some(Some(Record {
        name: value("name")?,
        version,
        arch: found,
        checksum: package.checksum()?,
        description: value("summary"),
        provides: provides.join(" "),
        url: value("url"),
        licenses: format
            .and_then(|format| format.child("license")?.text())
            .map(|text| vec![text.to_owned()]),
        download_size: size("package"),
        installed_size: size("installed"),
        raw: raw.to_owned(),
    }))
}

/// Names without their namespace: a list of one distribution writes `rpm:license`, and the
/// prefix is free.
trait Named<'a> {
    fn has_tag_name_of(&self, name: &str) -> bool;
    fn child(&self, name: &str) -> Option<Node<'a, 'a>>;
    /// The digest in its `checksum` element.
    fn checksum(&self) -> Option<Checksum>;
}

impl<'a> Named<'a> for Node<'a, 'a> {
    fn has_tag_name_of(&self, name: &str) -> bool {
        self.tag_name().name() == name
    }

    fn child(&self, name: &str) -> Option<Node<'a, 'a>> {
        self.children().find(|node| node.has_tag_name_of(name))
    }

    fn checksum(&self) -> Option<Checksum> {
        let node = self.child("checksum")?;
        Checksum::read(node.attribute("type")?, node.text()?)
    }
}
