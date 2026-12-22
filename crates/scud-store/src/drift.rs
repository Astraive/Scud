use std::collections::BTreeMap;

use scud_core::{
    Change, ChangeCause, ChangeKind, Generation, InstalledPackage, Observation, ObservedPackage,
    Ownership, Timestamp,
};

/// A package keeps its identity when its version or install reason changes.
fn identity(package: &InstalledPackage) -> (&str, &str) {
    (&package.name, &package.arch)
}

/// Turns one complete read into the next observation.
///
/// The same packages as before keep their generation and only move its last date. Otherwise the
/// result is a new generation that lists every difference. Nothing here creates or drops a
/// request: a known package keeps its ownership and a new one is unmanaged. Without a `previous`
/// observation there is nothing to compare with, so no change is claimed.
pub fn reconcile(
    previous: Option<Observation>,
    mut packages: Vec<InstalledPackage>,
    now: Timestamp,
) -> Observation {
    packages.sort();
    let known: BTreeMap<_, _> = previous
        .iter()
        .flat_map(|observation| &observation.packages)
        .map(|known| (identity(&known.package), known))
        .collect();
    let mut changes = Vec::new();
    let mut gone = known.clone();
    for package in &packages {
        let before = gone.remove(&identity(package)).map(|known| &known.package);
        if previous.is_some() && before != Some(package) {
            changes.push(change(before, Some(package)));
        }
    }
    changes.extend(
        gone.into_values()
            .map(|known| change(Some(&known.package), None)),
    );
    let observed = packages
        .into_iter()
        .map(|package| ObservedPackage {
            ownership: known
                .get(&identity(&package))
                .map_or(Ownership::Unmanaged, |known| known.ownership),
            package,
        })
        .collect();

    match previous {
        Some(previous) if changes.is_empty() => Observation {
            observed_at: now,
            ..previous
        },
        previous => {
            let generation = previous.and_then(|previous| previous.generation);
            Observation {
                generation: Some(Generation(
                    generation.map_or(1, |Generation(count)| count + 1),
                )),
                first_observed_at: now.clone(),
                observed_at: now,
                packages: observed,
                changes,
            }
        }
    }
}

fn change(before: Option<&InstalledPackage>, after: Option<&InstalledPackage>) -> Change {
    Change {
        kind: match (before, after) {
            (None, _) => ChangeKind::Added,
            (Some(_), None) => ChangeKind::Removed,
            (Some(_), Some(_)) => ChangeKind::Changed,
        },
        cause: ChangeCause::External,
        before: before.cloned(),
        after: after.cloned(),
    }
}
