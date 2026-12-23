//! One package, whatever the format of the list that it stands in.

use scud_core::{
    Digest, Ecosystem, PackageCandidate, PackageDetail, PackageName, RawRecord, Relation,
    RepositoryName, SourceDescriptor, SourceFailure, SourceProblem, VersionConstraint,
};

use crate::{failure, version};

pub struct Record {
    pub name: String,
    pub version: String,
    pub arch: String,
    pub sha256: Digest,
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
        "a package list has a record without a valid name, version, architecture or SHA-256"
            .to_owned(),
    )
}
