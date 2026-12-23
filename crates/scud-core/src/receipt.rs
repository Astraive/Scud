//! What became of an approved plan.

use std::{collections::BTreeMap, fmt};

use serde::{Deserialize, Serialize};

use crate::{
    Approval, Effect, Evidence, InstallReason, InstalledPackage, Plan, Proposal, Timestamp,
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
}

/// What is known about how a transaction ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Ending {
    /// Scud heard the native package manager report success, so everything had run by then.
    Reported,
    /// Only the native log says that every package was changed. It names the `hooks` that were
    /// started after that, and not whether they finished.
    Logged { hooks: Vec<String> },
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

/// The record of one operation. It exists before the native package manager is started.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Receipt {
    /// `None` when nothing had to change and the user may not write system records.
    pub operation_id: Option<String>,
    pub plan: Plan,
    /// `None` when nothing had to change, so nobody was asked.
    pub approval: Option<Approval>,
    pub evidence: Vec<Evidence>,
    pub started_at: Timestamp,
    /// `None` while the native package manager has not reported back.
    pub completion: Option<Completion>,
    /// `None` until the installed packages have been looked at afterwards. Whether anything
    /// changed is not known until then.
    pub outcome: Option<Outcome>,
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
                    Some(package) => format!(
                        "{} {} ({})",
                        package.name, package.version_raw, package.reason
                    ),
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
                Ending::Reported => None,
                Ending::Logged { hooks } => Some(format!(
                    "every package is as planned, but nobody saw the package manager end, so its \
                     last hooks may not have finished{}",
                    if hooks.is_empty() {
                        String::new()
                    } else {
                        format!(": {}", hooks.join(", "))
                    }
                )),
                Ending::Missing => Some(
                    "every package is as planned, but the transaction did not end properly, so \
                     scripts and hooks may not have run"
                        .to_owned(),
                ),
            });
        }
        Self {
            state: if problems.is_empty() {
                OutcomeState::Succeeded
            } else if changes.is_empty() {
                OutcomeState::NotApplied
            } else {
                OutcomeState::NeedsRepair
            },
            observed_at,
            changes,
            problems,
        }
    }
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
