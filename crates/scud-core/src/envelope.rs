use serde::{Deserialize, Serialize};

use crate::{
    CatalogDetail, CatalogEntry, Cause, Diagnosis, Domain, EffectiveSettings, EnvironmentPayload,
    Error, ExportChange, HandlerChange, InspectedExport, Inspection, Inventory, Operation,
    OutcomeState, PackageIndex, PendingPlan, Plan, Receipt, Recovery, Release, Removal, Requester,
    Retention, Retry, Routing, SourceReport, SourceReview, SourceSwitch, Status, TargetIdentity,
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
        /// The way back, or why there would be none. `None` for a plan that cannot be approved now.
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
    Roots(RootResults),
    /// What needs attention. Nothing was changed or started.
    Diagnosis(Diagnosis),
    /// One operation without what is about a person.
    Inspection(Box<Inspection>),
}

/// What became of each root: the environments of one user, and the host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RootResults {
    /// Whose environments they are. Nobody else's are here.
    pub owner_uid: u32,
    /// The complete result of each root, in the order of their turns.
    pub roots: Vec<Envelope>,
}

impl RootResults {
    /// How the whole command ended. It is only a success if every root had one. What may have
    /// changed something is never called a refusal, which would say that nothing changed.
    pub fn status(&self) -> Status {
        let as_asked = |status| matches!(status, Status::Success | Status::Unchanged);
        let refusals = self.roots.iter().map(|root| root.status);
        let refusals = refusals.filter(|status| !as_asked(*status));
        let Some(worst) = refusals.max_by_key(|status| status.exit_code()) else {
            let mut roots = self.roots.iter();
            return match roots.all(|root| root.status == Status::Unchanged) {
                true => Status::Unchanged,
                false => Status::Success,
            };
        };
        match self.roots.iter().any(Envelope::may_have_changed) {
            true => Status::Partial,
            false => worst,
        }
    }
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

    /// Whether a package may be another one now, or was after an earlier run of the same request.
    fn may_have_changed(&self) -> bool {
        let is_change = match &self.payload {
            Some(Payload::Receipt { receipt, .. }) => {
                let state = receipt.outcome.as_ref().map(|outcome| outcome.state);
                receipt.approval.is_some() && state != Some(OutcomeState::NotApplied)
            }
            _ => false,
        };
        is_change || self.status == Status::Partial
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

    /// A result with a receipt. `state` is what was found afterwards.
    fn received(status: &str, state: Option<&str>, approved: bool) -> Envelope {
        let sha256 = "a".repeat(64);
        let plan = format!("1-{0}-{0}-{0}-{sha256}", "a".repeat(8));
        let time = "2026-12-25T00:00:00Z";
        let outcome = state.map(|state| {
            serde_json::json!({ "state": state, "observedAt": time, "changes": [], "problems": [] })
        });
        let approval = approved.then(|| {
            serde_json::json!({
                "plan": plan, "actorUid": 0, "method": "plan-id", "approvedAt": time,
            })
        });
        let receipt: Receipt = serde_json::from_value(serde_json::json!({
            "operationId": "one", "approval": approval, "evidence": [], "startedAt": time,
            "completion": null, "outcome": outcome,
            "plan": {
                "id": plan, "change": "update", "package": null,
                "target": {
                    "environmentId": "native", "name": "native", "backend": "pacman",
                    "scope": "system", "generation": null,
                },
                "policy": { "revision": 1, "sources": [] },
                "inputs": { "authority": {}, "installed": sha256, "packageLists": {} },
                "nothingToDo": false, "actions": [], "trust": [], "blockers": [],
                "requiresRoot": true, "leftovers": null,
                "impact": {
                    "downloadBytes": null, "cached": [], "installedChangeRaw": null,
                    "services": null, "restartRequired": null,
                },
            },
        }))
        .unwrap();
        Envelope {
            payload: Some(Payload::Receipt {
                receipt: Box::new(receipt),
                exports: Vec::new(),
            }),
            ..completed(status)
        }
    }

    #[test]
    fn several_roots_are_a_success_only_together_and_never_a_refusal_after_a_change() {
        // Everything that can become of one root, and whether its packages may be others now.
        let ends = [
            (completed("success"), false),
            (received("success", Some("succeeded"), true), true),
            (received("unchanged", Some("unchanged"), false), false),
            // The answer to a request that was carried out before.
            (received("unchanged", Some("succeeded"), true), true),
            (completed("rejected"), false),
            (completed("unauthorized"), false),
            (completed("verification-failed"), false),
            (completed("failed"), false),
            (received("failed", Some("not-applied"), true), false),
            (received("failed", None, true), true),
            (received("partial", Some("needs-repair"), true), true),
            (completed("partial"), true),
        ];
        let count = ends.len();
        for number in 0..count.pow(3) {
            let chosen = [
                number / count / count,
                number / count % count,
                number % count,
            ];
            let chosen = chosen.map(|index| &ends[index]);
            let roots: Vec<_> = chosen.iter().map(|(root, _)| root.clone()).collect();
            let has_changed = chosen.iter().any(|(_, changed)| *changed);
            let statuses: Vec<_> = roots.iter().map(|root| root.status).collect();
            let results = RootResults {
                owner_uid: 0,
                roots,
            };
            let as_asked = |status: &Status| [Status::Success, Status::Unchanged].contains(status);
            let expected = if statuses.iter().all(|status| *status == Status::Unchanged) {
                Status::Unchanged
            } else if statuses.iter().all(as_asked) {
                Status::Success
            } else if has_changed {
                Status::Partial
            } else {
                // One of the reasons, and the gravest.
                let reasons = statuses.iter().filter(|status| !as_asked(status));
                *reasons.max_by_key(|status| status.exit_code()).unwrap()
            };
            assert_eq!(results.status(), expected, "{statuses:?}");
        }
    }
}
