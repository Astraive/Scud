//! Which environments a package of another distribution may go into, and the one that is missing.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::{
    Access, BaseImage, Digest, EnvironmentId, EnvironmentName, EnvironmentRecord, Generation,
    Owner, RequestId, Share, SourceDescriptor,
};

/// Why an environment is not taken for a package by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Misfit {
    Distribution,
    Release,
    Architecture,
    /// Its package manager does not have what the source lists.
    Repositories,
    /// It belongs to another scope or user than the request.
    Owner,
    /// A change of it was interrupted, or did not end as planned.
    Unfinished,
    /// Its package manager trusts other keys than the ones that were approved for the source.
    Keys,
    /// It reaches directories of the user, which nobody mentioned in this request.
    Access,
}

impl Misfit {
    /// Whether the user can take it all the same, by naming the environment. In every other case
    /// it is the wrong place for the package, whoever asks.
    pub fn is_a_choice(self) -> bool {
        matches!(self, Self::Keys | Self::Access)
    }
}

impl fmt::Display for Misfit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Distribution => "it has another distribution",
            Self::Release => "it has another release",
            Self::Architecture => "it is for another CPU",
            Self::Repositories => "its package manager does not use these repositories",
            Self::Owner => "it belongs to another scope or user",
            Self::Unfinished => "it needs repair, or a change of it is not finished",
            Self::Keys => "its package manager trusts other keys than the source",
            Self::Access => "it can reach some of your directories",
        })
    }
}

/// One environment of another distribution, compared with what a package needs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentFit {
    pub environment_id: EnvironmentId,
    pub name: String,
    #[serde(flatten)]
    pub owner: Owner,
    pub generation: Option<Generation>,
    pub shares: Vec<Share>,
    /// Every reason against it. Without one it is taken, unless there are several of them.
    pub misfits: Vec<Misfit>,
}

impl EnvironmentFit {
    /// `keyring` is the digest of the source's keys. `None` for the host's own system, which is no
    /// place for a package of another distribution.
    pub fn of(
        record: &EnvironmentRecord,
        source: &SourceDescriptor,
        keyring: Option<&Digest>,
        is_owner: impl Fn(Owner) -> bool,
    ) -> Option<Self> {
        let userland = record.userland.as_ref()?;
        let has_keys = keyring.is_some_and(|keyring| userland.has_authority(source, keyring));
        // The other questions only make sense within one distribution.
        let is_other = userland.distribution != source.distribution;
        let misfits = [
            (Misfit::Release, userland.release != source.release),
            (Misfit::Architecture, userland.arch != source.arch),
            (Misfit::Repositories, !userland.offers(source)),
            (Misfit::Owner, !is_owner(record.owner)),
            (
                Misfit::Unfinished,
                record.state.is_some_and(|state| !state.is_usable()),
            ),
            (Misfit::Keys, !has_keys),
            (Misfit::Access, !record.shares.is_empty()),
        ];
        let misfits = misfits.into_iter().filter(|(_, applies)| *applies);
        let misfits = misfits.map(|(misfit, _)| misfit);
        Some(Self {
            environment_id: record.environment_id.clone(),
            name: record.name.clone(),
            owner: record.owner,
            generation: record.generation,
            shares: record.shares.clone(),
            misfits: match is_other {
                true => vec![Misfit::Distribution],
                false => misfits.collect(),
            },
        })
    }
}

/// A new environment that a package could go into. Nothing of it exists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentProposal {
    /// Accepts exactly this proposal. Whoever accepts it a second time gets the same environment.
    pub id: RequestId,
    #[serde(flatten)]
    pub content: ProposedEnvironment,
}

/// Everything that the ID of a proposal stands for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProposedEnvironment {
    pub name: EnvironmentName,
    #[serde(flatten)]
    pub owner: Owner,
    pub distribution: String,
    pub release: String,
    pub arch: String,
    pub image: BaseImage,
    /// What the image costs to download. `None` when that is not known.
    pub download_bytes: Option<u64>,
    /// What it could reach of the machine.
    pub access: Vec<Access>,
    /// How many environments the user has made of this release before. It tells a proposal from
    /// one that was accepted earlier and whose environment is gone.
    pub earlier: usize,
}

