//! One package, whatever the format of the list that it stands in.

use scud_core::{
    Digest, Ecosystem, PackageCandidate, PackageDetail, PackageName, RawRecord, Relation,
    RepositoryName, SourceDescriptor, SourceFailure, SourceProblem, VersionConstraint,
};
use sha2::{Digest as _, Sha512};

use crate::{failure, version};

/// A SHA-256 or SHA-512, whichever a list uses. A weaker one does not count.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Checksum {
    Sha256(Digest),
    Sha512(String),
}

impl Checksum {
    pub fn read(kind: &str, text: &str) -> Option<Self> {
        let plain = |c: u8| matches!(c, b'0'..=b'9' | b'a'..=b'f');
        match kind {
            "sha256" => Digest::try_from(text.to_owned()).ok().map(Self::Sha256),
            "sha512" => (text.len() == 128 && text.bytes().all(plain))
                .then(|| Self::Sha512(text.to_owned())),
            _ => None,
        }
    }

    pub fn is_of(&self, contents: &[u8]) -> bool {
        match self {
            Self::Sha256(digest) => Digest::of(contents) == *digest,
            Self::Sha512(text) => {
                let digest = Sha512::digest(contents);
                let found: String = digest.iter().map(|byte| format!("{byte:02x}")).collect();
                found == *text
            }
        }
    }

    pub fn sha256(&self) -> Option<Digest> {
        match self {
            Self::Sha256(digest) => Some(digest.clone()),
            Self::Sha512(_) => None,
        }
    }
}

/// A file that signed metadata names by its digest.
pub struct NamedFile {
    /// Below the address of the metadata.
    pub path: String,
    pub checksum: Checksum,
    pub size: u64,
}

pub struct Record {
    pub name: String,
    pub version: String,
    pub arch: String,
    pub checksum: Checksum,
    pub description: Option<String>,
    /// The names that it provides besides its own, in any form that contains them.
    pub provides: String,
    pub url: Option<String>,
    pub licenses: Option<Vec<String>>,
    pub download_size: Option<String>,
    pub installed_size: Option<String>,
    /// All of it, as the list has it.
    pub raw: String,
}

impl Record {
    /// Refuses a record without a usable identity or digest: a list with one is damaged.
    pub fn checked(self, ecosystem: Ecosystem) -> Result<Self, SourceFailure> {
        let valid = self.name.parse::<PackageName>().is_ok()
            && version::compare(ecosystem, &self.version, &self.version).is_some();
        if valid { Ok(self) } else { Err(damaged()) }
    }

    /// Like pacman's search: the name, provided names and the description, in any case.
    pub fn mentions(&self, name: &str) -> bool {
        let name = name.to_lowercase();
        let description = self.description.as_deref().unwrap_or_default();
        [&self.name, &self.provides, description]
            .iter()
            .any(|text| text.to_lowercase().contains(&name))
    }

    pub fn satisfies(&self, ecosystem: Ecosystem, wanted: Option<&VersionConstraint>) -> bool {
        let Some(VersionConstraint { relation, version }) = wanted else {
            return true;
        };
        version::compare(ecosystem, &self.version, version).is_some_and(|order| match relation {
            Relation::Equal => order.is_eq(),
            Relation::AtLeast => order.is_ge(),
            Relation::AtMost => order.is_le(),
            Relation::Newer => order.is_gt(),
            Relation::Older => order.is_lt(),
        })
    }

    pub fn into_detail(
        self,
        source: &SourceDescriptor,
        repository: &RepositoryName,
    ) -> PackageDetail {
        let format = match source.ecosystem {
            Ecosystem::Apt => "deb822-1",
            Ecosystem::Rpm => "rpm-md-1",
        };
        let adapter = source.ecosystem.to_string();
        PackageDetail {
            candidate: PackageCandidate {
                name: self.name,
                source_id: source.id.clone(),
                repository: repository.to_string(),
                version_raw: self.version,
                arch: self.arch,
                description: self.description,
            },
            url: self.url,
            licenses: self.licenses,
            download_size_raw: self.download_size,
            installed_size_raw: self.installed_size,
            raw: Some(RawRecord {
                adapter: adapter.parse().expect("a valid identifier"),
                format: format.to_owned(),
                text: self.raw,
            }),
        }
    }
}

pub fn damaged() -> SourceFailure {
    failure(
        SourceProblem::Incomplete,
        "a package list has a record without a valid name, version, architecture or digest"
            .to_owned(),
    )
}

/// Whether a block of a list can be about `name`, before anything of it is read. That is far
/// quicker, and most of a list is about something else.
pub fn may_mention(block: &str, name: Option<&str>) -> bool {
    name.is_none_or(|name| {
        block
            .to_ascii_lowercase()
            .contains(&name.to_ascii_lowercase())
    })
}
