//! What became of an approved plan.

use std::{collections::BTreeMap, fmt};

use serde::{Deserialize, Serialize};

use crate::{
    Approval, Effect, EnvironmentId, Event, Evidence, InstallReason, InstalledPackage, Plan,
    Proposal, Recovery, Requester, Scope, Timestamp,
    inventory::{Difference, differences},
};

/// The state that the native package manager said it reached. It proves nothing by itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Completion {
    /// Whether it reported success.
    pub succeeded: bool,
    /// Its own warnings and errors, for people.
    pub messages: Vec<String>,
    /// The errors of scripts, hooks and other steps, although it may have reported success.
    #[serde(default)]
    pub failed_steps: Vec<String>,
    /// Configuration files that it put beside the existing ones. Somebody has to compare them.
    #[serde(default)]
    pub new_configuration: Vec<String>,
}

/// What is known about how a transaction ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Ending {
    /// Scud heard the native package manager report success, so everything had run by then. That
    /// includes the steps that `failed`.
    Reported { failed: Vec<String> },
    /// Only the native log says that every package was changed. It names the `hooks` that were
    /// started after that, and not whether they finished.
    Logged { hooks: Vec<String> },
    /// The native log says that all of it ended without an error, scripts and hooks included.
    Ended,
    /// The native log says that it began, and has no end of it.
    Started,
    /// Nothing says that it reached its end.
    Missing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OutcomeState {
    /// Exactly the planned changes were found.
    Succeeded,
    /// Nothing had to change, and the native package manager was not started.
    Unchanged,
    /// Nothing changed, although the plan had changes.
    NotApplied,
    /// Something else than the plan was found. It has to be looked at before trying again.
    NeedsRepair,
}

impl fmt::Display for OutcomeState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Succeeded => "succeeded",
            Self::Unchanged => "unchanged",
            Self::NotApplied => "not applied",
            Self::NeedsRepair => "needs repair",
        })
    }
}

/// What a fresh look at the installed packages showed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Outcome {
    pub state: OutcomeState,
    pub observed_at: Timestamp,
    /// Every difference from the packages before the operation.
    pub changes: Vec<Difference>,
    /// How the packages differ from the plan, for people.
    pub problems: Vec<String>,
}

/// A request as somebody typed it, before Scud chose an environment, a source and a version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Asked {
    /// `None` for an update.
    pub package: Option<String>,
    /// `None` unless the command named one.
    pub environment: Option<EnvironmentId>,
    /// `None` unless the command named one.
    pub scope: Option<Scope>,
}

/// The record of one operation. It exists before the native package manager is started.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Receipt {
    /// `None` when nothing had to change and the user may not write system records.
    pub operation_id: Option<String>,
    /// Whoever asked for the package. `None` for an update, and in older records.
    #[serde(default)]
    pub requester: Option<Requester>,
    /// What a repeated request is compared with. `None` in older records.
    #[serde(default)]
    pub asked: Option<Asked>,
    pub plan: Plan,
    /// `None` when nothing had to change, so nobody was asked.
    pub approval: Option<Approval>,
    pub evidence: Vec<Evidence>,
    /// The way back, or why there is none. `None` in older records.
    #[serde(default)]
    pub recovery: Option<Recovery>,
    pub started_at: Timestamp,
    /// `None` while the native package manager has not reported back.
    pub completion: Option<Completion>,
    /// `None` until the installed packages have been looked at afterwards. Whether anything
    /// changed is not known until then.
    pub outcome: Option<Outcome>,
    /// What happened, in order. Empty when nothing was recorded, and in older records.
    #[serde(default)]
    pub events: Vec<Event>,
}

impl Outcome {
    /// Compares what is installed now with the packages before the operation and with the plan.
    /// A report of success never replaces an effect that is missing. Without one the effects are
    /// not enough either: scripts and hooks that belong to them may not have run.
    pub fn observe(
        plan: &Plan,
        baseline: &[InstalledPackage],
        current: &[InstalledPackage],
        ending: &Ending,
        observed_at: Timestamp,
    ) -> Self {
        let changes = differences(baseline, current);
        let mut problems: Vec<_> = differences(&expected(&plan.proposal, baseline), current)
            .iter()
            .map(|difference| {
                let state = |package: &Option<InstalledPackage>| match package {
                    Some(package) => package.to_string(),
                    None => "nothing".to_owned(),
                };
                format!(
                    "expected {}, found {}",
                    state(&difference.before),
                    state(&difference.after)
                )
            })
            .collect();
        if problems.is_empty() {
            problems.extend(match ending {
                Ending::Ended => None,
                Ending::Reported { failed } if failed.is_empty() => None,
                Ending::Reported { failed } => Some(format!(
                    "every package is as planned, but a script, a hook or another step failed: {}",
                    failed.join(", ")
                )),
                Ending::Logged { hooks } => Some(format!(
                    "every package is as planned, but nobody saw the package manager end, so its \
                     last hooks may not have finished{}",
                    if hooks.is_empty() {
                        String::new()
                    } else {
                        format!(": {}", hooks.join(", "))
                    }
                )),
                Ending::Started | Ending::Missing => Some(
                    "every package is as planned, but the transaction did not end properly, so \
                     scripts and hooks may not have run"
                        .to_owned(),
                ),
            });
        }
        let state = if problems.is_empty() {
            OutcomeState::Succeeded
        } else if changes.is_empty() && *ending == Ending::Started {
            problems.push(
                "the package manager began and was interrupted before it recorded any package, so \
                 scripts may have run and files may be left"
                    .to_owned(),
            );
            OutcomeState::NeedsRepair
        } else if changes.is_empty() {
            problems.extend(lists_note(plan));
            OutcomeState::NotApplied
        } else {
            OutcomeState::NeedsRepair
        };
        Self {
            state,
            observed_at,
            changes,
            problems,
        }
    }

    /// The backend vouches that it was stopped before it changed any package.
    pub fn not_applied(plan: &Plan, observed_at: Timestamp) -> Self {
        Self {
            state: OutcomeState::NotApplied,
            observed_at,
            changes: Vec::new(),
            problems: lists_note(plan).into_iter().collect(),
        }
    }
}

/// The native package manager replaces its lists before it asks about the packages.
fn lists_note(plan: &Plan) -> Option<String> {
    plan.proposal.synchronizes.then(|| {
        "the native package lists may be the new ones already, so nothing can be installed until \
         the update has been made"
            .to_owned()
    })
}

/// The packages that the plan leads to.
fn expected(proposal: &Proposal, baseline: &[InstalledPackage]) -> Vec<InstalledPackage> {
    let mut packages: BTreeMap<_, _> = baseline
        .iter()
        .map(|package| (package.name.as_str(), package.clone()))
        .collect();
    for action in &proposal.actions {
        match (action.effect, &action.after_version_raw) {
            (Effect::Remove, _) | (_, None) => {
                packages.remove(action.name.as_str());
            }
            (_, Some(version)) => {
                packages.insert(
                    &action.name,
                    InstalledPackage {
                        name: action.name.clone(),
                        arch: action.arch.clone(),
                        version_raw: version.clone(),
                        reason: action.reason,
                        incomplete: None,
                    },
                );
            }
        }
    }
    packages.into_values().collect()
}

impl Receipt {
    pub fn is_unresolved(&self) -> bool {
        self.outcome.is_none()
    }
}

impl InstallReason {
    /// The reason that a new package gets.
    pub fn of_new(requested: bool) -> Self {
        if requested {
            Self::Explicit
        } else {
            Self::Dependency
        }
    }
}
