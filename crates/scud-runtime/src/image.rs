use scud_core::{BaseImage, EnvironmentError, ImageDigest, Repository, SourceId};
use serde::Deserialize;

use crate::Result;

/// The images that roots may start from.
///
/// This list is the decision to trust an origin and one exact content. An image that a registry
/// offers under the same tag later, or that already lies in the local storage, is not in it.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ApprovedImages {
    images: Vec<Entry>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Entry {
    distribution: SourceId,
    release: String,
    origin: String,
    tag: String,
    index_digest: ImageDigest,
    platforms: Vec<Platform>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Platform {
    arch: String,
    package_arch: String,
    manifest_digest: ImageDigest,
    /// The compressed layers together, as the manifest states them.
    #[serde(default)]
    download_bytes: Option<u64>,
    repositories: Vec<Repository>,
}

/// One approved image for one architecture, and what has to be found inside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovedImage {
    pub distribution: SourceId,
    pub release: String,
    pub arch: String,
    pub image: BaseImage,
    pub package_arch: String,
    /// `None` when nobody has looked it up.
    pub download_bytes: Option<u64>,
    pub repositories: Vec<Repository>,
}

impl ApprovedImages {
    /// The images that this version of Scud was reviewed with.
    pub fn built_in() -> Self {
        Self::from_json(include_str!("../images.json")).expect("checked by a test")
    }

    pub fn from_json(text: &str) -> serde_json::Result<Self> {
        serde_json::from_str(text)
    }

    /// Finds the one image for this release and architecture. It asks no registry.
    pub fn select(
        &self,
        distribution: &SourceId,
        release: &str,
        arch: &str,
    ) -> Result<ApprovedImage> {
        self.images
            .iter()
            .filter(|entry| entry.distribution == *distribution && entry.release == release)
            .find_map(|entry| {
                let platform = entry
                    .platforms
                    .iter()
                    .find(|platform| platform.arch == arch)?;
                Some(ApprovedImage {
                    distribution: entry.distribution.clone(),
                    release: entry.release.clone(),
                    arch: platform.arch.clone(),
                    image: BaseImage {
                        origin: entry.origin.clone(),
                        tag: entry.tag.clone(),
                        index_digest: entry.index_digest.clone(),
                        manifest_digest: platform.manifest_digest.clone(),
                    },
                    package_arch: platform.package_arch.clone(),
                    download_bytes: platform.download_bytes,
                    repositories: platform.repositories.clone(),
                })
            })
            .ok_or_else(|| EnvironmentError::ImageNotApproved {
                distribution: distribution.clone(),
                release: release.to_owned(),
                arch: arch.to_owned(),
            })
    }

    /// Any approved image for this architecture, to try a container with.
    pub fn any(&self, arch: &str) -> Option<ApprovedImage> {
        self.images
            .iter()
            .find_map(|entry| self.select(&entry.distribution, &entry.release, arch).ok())
    }
}
