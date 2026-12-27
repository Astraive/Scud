//! What a change would do, and the consent that releases exactly that.
//!
//! The native package manager decides which packages change. A [`Plan`] holds its answer together
//! with everything that the answer depends on, and [`PlanId`] names all of it. A person or a
//! script approves an ID, never a package name that would be resolved again.

use std::{collections::BTreeMap, fmt, str::FromStr};

use serde::{Deserialize, Serialize};

use crate::{
    Digest, InstallReason, PackageCandidate, PackageIndex, PackageName, Receipt, SourceId,
    TargetIdentity, Timestamp,
};

/// The revision of the rules by which Scud refuses or offers a plan. A plan that was approved
/// under other rules needs a new approval.
const POLICY_REVISION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ChangeRequest {
    Install,
    Remove,
    /// Every package of the environment, and never only some of them.
    Update,
    /// Finishes what operations left behind that did not end as planned.
    Repair,
}

impl fmt::Display for ChangeRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Install => "install",
            Self::Remove => "remove",
            Self::Update => "update",
            Self::Repair => "repair",
        })
    }
}

/// A change after routing. It names one exact package or the whole environment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PackageChange {
    Install(PackageCandidate),
    Remove(PackageName),
    Update,
    /// The operations of this environment that still need a repair, oldest first. Without one, the
    /// environment itself may still have something to finish.
    Repair(Vec<Receipt>),
}

/// Everything that the native answer depends on. If any of it changes, the plan is stale.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Inputs {
    /// What prepared the plan, such as `pacman` with its version and the digest of its effective
    /// configuration.
    pub authority: BTreeMap<String, String>,
    /// Every installed package with its version, architecture and reason.
    pub installed: Digest,
    /// The package list of each repository that the change uses. Empty when it uses none.
    pub package_lists: BTreeMap<String, Digest>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Effect {
    Install,
    Upgrade,
    Downgrade,
    Remove,
    /// The same version again, from its file.
    Reinstall,
    /// Its files are there. Only its last step, such as a script, is made again.
    Configure,
}

impl fmt::Display for Effect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Install => "install",
            Self::Upgrade => "upgrade",
            Self::Downgrade => "downgrade",
            Self::Remove => "remove",
            Self::Reinstall => "reinstall",
            Self::Configure => "configure",
        })
    }
}

/// Why the native solver included an action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum ActionCause {
    Requested,
    Dependency,
    /// The whole environment is being updated.
    Update,
    /// An operation that did not end as planned was about it, or left it incomplete.
    Repair,
    /// It conflicts with a package that is being installed, or is an older version that was left
    /// beside the new one.
    ReplacedBy {
        name: String,
    },
}

/// One exact package that is added, changed or removed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Action {
    pub effect: Effect,
    pub cause: ActionCause,
    pub name: String,
    pub arch: String,
    pub before_version_raw: Option<String>,
    pub after_version_raw: Option<String>,
    /// The reason that the native database will hold afterwards, or held before a removal.
    pub reason: InstallReason,
    /// `None` for a removal, and where nothing but the last step is made.
    pub artifact: Option<Artifact>,
}

/// The one file that an installation may use.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Artifact {
    pub source_id: SourceId,
    pub repository: String,
    pub file_name: String,
    pub sha256: Digest,
}

/// How the native package manager checks the packages of one repository.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SourceTrust {
    pub repository: String,
    /// The backend's own names of the checks.
    pub checks: Vec<String>,
    /// Whether every package needs a signature by a trusted key.
    pub signature_required: bool,
    /// Whether a trusted key signed a release that names the digest of every package, although no
    /// package has a signature of its own.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub release_signed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BlockerCode {
    /// Several packages provide a dependency and nobody has chosen one.
    ProviderChoice,
    UnsatisfiedDependency,
    Conflict,
    /// Installed packages need the one to be removed.
    RequiredBy,
    /// The native configuration protects the package.
    Protected,
    /// The system is behind its package lists, so this would be a partial upgrade.
    PartialUpgrade,
    /// The package lists that were fetched for an update are missing or too old.
    PackageLists,
    /// A package would be installed without a trusted signature.
    UnsignedSource,
    /// The environment uses a repository that it was not approved for.
    UnapprovedSource,
    /// The package is a part of the machine that only the host can have.
    HostOnly,
    /// Somebody told the native package manager to keep a package as it is.
    Held,
    /// Somebody else asked for the package through Scud.
    StillRequested,
    /// A package is only partly installed, or an earlier change of the environment was not
    /// finished.
    Incomplete,
    /// The native package manager's lock is there, and no program has it.
    LockLeftBehind,
}

impl fmt::Display for BlockerCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::ProviderChoice => "provider-choice",
            Self::UnsatisfiedDependency => "unsatisfied-dependency",
            Self::Conflict => "conflict",
            Self::RequiredBy => "required-by",
            Self::Protected => "protected",
            Self::PartialUpgrade => "partial-upgrade",
            Self::PackageLists => "package-lists",
            Self::UnsignedSource => "unsigned-source",
            Self::UnapprovedSource => "unapproved-source",
            Self::HostOnly => "host-only",
            Self::Held => "held",
            Self::StillRequested => "still-requested",
            Self::Incomplete => "incomplete",
            Self::LockLeftBehind => "lock-left-behind",
        })
    }
}

