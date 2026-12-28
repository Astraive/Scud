//! Commands and desktop entries of the host that start a program of an environment.

use std::{fmt, path::PathBuf};

use serde::{Deserialize, Serialize};

use crate::{
    Digest, Domain, EnvironmentId, ExportId, Generation, Owner, Retry, SourceId, Status, Timestamp,
};

/// A file of the host that Scud made for one program of one installed package.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Export {
    /// Stays the same as long as the export exists. The file names it, and nothing else decides
    /// what the file starts.
    pub id: ExportId,
    pub kind: ExportKind,
    /// The name of the command, or the desktop ID without `.desktop`. One owner has each name once.
    pub name: String,
    #[serde(flatten)]
    pub owner: Owner,
    pub provider: Provider,
    pub created_at: Timestamp,
    /// When the provider was last looked at in its environment.
    pub checked_at: Timestamp,
    pub state: ExportState,
    /// Why it is not active.
    pub reason: Option<String>,
    /// Whether the program gets the user's screen while it runs.
    #[serde(default)]
    pub display: bool,
    /// The files, and what Scud wrote into them. Several exports can share an icon.
    pub files: Vec<ManagedFile>,
    /// The file types that somebody chose this desktop entry for.
    pub defaults: Vec<DefaultHandler>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ExportKind {
    Command,
    DesktopEntry,
}

impl fmt::Display for ExportKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Command => "command",
            Self::DesktopEntry => "desktop entry",
        })
    }
}

/// The one installed package that an export stands for. A package with the same name in another
/// environment is another provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Provider {
    pub environment_id: EnvironmentId,
    pub generation: Option<Generation>,
    pub source_id: SourceId,
    pub package: String,
    pub arch: String,
    pub version_raw: String,
    /// The program in the root.
    pub executable: String,
}

impl Provider {
    /// Whether both are the same program, whatever version or generation it has.
    pub fn is_same(&self, other: &Self) -> bool {
        (
            &self.environment_id,
            &self.source_id,
            &self.package,
            &self.arch,
            &self.executable,
        ) == (
            &other.environment_id,
            &other.source_id,
            &other.package,
            &other.arch,
            &other.executable,
        )
    }
}

impl fmt::Display for Provider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} of {}:{} {} in {}",
            self.executable, self.source_id, self.package, self.version_raw, self.environment_id
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ExportState {
    /// The files were written.
    Active,
    /// The package is installed, and the name was not free. There is no file.
    Pending,
    /// The provider was not there when Scud last looked. The files start nothing.
    Disabled,
}

/// A desktop entry that opens files of one type without being asked for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DefaultHandler {
    pub mime_type: String,
    /// The user's own choice before, such as `firefox.desktop`. `None` when there was none.
    pub replaced: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManagedFile {
    pub path: PathBuf,
    pub sha256: Digest,
}

/// An export with what its files look like right now. Looking changes and starts nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InspectedExport {
    #[serde(flatten)]
    pub export: Export,
    pub findings: Vec<Finding>,
}

/// Something about an export that is not as Scud recorded it, and what helps.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Finding {
    pub code: FindingCode,
    /// `None` when it is about the provider.
    pub path: Option<PathBuf>,
    /// For people.
    pub message: String,
    /// The command that settles it.
    pub repair: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FindingCode {
    MissingFile,
    /// Somebody changed the file. Scud neither overwrites nor deletes it.
    EditedFile,
    UnreadableFile,
    /// The name was not free, so nothing was written.
    Pending,
    /// The provider was gone when Scud last looked.
    Disabled,
    /// The environment was removed.
    EnvironmentGone,
    /// The environment has another root now. The next start checks the provider there.
    OtherGeneration,
}

/// What became of an export.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportChange {
    pub effect: ExportEffect,
    pub export: Export,
    /// Files that stay although the export does not need them any more, because somebody changed or
    /// replaced them.
    pub kept_files: Vec<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ExportEffect {
    /// A preview. Nothing was written.
    Proposed,
    Created,
    /// The binding or a file was brought up to date.
    Updated,
    Unchanged,
    /// The name was not free.
    Pending,
    /// The provider is gone, so the files start nothing.
    Disabled,
    Retired,
}

