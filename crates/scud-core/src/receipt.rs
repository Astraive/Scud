//! What became of an approved plan.

use std::{collections::BTreeSet, fmt};

use serde::{Deserialize, Serialize};

use crate::{
    Approval, EnvironmentId, Event, Evidence, InstallReason, InstalledPackage, Plan, Proposal,
    Recovery, Requester, Scope, Timestamp,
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
    /// The native log says that it began, and has no end of it, or a bad one.
    Started,
    /// The native log only says that the hooks before the transaction were started.
    Prepared,
    /// Nothing says that it began to change anything.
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
    /// The operations that this one finishes. They count as repaired once it has succeeded, or
    /// once a look has shown that nothing was left to do.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub repairs: Vec<String>,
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
                Ending::Missing if changes.is_empty() => Some(
                    "every package is as it was, because the package manager did not begin"
                        .to_owned(),
                ),
                Ending::Started | Ending::Prepared | Ending::Missing => Some(
                    "every package is as planned, but the transaction did not end properly, so \
                     scripts and hooks may not have run"
                        .to_owned(),
                ),
            });
        }
        let state = if problems.is_empty() {
            OutcomeState::Succeeded
        } else if changes.is_empty() && matches!(ending, Ending::Started | Ending::Prepared) {
            problems.push(
                "the package manager began and shows no change, so scripts may have run and files \
                 may be left"
                    .to_owned(),
            );
            problems.extend(lists_note(plan));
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
    let mut packages = baseline.to_vec();
    let actions = || proposal.actions.iter();
    // One of two versions of a package can go while the other one stays.
    for gone in actions().filter(|action| action.after_version_raw.is_none()) {
        let version = gone.before_version_raw.as_ref();
        packages.retain(|one| one.name != gone.name || Some(&one.version_raw) != version);
    }
    for action in actions() {
        if let Some(version) = &action.after_version_raw {
            packages.retain(|one| one.name != action.name);
            packages.push(InstalledPackage {
                name: action.name.clone(),
                arch: action.arch.clone(),
                version_raw: version.clone(),
                reason: action.reason,
                incomplete: None,
            });
        }
    }
    packages
}

impl Receipt {
    pub fn is_unresolved(&self) -> bool {
        self.outcome.is_none()
    }

    fn has_ended_as(&self, states: &[OutcomeState]) -> bool {
        let state = self.outcome.as_ref().map(|outcome| outcome.state);
        state.is_some_and(|state| states.contains(&state))
    }

    /// Those of `receipts`, oldest first, that did not end as planned and that no later repair has
    /// finished.
    pub fn open(receipts: Vec<Self>) -> Vec<Self> {
        let done = [OutcomeState::Succeeded, OutcomeState::Unchanged];
        let repairs = receipts
            .iter()
            .filter(|receipt| receipt.has_ended_as(&done));
        let repaired: Vec<_> = repairs
            .flat_map(|receipt| receipt.repairs.clone())
            .collect();
        let is_repaired = |receipt: &Self| {
            let id = receipt.operation_id.as_ref();
            id.is_some_and(|id| repaired.contains(id))
        };
        receipts
            .into_iter()
            .filter(|receipt| receipt.has_ended_as(&[OutcomeState::NeedsRepair]))
            .filter(|receipt| !is_repaired(receipt))
            .collect()
    }

    /// Every package that the operation was about, or that was not the same afterwards.
    pub fn packages(&self) -> BTreeSet<&str> {
        let planned = self.plan.proposal.actions.iter();
        let planned = planned.map(|action| action.name.as_str());
        let found = self.outcome.iter().flat_map(|outcome| &outcome.changes);
        let found = found.filter_map(|change| change.after.as_ref().or(change.before.as_ref()));
        planned
            .chain(found.map(|package| package.name.as_str()))
            .collect()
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Action, ActionCause, Digest, Effect, Impact, Inputs};

    fn package(version: &str, incomplete: bool) -> InstalledPackage {
        InstalledPackage {
            name: "vim".to_owned(),
            arch: "x86_64".to_owned(),
            version_raw: version.to_owned(),
            reason: InstallReason::Explicit,
            incomplete: incomplete.then(|| "one of two versions".to_owned()),
        }
    }

    fn action(effect: Effect, before: &str, after: Option<&str>) -> Action {
        Action {
            effect,
            cause: ActionCause::Repair,
            name: "vim".to_owned(),
            arch: "x86_64".to_owned(),
            before_version_raw: Some(before.to_owned()),
            after_version_raw: after.map(str::to_owned),
            reason: InstallReason::Explicit,
            artifact: None,
        }
    }

    #[test]
    fn a_repair_leaves_one_of_two_versions() {
        let proposal = Proposal {
            inputs: Inputs {
                authority: [].into(),
                installed: Digest::of(""),
                package_lists: [].into(),
            },
            nothing_to_do: false,
            actions: vec![
                action(Effect::Reinstall, "2", Some("2")),
                action(Effect::Remove, "1", None),
            ],
            trust: Vec::new(),
            blockers: Vec::new(),
            requires_root: false,
            impact: Impact::default(),
            leftovers: None,
            left_open: Vec::new(),
            indexes: Vec::new(),
            synchronizes: false,
            remarks: Vec::new(),
        };
        let both = [package("1", true), package("2", true)];
        let one = [package("2", false)];
        assert_eq!(expected(&proposal, &both), one);

        // Both the interruption and the repair are accounted for, whatever stands beside.
        let versions = |before: &[_], after: &[_]| -> Vec<_> {
            let found = differences(before, after).into_iter();
            let version = |package: Option<InstalledPackage>| package.map(|one| one.version_raw);
            found
                .map(|one| (version(one.before), version(one.after)))
                .collect()
        };
        let text = |version: &str| Some(version.to_owned());
        assert_eq!(
            versions(&[package("1", false)], &both),
            [(text("1"), text("1")), (None, text("2"))]
        );
        assert_eq!(
            versions(&both, &one),
            [(text("2"), text("2")), (text("1"), None)]
        );
        assert_eq!(versions(&both, &both), []);
    }
}
