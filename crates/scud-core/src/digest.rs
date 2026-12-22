use std::{
    fmt,
    fs::File,
    io::{self, BufRead, BufReader},
    path::Path,
};

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use crate::InstalledPackage;

/// A SHA-256, written as 64 lowercase hexadecimal digits.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Digest(String);

#[derive(Debug, thiserror::Error)]
#[error("a SHA-256 has 64 lowercase hexadecimal digits")]
pub struct DigestError;

impl Digest {
    pub fn of(contents: impl AsRef<[u8]>) -> Self {
        Self::finish(Sha256::new_with_prefix(contents))
    }

    pub fn of_file(path: &Path) -> io::Result<Self> {
        let mut state = Sha256::new();
        let mut file = BufReader::with_capacity(1 << 16, File::open(path)?);
        loop {
            let contents = file.fill_buf()?;
            if contents.is_empty() {
                break;
            }
            state.update(contents);
            let read = contents.len();
            file.consume(read);
        }
        Ok(Self::finish(state))
    }

    /// The digest of a value's JSON with sorted keys, so the order of fields never matters.
    pub(crate) fn of_value(value: &impl Serialize) -> Self {
        // A `Value` keeps its keys sorted. None of the types used here can fail to serialize.
        let sorted = serde_json::to_value(value).expect("a plain data structure");
        Self::of(sorted.to_string())
    }

    /// The state that a plan depends on: every package with its version, architecture and reason.
    pub fn of_inventory(packages: &[InstalledPackage]) -> Self {
        let mut sorted: Vec<_> = packages.iter().collect();
        sorted.sort();
        Self::of_value(&sorted)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    fn finish(state: Sha256) -> Self {
        Self(
            state
                .finalize()
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect(),
        )
    }
}

impl TryFrom<String> for Digest {
    type Error = DigestError;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        let valid =
            text.len() == 64 && text.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f'));
        valid.then_some(Self(text)).ok_or(DigestError)
    }
}

impl From<Digest> for String {
    fn from(digest: Digest) -> Self {
        digest.0
    }
}

impl fmt::Display for Digest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