/// The programs and desktop files of one installed package.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EntryPoints {
    /// The executables of the package in the directories that hold the commands of a root. Its
    /// internal helpers are not among them.
    pub commands: Vec<String>,
    pub desktop_files: Vec<String>,
    pub icons: Vec<String>,
}

/// The program for one type of file, before and after a choice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HandlerChange {
    pub mime_type: String,
    /// `None` when nobody chose one, so the desktop decides by itself.
    pub current: Option<HandlerChoice>,
    pub proposed: String,
    /// Whether it was recorded. Without a yes nothing changes.
    pub applied: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct HandlerChoice {
    /// The desktop entry, such as `firefox.desktop`.
    pub entry: String,
    pub set_in: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ExportError {
    #[error("there is no export `{0}`")]
    Unknown(String),
    #[error("the name `{name}` belongs to {provider}; choose another one with `--as`")]
    NameTaken {
        name: String,
        provider: Box<Provider>,
    },
    #[error("{} exists and is not Scud's; choose another name with `--as`", .0.display())]
    Occupied(PathBuf),
    #[error(
        "`{name}` already starts {}; choose another name with `--as`, or take its place with \
         `--override`", .path.display()
    )]
    Shadows { name: String, path: PathBuf },
    #[error("`{name}` is the desktop entry {} already; choose another name with `--as`", .path.display())]
    ShadowsEntry { name: String, path: PathBuf },
    #[error(
        "`{0}` cannot be the name of a command or desktop entry: use letters, digits and `._+-`, \
         and not the form of an export's ID"
    )]
    InvalidName(String),
    #[error("`{package}` is not installed in {environment}")]
    NotInstalled {
        package: String,
        environment: EnvironmentId,
    },
    #[error("`{package}` has no {}", describe(*.kind))]
    NoEntryPoint { package: String, kind: ExportKind },
    #[error("`{package}` has more than one: {}; choose one with `--entry`", .found.join(", "))]
    ChooseEntryPoint { package: String, found: Vec<String> },
    #[error("`{package}` has no `{entry}` among: {}", .found.join(", "))]
    OtherEntryPoint {
        package: String,
        entry: String,
        found: Vec<String>,
    },
    #[error("{file} cannot be exported: {reason}")]
    Unsupported { file: String, reason: String },
    /// Nothing was started, and no other program was tried.
    #[error("`{name}` starts nothing now: {reason}")]
    ProviderMissing { name: String, reason: String },
    #[error("the package is installed, and its export waits for a free name: {0}")]
    Pending(String),
    #[error("Scud cannot use the files of its exports: {0}")]
    Files(String),
    #[error("there is no home directory for exports")]
    NoPlace,
}

fn describe(kind: ExportKind) -> &'static str {
    match kind {
        ExportKind::Command => "command that people start",
        ExportKind::DesktopEntry => "desktop entry",
    }
}

impl ExportError {
    pub(crate) fn classify(&self) -> (&'static str, Domain, Status, Retry) {
        use Status::{Failed, Partial, Rejected};
        let (code, domain, status) = match self {
            Self::Unknown(_) => ("export-unknown", Domain::Request, Rejected),
            Self::NameTaken { .. } => ("export-name-taken", Domain::Request, Rejected),
            Self::Occupied(_) => ("export-file-exists", Domain::Target, Rejected),
            Self::Shadows { .. } | Self::ShadowsEntry { .. } => {
                ("export-would-shadow", Domain::Target, Rejected)
            }
            Self::InvalidName(_) => ("invalid-identifier", Domain::Request, Rejected),
            Self::NotInstalled { .. } => ("package-not-installed", Domain::Target, Rejected),
            Self::NoEntryPoint { .. } | Self::OtherEntryPoint { .. } => {
                ("no-entry-point", Domain::Request, Rejected)
            }
            Self::ChooseEntryPoint { .. } => ("entry-point-ambiguous", Domain::Request, Rejected),
            Self::Unsupported { .. } => ("desktop-entry-unsupported", Domain::Capability, Rejected),
            Self::ProviderMissing { .. } => ("export-disabled", Domain::Target, Rejected),
            Self::Pending(_) => ("export-pending", Domain::Target, Partial),
            Self::Files(_) => ("export-files-unusable", Domain::Store, Failed),
            Self::NoPlace => ("missing-capability", Domain::Capability, Rejected),
        };
        (code, domain, status, Retry::Never)
    }
}