/// The beginning of every proposal's ID.
const PREFIX: &str = "new-";

impl EnvironmentProposal {
    pub fn new(content: ProposedEnvironment) -> Self {
        let digest = Digest::of_value(&content);
        let id = format!("{PREFIX}{}", &digest.as_str()[..32]);
        Self {
            id: id.parse().expect("hexadecimal digits are allowed"),
            content,
        }
    }

    /// Whether this could be the ID of a proposal, and not of another request.
    pub fn is_id(id: &RequestId) -> bool {
        id.as_str().starts_with(PREFIX)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn source() -> SourceDescriptor {
        serde_json::from_value(json!({
            "id": "ubuntu-24.04", "ecosystem": "apt", "distribution": "ubuntu", "release": "24.04",
            "suite": "noble", "origin": "Ubuntu", "arch": "amd64", "repositories": ["main"],
            "mirrors": [], "keyring": "/keys.gpg", "timeoutSeconds": 1, "maxAgeDays": 1
        }))
        .unwrap()
    }

    /// Why an environment that would fit does not any more after `change`.
    fn misfits(change: impl Fn(&mut Value)) -> Vec<Misfit> {
        let mut record = json!({
            "environmentId": "work", "name": "work", "scope": "user", "ownerUid": 1000,
            "generation": 1, "sources": ["ubuntu"], "state": "ready", "shares": [],
            "userland": {
                "distribution": "ubuntu", "release": "24.04", "arch": "amd64",
                "repositories": [{
                    "suites": ["noble"], "components": ["main", "universe"],
                    "keyringSha256": Digest::of("keys")
                }]
            }
        });
        change(&mut record);
        let record: EnvironmentRecord = serde_json::from_value(record).unwrap();
        let mine = |owner| owner == Owner::User { uid: 1000 };
        EnvironmentFit::of(&record, &source(), Some(&Digest::of("keys")), mine)
            .unwrap()
            .misfits
    }

    #[test]
    fn each_difference_is_a_reason_of_its_own() {
        assert_eq!(misfits(|_| {}), []);
        assert_eq!(
            misfits(|record| record["userland"]["distribution"] = json!("debian")),
            [Misfit::Distribution]
        );
        let share = json!([{ "source": "/a", "target": "/projects/a", "readOnly": true }]);
        type Change<'a> = &'a dyn Fn(&mut Value);
        let changes: [(Change, &[Misfit]); 7] = [
            (
                &|record| record["userland"]["release"] = json!("22.04"),
                &[Misfit::Release, Misfit::Repositories, Misfit::Keys],
            ),
            (
                &|record| record["userland"]["arch"] = json!("arm64"),
                &[Misfit::Architecture, Misfit::Repositories, Misfit::Keys],
            ),
            (
                &|record| {
                    record["userland"]["repositories"][0]["suites"] = json!(["noble-updates"]);
                },
                &[Misfit::Repositories, Misfit::Keys],
            ),
            (
                &|record| {
                    record["userland"]["repositories"][0]["keyringSha256"] =
                        json!(Digest::of("other"));
                },
                &[Misfit::Keys],
            ),
            (&|record| record["ownerUid"] = json!(1001), &[Misfit::Owner]),
            (
                &|record| record["state"] = json!("needs-repair"),
                &[Misfit::Unfinished],
            ),
            (
                &|record| record["shares"] = share.clone(),
                &[Misfit::Access],
            ),
        ];
        for (change, expected) in changes {
            assert_eq!(misfits(change), expected);
        }
        // Whoever names an environment can only accept the last two.
        assert!(Misfit::Access.is_a_choice() && Misfit::Keys.is_a_choice());
        assert!(!Misfit::Unfinished.is_a_choice() && !Misfit::Repositories.is_a_choice());
    }
}
