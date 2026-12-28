//! Finishes what an operation left behind, with one transaction of DNF.
//!
//! RPM says nothing about a package that it was working on. So the packages that a transaction
//! without a clean end has changed are all installed again, which also takes away the old one of
//! two versions and runs every script. An update goes on with the rest in the same transaction,
//! and an installation with the package that it was for.
//!
//! A package that is gone has no scripts that could run again. So a removal stays open until its
//! package is there once more.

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
    /// The operations that this does not finish.
    pub left_open: Vec<String>,
    /// What people have to know about it.
    pub remarks: Vec<String>,
}

/// `has_ended` says whether DNF knows the end of its last transaction, and `is_removed_since`
/// whether a later one that ended has removed this package, after the operation with this ID.
pub fn request(
    open: &[Receipt],
    installed: &[InstalledPackage],
    has_ended: bool,
    is_removed_since: &dyn Fn(&str, &str) -> bool,
) -> Repair {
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
    // Whether `name` is not here, and was not at the look at the outcome. Somebody has removed any
    // other one since, with a transaction of its own.
    let is_gone = |receipt: &Receipt, name: &str| {
        let changes = receipt.outcome.iter().flat_map(|outcome| &outcome.changes);
        let mut lost = changes.filter(|change| change.after.is_none());
        installed.iter().all(|one| one.name != name)
            && lost.any(|change| change.before.as_ref().is_some_and(|one| one.name == name))
    };
    let (mut removed, mut replaced) = (Vec::new(), BTreeSet::new());
    for receipt in open {
        for action in &receipt.plan.proposal.actions {
            if action.effect != Effect::Remove || !is_gone(receipt, &action.name) {
                continue;
            }
            match &action.cause {
                ActionCause::ReplacedBy { name: new } if names.contains(new) => {
                    replaced.insert(format!(
                        "the scripts of the removal of {}, in whose place {new} comes, are not run \
                         again",
                        action.name
                    ));
                }
                ActionCause::ReplacedBy { .. } => {}
                _ if names.contains(&action.name) => {}
                // Somebody has installed it again and removed it, and DNF saw the end of that.
                _ if receipt
                    .operation_id
                    .as_deref()
                    .is_some_and(|id| is_removed_since(id, &action.name)) => {}
                _ => removed.push((receipt, action.name.as_str())),
            }
        }
    }
    if names.is_empty() && !is_update {
        return match has_ended {
            _ if !removed.is_empty() => Repair::NoWay(stays_open(&removed)),
            true => Repair::Nothing,
            false => Repair::NoWay(
                "DNF has a transaction without an end, and none of its packages is left that could \
                 be installed again to end it"
                    .to_owned(),
            ),
        };
    }
    let mut remarks: Vec<_> = replaced.into_iter().collect();
    let ids = removed.iter().map(|(receipt, _)| &receipt.operation_id);
    let mut left_open: Vec<_> = ids.flatten().cloned().collect();
    left_open.dedup();
    if !removed.is_empty() {
        remarks.push(format!(
            "operation {} stays open: {}",
            left_open.join(", "),
            stays_open(&removed)
        ));
    }
    Repair::Again(Wanted {
        words: words(again, new, is_update),
        names,
        is_update,
        left_open,
        remarks,
    })
}