/// Something that has to be settled before the plan can be applied.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Blocker {
    pub code: BlockerCode,
    /// For people.
    pub message: String,
}

/// What the plan costs. `None` always means unknown, never nothing. No part of it is approved:
/// a package that is downloaded in the meantime changes the cost and not the plan.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Impact {
    /// Exact, without what is in the cache already.
    pub download_bytes: Option<u64>,
    /// Packages that need no download.
    pub cached: Vec<String>,
    /// The backend's own rounded text, with a sign.
    pub installed_change_raw: Option<String>,
    /// The services that would start or restart.
    pub services: Option<Vec<String>>,
    pub restart_required: Option<bool>,
}

/// What a removal leaves behind. It is only information: approving the plan does not include it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Leftovers {
    /// Dependencies that no other package would need any more. `None` when that is unknown.
    pub unneeded: Option<Vec<String>>,
    /// Configuration files that stay. A backend may give them another name.
    pub kept_configuration: Option<Vec<String>>,
}

/// What a backend found out about one change, without changing anything.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Proposal {
    pub inputs: Inputs,
    /// The backend states that the environment already is as requested. Never a default.
    pub nothing_to_do: bool,
    /// Exactly what the native solver selected, in its order. Empty while it could not finish.
    pub actions: Vec<Action>,
    pub trust: Vec<SourceTrust>,
    pub blockers: Vec<Blocker>,
    pub requires_root: bool,
    pub impact: Impact,
    pub leftovers: Option<Leftovers>,
    /// Whether the change also replaces the native package lists, with exactly those in `inputs`.
    #[serde(default)]
    pub synchronizes: bool,
    /// The backend's own remarks about the plan, such as packages that its configuration holds
    /// back. They are for people and not approved.
    #[serde(default)]
    pub remarks: Vec<String>,
    /// When the package lists in `inputs` were published. Nobody approves a date: the digests say
    /// which lists they are. Empty when the change uses none, and in older records.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub indexes: Vec<PackageIndex>,
    /// The operations that a repair leaves as they are, because this is not what finishes them.
    /// The remarks say what does.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left_open: Vec<String>,
}

/// The policy that a plan was made under.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Policy {
    pub revision: u32,
    /// The sources that the change was allowed to use.
    pub sources: Vec<SourceId>,
}

impl Policy {
    pub(crate) fn new(sources: impl IntoIterator<Item = SourceId>) -> Self {
        Self {
            revision: POLICY_REVISION,
            sources: sources.into_iter().collect(),
        }
    }
}

/// One change of one environment, ready to be shown.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    pub id: PlanId,
    pub change: ChangeRequest,
    /// The package as it was asked for. `None` when the change is about the whole environment.
    pub package: Option<String>,
    pub target: TargetIdentity,
    pub policy: Policy,
    #[serde(flatten)]
    pub proposal: Proposal,
}

/// The part of a plan that is not what it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Component {
    Authority,
    Installed,
    PackageLists,
    /// The request, the target, the policy or the actions.
    Proposal,
}

impl fmt::Display for Component {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Authority => "the package manager or its configuration",
            Self::Installed => "the installed packages",
            Self::PackageLists => "the package lists",
            Self::Proposal => "the request, target, policy or proposed changes",
        })
    }
}

/// Names everything in a plan that a person approves: `1-<authority>-<installed>-<lists>-<all>`.
///
/// The last part is a whole SHA-256 and decides alone whether two plans are the same. The short
/// parts before it only tell which input changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct PlanId(String);

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("this is not a plan ID; copy it from the preview")]
pub struct PlanIdError;

const HINT_LENGTH: usize = 8;

impl PlanId {
    fn new(inputs: &Inputs, whole: &Digest) -> Self {
        let hint = |digest: Digest| digest.as_str()[..HINT_LENGTH].to_owned();
        Self(format!(
            "1-{}-{}-{}-{whole}",
            hint(Digest::of_value(&inputs.authority)),
            hint(inputs.installed.clone()),
            hint(Digest::of_value(&inputs.package_lists)),
        ))
    }

    /// What has to be planned again because it is not the same in the `current` plan. Empty when
    /// both name the same plan.
    pub fn stale(&self, current: &Self) -> Vec<Component> {
        if self == current {
            return Vec::new();
        }
        let hints = [
            Component::Authority,
            Component::Installed,
            Component::PackageLists,
        ];
        let changed: Vec<_> = hints
            .into_iter()
            .zip(self.0.split('-').skip(1).zip(current.0.split('-').skip(1)))
            .filter(|(_, (before, now))| before != now)
            .map(|(component, _)| component)
            .collect();
        if changed.is_empty() {
            vec![Component::Proposal]
        } else {
            changed
        }
    }
}

