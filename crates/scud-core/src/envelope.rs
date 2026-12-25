use serde::{Deserialize, Serialize};

use crate::{
    CatalogDetail, CatalogEntry, Cause, Domain, EffectiveSettings, EnvironmentPayload, Error,
    ExportChange, HandlerChange, InspectedExport, Inventory, Operation, PackageIndex, PendingPlan,
    Plan, Receipt, Recovery, Release, Removal, Requester, Retention, Retry, Routing, SourceReport,
    SourceReview, SourceSwitch, Status, TargetIdentity,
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
        /// One part of all matches, which are `total`. It begins after `offset` of them.
        candidates: Vec<CatalogEntry>,
        total: usize,
        offset: usize,
        indexes: Vec<PackageIndex>,
        /// Every source that the request was about, with what decides whether it counts.
        sources: Vec<SourceReport>,
    },
    Info {
        package: Box<CatalogDetail>,
        indexes: Vec<PackageIndex>,
        sources: Vec<SourceReport>,
    },
    /// The package lists that were fetched.
    Refresh {
        indexes: Vec<PackageIndex>,
        sources: Vec<SourceReport>,
    },
    SourceReview {
        review: Box<SourceReview>,
    },
    SourceSwitch {
        switch: Box<SourceSwitch>,
    },
    Sources {
        sources: Vec<SourceReport>,
    },
    Inventory(Box<Inventory>),
    Settings(Box<EffectiveSettings>),
    Environment(Box<EnvironmentPayload>),
    /// A preview. Nothing was changed.
    Plan {
        plan: Box<Plan>,
        /// How the package was chosen. `None` when there was nothing to choose from: no source is
        /// configured, or the request is not an installation.
        routing: Option<Box<Routing>>,
        /// Whoever asks for the change. `None` for an update.
        requester: Option<Requester>,
        /// What else ends with a removal, and what stays. `None` for any other change.
        removal: Option<Box<Removal>>,
        /// The way back, or why there would be none. `None` for a refused change.
        recovery: Option<Recovery>,
        /// The operations that a repair would finish.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        repairs: Vec<String>,
    },
    /// An installation that waits for an environment. Nothing was solved or created.
    PendingPlan {
        pending: Box<PendingPlan>,
        routing: Box<Routing>,
    },
    /// Why nothing was chosen.
    Routing {
        routing: Box<Routing>,
    },
    Receipt {
        receipt: Box<Receipt>,
        /// What became of the exports that start a program of the changed packages.
        exports: Vec<ExportChange>,
    },
    /// Why a package stays.
    Retention {
        retention: Box<Retention>,
    },
    /// A request that was taken back.
    Release {
        release: Box<Release>,
    },
    Export {
        change: Box<ExportChange>,
    },
    Exports {
        exports: Vec<InspectedExport>,
    },
    /// Which program opens a type of file.
    Handler {
        handler: Box<HandlerChange>,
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

    /// Something that did not stop the operation, and that its result has to be read with.
    pub fn warn(&mut self, cause: &Cause) {
        self.diagnostics
            .push(Diagnostic::new(Severity::Warning, cause));
    }

    pub fn failure(error: &Error) -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            operation: error.operation,
            status: error.cause.status(),
            target: error.target.as_deref().cloned(),
            payload: None,
            diagnostics: vec![Diagnostic::new(Severity::Error, &error.cause)],
        }
    }
}

impl Diagnostic {
    pub fn new(severity: Severity, cause: &Cause) -> Self {
        Self {
            severity,
            code: cause.code().to_owned(),
            domain: cause.domain(),
            retry: cause.retry(),
            message: cause.to_string(),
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
