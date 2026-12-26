use std::collections::{BTreeMap, BTreeSet};

use scud_core::{
    Environment, EnvironmentError, EnvironmentId, EnvironmentName, EnvironmentState,
    EnvironmentView, ImageDigest, OwnedStorage, Owner, Retirement, Scope, Share, StorageKind,
    TargetIdentity,
};
use serde::{Deserialize, Serialize};

/// The format that this version writes. It reads every earlier one. Format 1 had no checkpoints,
/// and a Scud that knows no other would drop them without a word.
pub const FORMAT: u32 = 2;

/// All environments of one owner at one moment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    /// The format of the file that this was read from.
    pub(super) format: u32,
    pub(super) written_by: String,
    /// Counts the writes.
    pub(super) revision: u64,
    #[serde(flatten)]
    pub(super) owner: Owner,
    /// Names are kept apart from the environments, because they move and IDs do not.
    pub(super) names: BTreeMap<EnvironmentName, EnvironmentId>,
    /// Oldest first. Removed and failed environments stay, so that an old ID never means
    /// something else.
    pub(super) environments: Vec<Environment>,
}

impl Snapshot {
    pub(super) fn empty(owner: Owner) -> Self {
        Self {
            format: FORMAT,
            written_by: String::new(),
            revision: 0,
            owner,
            names: BTreeMap::new(),
            environments: Vec::new(),
        }
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn views(&self) -> Vec<EnvironmentView> {
        self.environments
            .iter()
            .map(|environment| self.view(environment))
            .collect()
    }

    fn view(&self, environment: &Environment) -> EnvironmentView {
        EnvironmentView {
            name: self.name_of(&environment.environment_id).cloned(),
            state: environment.state(),
            environment: environment.clone(),
        }
    }

    pub(super) fn name_of(&self, id: &EnvironmentId) -> Option<&EnvironmentName> {
        let named = self.names.iter().find(|(_, named)| *named == id);
        named.map(|(name, _)| name)
    }

    /// What environments can reach of the user's directories. A root that a newer one replaced can
    /// still have programs.
    pub fn shares(&self) -> Vec<Share> {
        let gone = [EnvironmentState::Failed, EnvironmentState::Removed];
        let roots = self.environments.iter().flat_map(|one| &one.generations);
        roots
            .filter(|root| !gone.contains(&root.state))
            .flat_map(|root| root.shares.clone())
            .collect()
    }

    pub fn environment(&self, id: &EnvironmentId) -> Result<&Environment, EnvironmentError> {
        self.environments
            .iter()
            .find(|environment| environment.environment_id == *id)
            .ok_or_else(|| EnvironmentError::Unknown(id.to_string()))
    }

    /// Finds the environment that an earlier result named. It has to have the same owner, the
    /// same runtime and still the same current generation, so an old result never reaches the
    /// root that replaced the one it was about.
    pub fn current(&self, target: &TargetIdentity) -> Result<EnvironmentView, EnvironmentError> {
        let environment = self.environment(&target.environment_id)?;
        let other = |what| EnvironmentError::OtherAuthority {
            environment: target.environment_id.clone(),
            what,
        };
        if environment.owner != target.owner {
            return Err(other("owner"));
        }
        if environment.root().backend != target.backend {
            return Err(other("container runtime"));
        }
        match target.generation {
            Some(asked) if environment.current != Some(asked) => {
                Err(EnvironmentError::StaleGeneration {
                    environment: target.environment_id.clone(),
                    asked,
                    current: environment.current,
                })
            }
            _ => Ok(self.view(environment)),
        }
    }

    /// Like [`current`](Self::current), for a caller that wants to use the root.
    pub fn usable(&self, target: &TargetIdentity) -> Result<EnvironmentView, EnvironmentError> {
        let view = self.current(target)?;
        if view.state.is_usable() {
            Ok(view)
        } else {
            Err(EnvironmentError::NotReady {
                environment: target.environment_id.clone(),
                state: view.state,
            })
        }
    }

    /// Every storage item of these environments, with the one that answers for it.
    pub fn storage(&self) -> Vec<OwnedStorage> {
        let mut images: BTreeMap<&ImageDigest, BTreeSet<&EnvironmentId>> = BTreeMap::new();
        let mut items = Vec::new();
        for environment in &self.environments {
            let id = &environment.environment_id;
            let mut own = |kind, name: &String, bytes| {
                items.push(OwnedStorage {
                    kind,
                    name: name.clone(),
                    owner: Some(id.clone()),
                    used_by: vec![id.clone()],
                    bytes,
                });
            };
            for root in environment
                .generations
                .iter()
                .filter(|r| r.state.has_root())
            {
                own(StorageKind::Root, &root.root, None);
                images
                    .entry(&root.image.manifest_digest)
                    .or_default()
                    .insert(id);
            }
            for checkpoint in &environment.checkpoints {
                let bytes = checkpoint.stored.as_ref().map(|stored| stored.bytes);
                own(StorageKind::Checkpoint, &checkpoint.image, bytes);
            }
            for volume in &environment.data_volumes {
                own(StorageKind::DataVolume, volume, None);
            }
        }
        items.extend(images.into_iter().map(|(digest, users)| OwnedStorage {
            kind: StorageKind::BaseImage,
            name: digest.to_string(),
            owner: None,
            used_by: users.into_iter().cloned().collect(),
            bytes: None,
        }));
        items.sort_by(|a, b| (a.kind, &a.name).cmp(&(b.kind, &b.name)));
        items
    }

    /// What removing an environment takes away. Persistent data is only ever listed as kept.
    pub fn retirement(&self, id: &EnvironmentId) -> Result<Retirement, EnvironmentError> {
        let environment = self.environment(id)?;
        let storage = self.storage();
        let own = |kind| {
            storage
                .iter()
                .filter(move |item| item.kind == kind && item.used_by == [id.clone()])
                .map(|item| item.name.clone())
        };
        Ok(Retirement {
            roots: own(StorageKind::Root).collect(),
            checkpoints: own(StorageKind::Checkpoint).collect(),
            unused_images: own(StorageKind::BaseImage)
                .filter_map(|digest| digest.parse().ok())
                .collect(),
            kept_volumes: environment.data_volumes.clone(),
        })
    }

    /// Checks what no reader may ever see: a foreign owner, a name or a current generation that
    /// leads nowhere, and storage with two owners.
    pub(super) fn check(&self) -> Result<(), EnvironmentError> {
        let broken = |reason: String| Err(EnvironmentError::Record(reason));
        let mut owners = BTreeMap::new();
        let mut ids = BTreeSet::new();
        for environment in &self.environments {
            let id = &environment.environment_id;
            if environment.owner != self.owner {
                return Err(EnvironmentError::OtherAuthority {
                    environment: id.clone(),
                    what: "owner",
                });
            }
            if !ids.insert(id) {
                return broken(format!("{id} exists twice"));
            }
            if environment.generations.is_empty() {
                return broken(format!("{id} has no generation"));
            }
            for (index, root) in environment.generations.iter().enumerate() {
                if root.generation.0 != index as u64 + 1 {
                    return broken(format!("the generations of {id} are out of order"));
                }
                let complete = root.guest.is_some() && root.starting_inventory.is_some();
                let built = !matches!(
                    root.state,
                    EnvironmentState::Provisioning | EnvironmentState::Failed
                );
                if built && !complete {
                    return broken(format!("{id} is {} but was never looked at", root.state));
                }
                let current = environment.current == Some(root.generation);
                let replaced = matches!(
                    root.state,
                    EnvironmentState::Superseded
                        | EnvironmentState::Removing
                        | EnvironmentState::Removed
                );
                if current && (!built || replaced) || !current && built && !replaced {
                    return broken(format!("{id} disagrees about its current generation"));
                }
            }
            if environment
                .current
                .is_some_and(|current| environment.generation(current).is_none())
            {
                return broken(format!("the current generation of {id} does not exist"));
            }
            let of_nothing = environment
                .checkpoints
                .iter()
                .find(|one| environment.generation(one.generation).is_none());
            if let Some(checkpoint) = of_nothing {
                return broken(format!(
                    "{} of {id} belongs to no generation",
                    checkpoint.id
                ));
            }
            let roots = environment.generations.iter().map(|root| &root.root);
            let images = environment.checkpoints.iter().map(|one| &one.image);
            for name in roots.chain(images).chain(&environment.data_volumes) {
                if let Some(owner) = owners.insert(name, id) {
                    return Err(EnvironmentError::StorageOwned {
                        name: name.clone(),
                        owner: owner.clone(),
                    });
                }
            }
        }
        match self.names.iter().find(|(_, id)| !ids.contains(id)) {
            Some((name, id)) => broken(format!("`{name}` leads to {id}, which does not exist")),
            None => Ok(()),
        }
    }
}

/// Finds an environment by name or ID in several places. A name that fits in more than one of
/// them is an error until `scope` says which is meant.
pub fn resolve(
    snapshots: &[Snapshot],
    reference: &str,
    scope: Option<Scope>,
) -> Result<EnvironmentView, EnvironmentError> {
    let mut found: Vec<_> = snapshots
        .iter()
        .filter(|snapshot| scope.is_none_or(|scope| snapshot.owner.scope() == scope))
        .filter_map(|snapshot| {
            let named = snapshot
                .names
                .iter()
                .find(|(name, _)| name.as_str() == reference);
            let id = named.map(|(_, id)| id);
            snapshot
                .environments
                .iter()
                .find(|e| Some(&e.environment_id) == id || e.environment_id.as_str() == reference)
                .map(|environment| snapshot.view(environment))
        })
        .collect();
    match found.len() {
        0 => Err(EnvironmentError::Unknown(reference.to_owned())),
        1 => Ok(found.remove(0)),
        _ => Err(EnvironmentError::Ambiguous {
            name: reference.to_owned(),
            found: found
                .into_iter()
                .map(|view| {
                    let environment = view.environment;
                    (environment.owner.scope(), environment.environment_id)
                })
                .collect(),
        }),
    }
}