impl FromStr for PlanId {
    type Err = PlanIdError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let lengths = [1, HINT_LENGTH, HINT_LENGTH, HINT_LENGTH, 64];
        let parts: Vec<_> = text.split('-').collect();
        let hexadecimal = |c: u8| matches!(c, b'0'..=b'9' | b'a'..=b'f');
        let valid = parts.first() == Some(&"1")
            && parts.iter().map(|part| part.len()).eq(lengths)
            && parts.iter().all(|part| part.bytes().all(hexadecimal));
        valid.then(|| Self(text.to_owned())).ok_or(PlanIdError)
    }
}

impl TryFrom<String> for PlanId {
    type Error = PlanIdError;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.parse()
    }
}

impl From<PlanId> for String {
    fn from(id: PlanId) -> Self {
        id.0
    }
}

impl fmt::Display for PlanId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Plan {
    pub(crate) fn new(
        change: ChangeRequest,
        package: Option<String>,
        target: TargetIdentity,
        policy: Policy,
        proposal: Proposal,
    ) -> Self {
        let id = PlanId::new(&proposal.inputs, &Digest::of(""));
        let mut plan = Self {
            id,
            change,
            package,
            target,
            policy,
            proposal,
        };
        plan.id = plan.fingerprint();
        plan
    }

    /// The ID that the plan's own contents give. It leaves out what is only an estimate or a
    /// suggestion.
    pub fn fingerprint(&self) -> PlanId {
        let Proposal {
            inputs,
            nothing_to_do,
            actions,
            trust,
            blockers,
            requires_root,
            impact: _,
            leftovers: _,
            synchronizes,
            remarks: _,
            indexes: _,
            left_open,
        } = &self.proposal;
        let approved = (
            (self.change, &self.package, &self.target, &self.policy),
            (
                inputs,
                nothing_to_do,
                actions,
                trust,
                blockers,
                requires_root,
                synchronizes,
            ),
        );
        // Plans without any keep the ID that they have in older records.
        let digest = match &left_open[..] {
            [] => Digest::of_value(&approved),
            left => Digest::of_value(&(approved, left)),
        };
        PlanId::new(inputs, &digest)
    }

    /// The same plan with more reasons against it. They are part of what is approved.
    #[must_use]
    pub fn blocked_by(mut self, blockers: Vec<Blocker>) -> Self {
        self.proposal.blockers.extend(blockers);
        self.id = self.fingerprint();
        self
    }

    /// Whether anything stands in the way of applying it.
    pub fn is_applicable(&self) -> bool {
        self.proposal.blockers.is_empty() && !self.proposal.nothing_to_do
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ApprovalMethod {
    /// Somebody saw the plan and answered on the terminal.
    Prompt,
    /// The command line named the ID of the plan.
    PlanId,
}

/// The consent of one user to one plan in one environment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Approval {
    pub plan: PlanId,
    pub actor_uid: u32,
    pub method: ApprovalMethod,
    pub approved_at: Timestamp,
}

/// Proof that one artifact is the planned file and passed the native checks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Evidence {
    pub file_name: String,
    /// Measured from the file that will be installed.
    pub sha256: Digest,
    pub signature: SignatureVerdict,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SignatureVerdict {
    /// The backend required a signature by a trusted key and accepted it.
    Trusted,
    /// The file has the digest from a package list, and a trusted key signed the release that
    /// names this list. Nobody signed the file itself.
    TrustedRelease,
    /// The backend did not say, or did not have to check.
    Missing,
}

/// A plan that may be applied: it is current, nothing blocks it, this approval names it and every
/// file that it installs is verified. There is no other way to make one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthorizedPlan {
    plan: Plan,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotAuthorized {
    Blocked(Vec<Blocker>),
    Stale(Vec<Component>),
    /// The files without complete evidence.
    Unverified(Vec<String>),
}

impl AuthorizedPlan {
    pub fn new(
        plan: Plan,
        approval: &Approval,
        evidence: &[Evidence],
    ) -> Result<Self, NotAuthorized> {
        let stale = approval.plan.stale(&plan.fingerprint());
        if !stale.is_empty() {
            return Err(NotAuthorized::Stale(stale));
        }
        if !plan.is_applicable() {
            return Err(NotAuthorized::Blocked(plan.proposal.blockers));
        }
        let unverified: Vec<_> = plan
            .proposal
            .actions
            .iter()
            .filter_map(|action| action.artifact.as_ref())
            .filter(|artifact| {
                !evidence.iter().any(|found| {
                    found.file_name == artifact.file_name
                        && found.sha256 == artifact.sha256
                        && found.signature != SignatureVerdict::Missing
                })
            })
            .map(|artifact| artifact.file_name.clone())
            .collect();
        if !unverified.is_empty() {
            return Err(NotAuthorized::Unverified(unverified));
        }
        Ok(Self { plan })
    }

    pub fn plan(&self) -> &Plan {
        &self.plan
    }
}
