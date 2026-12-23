use serde::{Deserialize, Serialize};

use crate::{
    Domain, EffectiveSettings, EnvironmentPayload, Error, Inventory, Operation, PackageCandidate,
    PackageDetail, PackageIndex, Plan, Receipt, Retry, Status, TargetIdentity,
};

/// The version of `schemas/result-envelope.schema.json` that [`Envelope`] follows.
pub const SCHEMA_VERSION: u32 = 1;

/// The machine-readable result of one command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Envelope {
    pub schema_version: u32,
    /// Absent when the command line was too malformed to name one.
    pub operation: Option<Operation>,
    pub status: Status,
    /// Absent when the operation has no target or failed before one was resolved.
    pub target: Option<TargetIdentity>,
    /// Absent when the operation failed, except for a last known inventory.
    pub payload: Option<Payload>,
    pub diagnostics: Vec<Diagnostic>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Diagnostic {
    pub severity: Severity,
    pub code: String,
    pub domain: Domain,
    pub retry: Retry,
    /// For people. Its wording is not part of the contract.
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Severity {
    Warning,
    Error,
}

/// The result data. The envelope's operation says which kind it holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Payload {
    Search {
        candidates: Vec<PackageCandidate>,
        indexes: Vec<PackageIndex>,
    },
    Info {
        package: Box<PackageDetail>,
        indexes: Vec<PackageIndex>,
    },
    /// The package lists that were fetched.
    Refresh {
        indexes: Vec<PackageIndex>,
    },
    Inventory(Box<Inventory>),
    Settings(Box<EffectiveSettings>),
    Environment(Box<EnvironmentPayload>),
    /// A preview. Nothing was changed.
    Plan {
        plan: Box<Plan>,
    },
    Receipt {
        receipt: Box<Receipt>,
    },
    /// The recorded operations, oldest first.
    History {
        operations: Vec<Receipt>,
    },
}

impl Envelope {
    pub fn success(operation: Operation, target: Option<TargetIdentity>, payload: Payload) -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            operation: Some(operation),
            status: Status::Success,
            target,
            payload: Some(payload),
            diagnostics: Vec::new(),
        }
    }

    pub fn failure(error: &Error) -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            operation: error.operation,
            status: error.cause.status(),
            target: error.target.as_deref().cloned(),
            payload: None,
            diagnostics: vec![Diagnostic {
                severity: Severity::Error,
                code: error.cause.code().to_owned(),
                domain: error.cause.domain(),
                retry: error.cause.retry(),
                message: error.to_string(),
            }],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn completed(status: &str) -> Envelope {
        let json = serde_json::json!({
            "schemaVersion": 1, "operation": "search", "status": status,
            "target": null, "payload": null, "diagnostics": [],
        });
        serde_json::from_value(json).unwrap()
    }

    #[test]
    fn a_structured_result_and_its_exit_code_agree() {
        let codes = Status::PUBLISHED.map(|status| completed(status.name()).status.exit_code());
        assert_eq!(codes, [0, 2, 3, 4, 5, 6, 7]);
        // A completion from a newer Scud must not look like a success to this one.
        assert_eq!(completed("mostly-ok").status.exit_code(), 1);
    }
}
