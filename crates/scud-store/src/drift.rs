use std::collections::BTreeMap;

use scud_core::{
    Change, ChangeCause, ChangeKind, Difference, Generation, InstalledPackage, Observation,
    ObservedPackage, Outcome, Ownership, Timestamp, differences,
};

/// Turns one complete read into the next observation.
///
/// The same packages as before keep their generation and only move its last date. Otherwise the
/// result is a new generation that lists every difference. Nothing here creates or drops a
/// request: a known package keeps its ownership and a new one is unmanaged. Without a `previous`
/// observation there is nothing to compare with, so no change is claimed.
///
/// A difference is external unless one of the `operations` since then made exactly that one.
pub fn reconcile(
    previous: Option<Observation>,
    mut packages: Vec<InstalledPackage>,
    now: Timestamp,
    operations: &[Outcome],
) -> Observation {
    packages.sort();
    let changes: Vec<_> = previous.as_ref().map_or_else(Vec::new, |previous| {
        let known: Vec<_> = previous
            .packages
            .iter()
            .map(|known| known.package.clone())
            .collect();
        differences(&known, &packages)
            .into_iter()
            .map(|difference| {
                let ours = operations.iter().any(|operation| {
                    operation.observed_at >= previous.observed_at
                        && operation.changes.contains(&difference)
                });
                change(difference, ours)
            })
            .collect()
    });
    let ownership: BTreeMap<_, _> = previous
        .iter()
        .flat_map(|observation| &observation.packages)
        .map(|known| {
            let key = (known.package.name.as_str(), known.package.arch.as_str());
            (key, known.ownership)
        })
        .collect();
    let observed = packages
        .into_iter()
        .map(|package| ObservedPackage {
            ownership: ownership
                .get(&(package.name.as_str(), package.arch.as_str()))
                .copied()
                .unwrap_or(Ownership::Unmanaged),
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

fn change(Difference { before, after }: Difference, ours: bool) -> Change {
    Change {
        kind: match (&before, &after) {
            (None, _) => ChangeKind::Added,
            (Some(_), None) => ChangeKind::Removed,
            (Some(_), Some(_)) => ChangeKind::Changed,
        },
        cause: if ours {
            ChangeCause::Operation
        } else {
            ChangeCause::External
        },
        before,
        after,
    }
}
