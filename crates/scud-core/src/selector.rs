use std::{fmt, str::FromStr};

use serde::{Deserialize, Serialize};

use crate::{IdentifierError, PackageName, RepositoryName, SourceId};

/// A package request as typed: `[source:][repository/]name[<relation>version]`, for example `jq`,
/// `ubuntu:jq`, `extra/jq` or `arch:jq>=1.7`.
///
/// Parsing splits the text and nothing more. It does not look anything up, and the version stays
/// in the backend's own syntax because only the backend can compare it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageSelector {
    pub source: Option<SourceId>,
    pub repository: Option<RepositoryName>,
    pub name: PackageName,
    pub version: Option<VersionConstraint>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionConstraint {
    pub relation: Relation,
    pub version: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Relation {
    #[serde(rename = "=")]
    Equal,
    #[serde(rename = ">=")]
    AtLeast,
    #[serde(rename = "<=")]
    AtMost,
    #[serde(rename = ">")]
    Newer,
    #[serde(rename = "<")]
    Older,
}

impl Relation {
    /// Two-character relations come first so that `>=` is not read as `>`.
    const SYMBOLS: [(&'static str, Self); 5] = [
        (">=", Self::AtLeast),
        ("<=", Self::AtMost),
        ("=", Self::Equal),
        (">", Self::Newer),
        ("<", Self::Older),
    ];
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SelectorError {
    #[error(transparent)]
    Identifier(#[from] IdentifierError),
    #[error("{0:?} is not a valid version: use ASCII letters, digits and `.:_+~^-`")]
    Version(String),
}

impl FromStr for PackageSelector {
    type Err = SelectorError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        // Split the version off first: a native version may itself hold a colon (its epoch).
        let (head, version) = match text.find(['<', '>', '=']) {
            Some(at) => (&text[..at], Some(parse_constraint(&text[at..])?)),
            None => (text, None),
        };
        let (source, name) = match head.split_once(':') {
            Some((source, name)) => (Some(source.parse()?), name),
            None => (None, head),
        };
        let (repository, name) = match name.split_once('/') {
            Some((repository, name)) => (Some(repository.parse()?), name),
            None => (None, name),
        };
        Ok(Self {
            source,
            repository,
            name: name.parse()?,
            version,
        })
    }
}

fn parse_constraint(text: &str) -> Result<VersionConstraint, SelectorError> {
    let (relation, version) = Relation::SYMBOLS
        .iter()
        .find_map(|(symbol, relation)| Some((*relation, text.strip_prefix(symbol)?)))
        .ok_or_else(|| SelectorError::Version(text.to_owned()))?;
    let valid = !version.is_empty()
        && version
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || ".:_+~^-".contains(c));
    if !valid {
        return Err(SelectorError::Version(version.chars().take(128).collect()));
    }
    Ok(VersionConstraint {
        relation,
        version: version.to_owned(),
    })
}

impl fmt::Display for PackageSelector {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(source) = &self.source {
            write!(f, "{source}:")?;
        }
        if let Some(repository) = &self.repository {
            write!(f, "{repository}/")?;
        }
        write!(f, "{}", self.name)?;
        if let Some(VersionConstraint { relation, version }) = &self.version {
            let symbol = Relation::SYMBOLS
                .iter()
                .find(|(_, candidate)| candidate == relation)
                .map_or("", |(symbol, _)| symbol);
            write!(f, "{symbol}{version}")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> PackageSelector {
        text.parse().unwrap()
    }

    #[test]
    fn explicit_choices_stay_separate_fields() {
        let plain = parse("jq");
        assert_eq!(plain.source, None);
        assert_eq!(plain.name.as_str(), "jq");
        assert_eq!(plain.version, None);

        let qualified = parse("ubuntu:jq");
        assert_eq!(qualified.source, Some("ubuntu".parse().unwrap()));
        assert_eq!(qualified.repository, None);
        assert_eq!(qualified.name.as_str(), "jq");

        let repository = parse("arch:extra/jq");
        assert_eq!(repository.source, Some("arch".parse().unwrap()));
        assert_eq!(repository.repository, Some("extra".parse().unwrap()));
        assert_eq!(repository.name.as_str(), "jq");

        let constrained = parse("ubuntu-24.04:libstdc++6>=1:14.2-0ubuntu1~24");
        assert_eq!(constrained.source, Some("ubuntu-24.04".parse().unwrap()));
        assert_eq!(constrained.name.as_str(), "libstdc++6");
        assert_eq!(
            constrained.version,
            Some(VersionConstraint {
                relation: Relation::AtLeast,
                version: "1:14.2-0ubuntu1~24".into()
            })
        );
    }

    #[test]
    fn every_relation_survives_display() {
        for text in ["jq=1", "jq>=1", "jq<=1", "extra/jq>1", "arch:jq<1:2.0-1"] {
            assert_eq!(parse(text).to_string(), text);
        }
    }

    #[test]
    fn malformed_selectors_are_refused() {
        for text in [
            "",
            ":jq",
            "arch:",
            "a:b:jq",
            "Arch:jq",
            "-jq",
            "../jq",
            "/usr/bin/jq",
            "usr/bin/jq",
            "extra/",
            "extra/arch:jq",
            "j q",
            "jq=",
            "jq>>1",
            "jq==1",
            "jq=1 2",
            "jq\n",
            "=1",
        ] {
            assert!(
                text.parse::<PackageSelector>().is_err(),
                "accepted {text:?}"
            );
        }
    }
}
