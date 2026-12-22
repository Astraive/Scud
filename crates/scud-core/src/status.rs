use std::fmt;

use serde::{Deserialize, Serialize};

/// How a finished command ended. The process exit code follows from it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", from = "String")]
pub enum Status {
    Success,
    Unchanged,
    Rejected,
    Unauthorized,
    VerificationFailed,
    Partial,
    Failed,
    /// Read from a result that names a status this version does not know. Scud never writes it.
    Unknown,
}

impl Status {
    /// The published exit code table, in order. `Unknown` is not part of it.
    pub const PUBLISHED: [Self; 7] = [
        Self::Success,
        Self::Rejected,
        Self::Unchanged,
        Self::Unauthorized,
        Self::VerificationFailed,
        Self::Partial,
        Self::Failed,
    ];

    pub fn exit_code(self) -> u8 {
        match self {
            Self::Success => 0,
            Self::Unknown => 1,
            Self::Rejected => 2,
            Self::Unchanged => 3,
            Self::Unauthorized => 4,
            Self::VerificationFailed => 5,
            Self::Partial => 6,
            Self::Failed => 7,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Success => "success",
            Self::Unchanged => "unchanged",
            Self::Rejected => "rejected",
            Self::Unauthorized => "unauthorized",
            Self::VerificationFailed => "verification-failed",
            Self::Partial => "partial",
            Self::Failed => "failed",
            Self::Unknown => "unknown",
        }
    }

    pub fn meaning(self) -> &'static str {
        match self {
            Self::Success => {
                "The command did what was asked. A search without a match is a success."
            }
            Self::Unchanged => "The backend confirmed that nothing had to change.",
            Self::Rejected => "Scud refused the request, settings or target. Nothing changed.",
            Self::Unauthorized => "A policy or the backend's permissions do not allow the request.",
            Self::VerificationFailed => "An artifact or signature did not verify.",
            Self::Partial => "Some changes were made and some were not. Reconcile before retrying.",
            Self::Failed => {
                "The backend was unavailable, failed or reported a state Scud does not know."
            }
            Self::Unknown => "The outcome is not known.",
        }
    }
}

impl From<String> for Status {
    fn from(name: String) -> Self {
        Self::PUBLISHED
            .into_iter()
            .find(|status| status.name() == name)
            .unwrap_or(Self::Unknown)
    }
}

impl fmt::Display for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(self.name())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn every_published_status_has_its_own_exit_code() {
        let codes: BTreeSet<u8> = Status::PUBLISHED.map(Status::exit_code).into();
        assert_eq!(codes.len(), Status::PUBLISHED.len());
        assert!(!codes.contains(&Status::Unknown.exit_code()));
        assert_eq!(
            Status::PUBLISHED
                .into_iter()
                .filter(|status| status.exit_code() == 0)
                .collect::<Vec<_>>(),
            [Status::Success]
        );
    }

    #[test]
    fn statuses_round_trip_by_name() {
        for status in Status::PUBLISHED {
            let json = serde_json::to_string(&status).unwrap();
            assert_eq!(json, format!("{:?}", status.name()));
            assert_eq!(serde_json::from_str::<Status>(&json).unwrap(), status);
        }
    }

    #[test]
    fn a_status_outside_the_table_cannot_exit_successfully() {
        for name in ["mostly-ok", "Success", "", "unknown"] {
            let status = Status::from(name.to_owned());
            assert_eq!(status, Status::Unknown);
            assert_eq!(status.exit_code(), 1);
        }
    }
}