/// Why some removals stay open, and what ends that.
fn stays_open(removed: &[(&Receipt, &str)]) -> String {
    let names: BTreeSet<_> = removed.iter().map(|(_, name)| *name).collect();
    let (was, it) = match names.len() {
        1 => ("was", "it"),
        _ => ("were", "them"),
    };
    let names: Vec<_> = names.into_iter().collect();
    let completions = removed
        .iter()
        .filter_map(|(receipt, _)| receipt.completion.as_ref());
    let failed: BTreeSet<_> = completions.flat_map(|one| &one.failed_steps).collect();
    let failed: Vec<_> = failed.into_iter().map(String::as_str).collect();
    let failed = match failed.is_empty() {
        true => String::new(),
        false => format!(
            ". This failed the last time and has to work first: {}",
            failed.join("; ")
        ),
    };
    format!(
        "{} {was} removed, and nothing shows that the scripts of that have finished. A repair can \
         only install packages again. To run them, install {it} once more, with DNF in the root \
         or, once that is ready, with Scud, remove {it} after that, and ask for the repair{failed}",
        names.join(", ")
    )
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

#[cfg(test)]
mod tests {
    use scud_core::Difference;
    use serde_json::{Value, json};

    use super::*;

    const REMOVED: ActionCause = ActionCause::Requested;

    fn package(name: &str, version: &str) -> InstalledPackage {
        let package = json!({
            "name": name, "arch": "x86_64", "versionRaw": version, "reason": "explicit"
        });
        serde_json::from_value(package).unwrap()
    }

    /// An operation that needs repair: what it was to do, and which of it was found afterwards.
    fn open(
        id: &str,
        actions: &[(&str, Effect, ActionCause)],
        changed: &[(&str, Option<&str>, Option<&str>)],
    ) -> Receipt {
        let text = include_str!("../../synthetic/tests/results/install-receipt.json");
        let mut result: Value = serde_json::from_str(text).unwrap();
        let mut receipt: Receipt =
            serde_json::from_value(result["payload"]["receipt"].take()).unwrap();
        receipt.operation_id = Some(id.to_owned());
        let version = |is_there: bool, version: &str| is_there.then(|| version.to_owned());
        let actions = actions.iter().map(|(name, effect, cause)| Action {
            effect: *effect,
            cause: cause.clone(),
            name: (*name).to_owned(),
            arch: "x86_64".to_owned(),
            before_version_raw: version(*effect != Effect::Install, "1-1"),
            after_version_raw: version(*effect != Effect::Remove, "2-1"),
            reason: scud_core::InstallReason::Explicit,
            artifact: None,
        });
        receipt.plan.proposal.actions = actions.collect();
        let changes = changed.iter().map(|(name, before, after)| Difference {
            before: before.map(|version| package(name, version)),
            after: after.map(|version| package(name, version)),
        });
        receipt.outcome.as_mut().unwrap().changes = changes.collect();
        receipt
    }

    fn removal(id: &str, changed: &[(&str, Option<&str>, Option<&str>)]) -> Receipt {
        open(id, &[("nano", Effect::Remove, REMOVED)], changed)
    }

    const GONE: &[(&str, Option<&str>, Option<&str>)] = &[("nano", Some("1-1"), None)];

    /// Nobody has removed anything with another transaction.
    fn ask(open: &[Receipt], installed: &[InstalledPackage], has_ended: bool) -> Repair {
        request(open, installed, has_ended, &|_, _| false)
    }

    fn asked(repair: Repair) -> Wanted {
        match repair {
            Repair::Again(wanted) => wanted,
            Repair::Nothing => panic!("nothing is left"),
            Repair::NoWay(reason) => panic!("{reason}"),
        }
    }

    #[test]
    fn a_removal_stays_open_until_its_package_is_back() {
        let removed = [removal("1", GONE)];
        let others = [package("bash", "1-1")];
        // Another transaction that has ended says nothing about the scripts of this one.
        for has_ended in [false, true] {
            match ask(&removed, &others, has_ended) {
                Repair::NoWay(reason) => {
                    assert!(reason.starts_with("nano was removed"), "{reason}")
                }
                _ => panic!("nobody knows whether its scripts have finished"),
            }
        }
        let back = [package("bash", "1-1"), package("nano", "1-1")];
        let wanted = asked(ask(&removed, &back, true));
        assert_eq!(
            wanted.words,
            ["do", "--action=reinstall", "nano-1-1.x86_64"]
        );
        assert!(wanted.left_open.is_empty() && wanted.remarks.is_empty());
        // Another version of it has come with a transaction of its own.
        let newer = [package("nano", "3-1")];
        assert!(matches!(ask(&removed, &newer, true), Repair::Nothing));
        // Somebody has installed it again and removed it since, and only that one is settled.
        let other = open(
            "2",
            &[("jq", Effect::Remove, REMOVED)],
            &[("jq", Some("1-1"), None)],
        );
        let since = |id: &str, name: &str| (id, name) == ("1", "nano");
        let settled = request(&removed, &others, true, &since);
        assert!(matches!(settled, Repair::Nothing));
        let both = [removed[0].clone(), other];
        match request(&both, &others, true, &since) {
            Repair::NoWay(reason) => assert!(reason.starts_with("jq was removed"), "{reason}"),
            _ => panic!("nobody has finished the other one"),
        }
        // It was still there when the operation stopped, so somebody has removed it since.
        let kept = [removal("1", &[])];
        assert!(matches!(ask(&kept, &others, true), Repair::Nothing));
    }

    #[test]
    fn a_removal_names_the_script_that_failed() {
        let mut failed = removal("1", GONE);
        let step = "%postun(nano-1-1.x86_64) scriptlet failed, exit status 1";
        failed.completion = Some(scud_core::Completion {
            succeeded: true,
            messages: Vec::new(),
            failed_steps: vec![step.to_owned()],
            new_configuration: Vec::new(),
        });
        match ask(&[failed], &[package("bash", "1-1")], true) {
            Repair::NoWay(reason) => assert!(reason.ends_with(step), "{reason}"),
            _ => panic!("the script would fail again"),
        }
    }

    #[test]
    fn a_repair_finishes_the_others_and_names_what_stays_open() {
        let install = open("2", &[("jq", Effect::Install, ActionCause::Requested)], &[]);
        let removed = removal("1", GONE);
        let installed = [package("bash", "1-1")];
        let wanted = asked(ask(&[removed.clone(), install], &installed, true));
        assert_eq!(wanted.words, ["do", "--action=install", "jq-2-1.x86_64"]);
        assert_eq!(wanted.left_open, ["1"]);
        let [remark] = &wanted.remarks[..] else {
            panic!("{:?}", wanted.remarks);
        };
        assert!(remark.starts_with("operation 1 stays open: nano was removed"));

        // The package comes back with the repair of its next installation.
        let again = open(
            "2",
            &[("nano", Effect::Install, ActionCause::Requested)],
            &[],
        );
        let wanted = asked(ask(&[removed, again], &installed, true));
        assert_eq!(wanted.words, ["do", "--action=install", "nano-2-1.x86_64"]);
        assert!(wanted.left_open.is_empty() && wanted.remarks.is_empty());
    }

    #[test]
    fn the_plan_says_which_scripts_of_an_update_do_not_run_again() {
        let new = "new".to_owned();
        let actions = [
            ("new", Effect::Install, ActionCause::Update),
            ("old", Effect::Remove, ActionCause::ReplacedBy { name: new }),
        ];
        let came = ("new", None, Some("2-1"));
        let update = |changed: &[_]| [open("1", &actions, changed)];
        let after = [package("new", "2-1")];
        let gone = update(&[came, ("old", Some("1-1"), None)]);
        let wanted = asked(ask(&gone, &after, false));
        assert_eq!(
            wanted.remarks,
            ["the scripts of the removal of old, in whose place new comes, are not run again"]
        );
        assert!(wanted.left_open.is_empty() && wanted.is_update);
        // The old one is still there, and RPM runs its scripts when it goes.
        let both = [package("new", "2-1"), package("old", "1-1")];
        let wanted = asked(ask(&update(&[came]), &both, false));
        assert!(wanted.remarks.is_empty(), "{:?}", wanted.remarks);
    }
}
