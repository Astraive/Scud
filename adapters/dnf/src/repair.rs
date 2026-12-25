//! Finishes what an operation left behind, with one transaction of DNF.
//!
//! RPM says nothing about a package that it was working on. So the packages that a transaction
//! without a clean end has changed are all installed again, which also takes away the old one of
//! two versions and runs every script. An update goes on with the rest in the same transaction,
//! and an installation with the package that it was for.

use std::collections::BTreeSet;

use scud_core::{Action, ActionCause, ChangeRequest, Effect, InstalledPackage, Receipt};

use crate::solve::nevra;

pub enum Repair {
    Nothing,
    /// Why DNF cannot finish it.
    NoWay(String),
    Again(Wanted),
}

/// What to ask DNF for.
#[derive(Debug, PartialEq, Eq)]
pub struct Wanted {
    pub words: Vec<String>,
    /// The packages that are asked for by name.
    pub names: BTreeSet<String>,
    pub is_update: bool,
}

/// `has_ended` says whether DNF knows the end of its last transaction.
pub fn request(open: &[Receipt], installed: &[InstalledPackage], has_ended: bool) -> Repair {
    let (mut names, mut again, mut new) = (BTreeSet::new(), Vec::new(), Vec::new());
    for package in installed {
        // What DNF has changed, and what it was about to remove.
        let was_changed = |action: &Action| {
            let after = action.after_version_raw.as_ref();
            let version = after.or(action.before_version_raw.as_ref());
            let is_replaced = matches!(action.cause, ActionCause::ReplacedBy { .. });
            action.name == package.name && version == Some(&package.version_raw) && !is_replaced
        };
        let mut actions = open
            .iter()
            .flat_map(|receipt| &receipt.plan.proposal.actions);
        if package.incomplete.is_none() && actions.any(was_changed) {
            again.push(nevra(&package.name, &package.version_raw, &package.arch));
            names.insert(package.name.clone());
        }
    }
    for package in installed {
        // DNF takes the newer one of the two.
        if package.incomplete.is_some() && names.insert(package.name.clone()) {
            again.push(package.name.clone());
        }
    }
    for receipt in open {
        let actions = receipt.plan.proposal.actions.iter();
        let wanted = actions.filter(|action| {
            matches!(action.cause, ActionCause::Requested | ActionCause::Repair)
                && action.effect == Effect::Install
        });
        for action in wanted {
            let is_absent = installed.iter().all(|one| one.name != action.name);
            if let (true, Some(version)) = (is_absent, &action.after_version_raw)
                && names.insert(action.name.clone())
            {
                new.push(nevra(&action.name, version, &action.arch));
            }
        }
    }
    let is_update = open.iter().any(|receipt| {
        receipt.plan.change == ChangeRequest::Update || is_update(&receipt.plan.proposal.actions)
    });
    if names.is_empty() && !is_update {
        return match has_ended {
            true => Repair::Nothing,
            false => Repair::NoWay(
                "DNF has a transaction without an end, and none of its packages is left that could \
                 be installed again to end it"
                    .to_owned(),
            ),
        };
    }
    Repair::Again(Wanted {
        words: words(again, new, is_update),
        names,
        is_update,
    })
}

/// Whether a repair also goes on with an update.
pub fn is_update(actions: &[Action]) -> bool {
    actions.iter().any(|action| {
        action.cause == ActionCause::Update
            || action.cause == ActionCause::Repair && action.effect == Effect::Upgrade
    })
}

/// The request again, from the plan that DNF has answered it with.
pub fn again(actions: &[Action]) -> Vec<String> {
    let of = |effect: Effect| {
        let named = actions
            .iter()
            .filter(|action| action.cause == ActionCause::Repair && action.effect == effect);
        let names = named.filter_map(|action| {
            Some(nevra(
                &action.name,
                action.after_version_raw.as_ref()?,
                &action.arch,
            ))
        });
        names.collect()
    };
    words(
        of(Effect::Reinstall),
        of(Effect::Install),
        is_update(actions),
    )
}

fn words(again: Vec<String>, new: Vec<String>, is_update: bool) -> Vec<String> {
    let mut words = vec!["do".to_owned()];
    let everything = if is_update {
        vec!["*".to_owned()]
    } else {
        Vec::new()
    };
    for (action, names) in [
        ("reinstall", again),
        ("install", new),
        ("upgrade", everything),
    ] {
        if !names.is_empty() {
            words.push(format!("--action={action}"));
            words.extend(names);
        }
    }
    words
}
