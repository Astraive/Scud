use scud_core::{Generation, InstalledPackage, Observation, TargetIdentity, Timestamp};
use serde::{Deserialize, Serialize};

use crate::reconcile;

/// The format that this version writes. It reads every earlier one. Format 2 has gained values
/// since it was introduced. That is possible only until a release has written it.
pub const FORMAT: u32 = 2;

/// One stored inventory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Document {
    /// The format of the file that this was read from.
    pub format: u32,
    /// The Scud version and revision that wrote the file.
    pub written_by: String,
    pub target: TargetIdentity,
    pub observation: Observation,
    /// Set once the file has been upgraded, and kept from then on.
    pub upgraded_from: Option<Upgrade>,
}

/// What the file was before its last upgrade. Its contents are kept beside the file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Upgrade {
    pub format: u32,
    pub written_by: String,
}

/// Format 1 had neither changes nor ownership.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Format1 {
    format: u32,
    written_by: String,
    target: TargetIdentity,
    generation: Generation,
    first_observed_at: Timestamp,
    observed_at: Timestamp,
    packages: Vec<InstalledPackage>,
}

pub enum Unusable {
    Newer(u32),
    Invalid(String),
}

impl From<serde_json::Error> for Unusable {
    fn from(error: serde_json::Error) -> Self {
        Self::Invalid(error.to_string())
    }
}

/// Reads any known format.
pub fn parse(contents: &[u8]) -> Result<Document, Unusable> {
    #[derive(Deserialize)]
    struct Version {
        format: u32,
    }
    match serde_json::from_slice::<Version>(contents)?.format {
        FORMAT => Ok(serde_json::from_slice(contents)?),
        1 => {
            let old: Format1 = serde_json::from_slice(contents)?;
            Ok(Document {
                format: old.format,
                written_by: old.written_by.clone(),
                target: old.target,
                observation: Observation {
                    generation: Some(old.generation),
                    observed_at: old.observed_at,
                    ..reconcile(None, old.packages, old.first_observed_at, &[])
                },
                upgraded_from: Some(Upgrade {
                    format: old.format,
                    written_by: old.written_by,
                }),
            })
        }
        newer if newer > FORMAT => Err(Unusable::Newer(newer)),
        _ => Err(Unusable::Invalid("there is no such format".to_owned())),
    }
}
