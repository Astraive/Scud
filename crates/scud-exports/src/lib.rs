//! Commands and desktop entries of the host that start a program of an environment.
//!
//! The registry says what each name leads to. A file holds only the ID of its export, so whatever
//! happens to a package, a file never starts another program than the recorded one.
//! `docs/decisions/scud-exp-001.md` has the reasons.

use std::{
    fs::{self, DirBuilder, File},
    io::{self, ErrorKind, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};

use rustix::{
    fs::{CWD, RenameFlags, renameat_with},
    rand::{GetRandomFlags, getrandom},
};
use scud_core::{
    Cause, DefaultHandler, Digest, Export, ExportChange, ExportEffect, ExportError, ExportId,
    ExportKind, ExportState, Finding, FindingCode, ManagedFile, Owner, Provider, Timestamp,
};
use scud_store::{Ledger, StoreError};

mod command;
mod desktop;
mod handlers;

pub use command::command_name;
pub use desktop::{DesktopFile, Icon, desktop_name};

pub type Result<T> = std::result::Result<T, Problem>;

/// Why something about an export did not work.
#[derive(Debug)]
pub enum Problem {
    Export(ExportError),
    Store(StoreError),
}

impl From<ExportError> for Problem {
    fn from(error: ExportError) -> Self {
        Self::Export(error)
    }
}

impl From<StoreError> for Problem {
    fn from(error: StoreError) -> Self {
        Self::Store(error)
    }
}

impl From<Problem> for Cause {
    fn from(problem: Problem) -> Self {
        match problem {
            Problem::Export(error) => error.into(),
            Problem::Store(error) => ExportError::Files(error.to_string()).into(),
        }
    }
}

/// Where the files of one user belong.
#[derive(Debug, Clone)]
pub struct Places {
    /// Holds commands, such as `~/.local/bin`.
    pub commands: PathBuf,
    /// Holds desktop entries.
    pub applications: PathBuf,
    /// Holds icon themes.
    pub icons: PathBuf,
    /// The user's own choice of programs for file types.
    pub handlers: PathBuf,
    /// Where such choices of the system are, strongest first. Scud only reads them.
    pub system_handlers: Vec<PathBuf>,
    /// Where the user's shell looks for commands.
    pub search: Vec<PathBuf>,
    /// The `scud` program that the files start.
    pub launcher: PathBuf,
    /// Holds the registry and a copy of every file that Scud wrote.
    pub records: PathBuf,
}

/// Everything that is decided about an export before it is recorded.
pub struct Draft<'a> {
    pub kind: ExportKind,
    pub name: String,
    pub provider: Provider,
    pub now: Timestamp,
    /// Whether it may take the place of a command that the user's shell finds now.
    pub overrides: bool,
    /// Whether to remember the export if its name is not free.
    pub may_wait: bool,
    /// Only for a desktop entry.
    pub desktop: Option<&'a DesktopFile>,
}

pub struct Exports<'a> {
    places: &'a Places,
    registry: Ledger<Export>,
    owner: Owner,
}

struct Contents {
    path: PathBuf,
    bytes: Vec<u8>,
    mode: u32,
}

impl Contents {
    fn managed(&self) -> ManagedFile {
        ManagedFile {
            path: self.path.clone(),
            sha256: Digest::of(&self.bytes),
        }
    }
}

impl<'a> Exports<'a> {
    pub fn new(places: &'a Places, owner: Owner, written_by: &str) -> Self {
        Self {
            registry: Ledger::new(places.records.join("registry.json"), written_by),
            places,
            owner,
        }
    }

    pub fn all(&self) -> Result<Vec<Export>> {
        Ok(self.registry.read()?)
    }

    /// Finds an export by its name or ID.
    pub fn find(&self, reference: &str) -> Result<Export> {
        let mut all = self.all()?.into_iter();
        let found = all.find(|export| is_called(export, reference));
        Ok(found.ok_or_else(|| ExportError::Unknown(reference.to_owned()))?)
    }

    /// What creating an export would do. It writes nothing.
    pub fn propose(&self, draft: &Draft) -> Result<ExportChange> {
        let (export, _) = self.plan(&self.all()?, draft)?;
        Ok(change(ExportEffect::Proposed, export))
    }

    /// Records an export and writes its files. An existing file is never replaced, whoever comes
    /// first. The same export again changes nothing.
    pub fn create(&self, draft: &Draft) -> Result<ExportChange> {
        let claimed = self.registry.edit(|all| {
            let planned = self.plan(all, draft);
            let (export, contents) = match planned {
                Err(Problem::Export(error)) if draft.may_wait && is_about_the_name(&error) => {
                    let waiting = self.waiting(all, draft, &error)?;
                    record(all, &waiting);
                    return Ok((ExportEffect::Pending, waiting, Vec::new(), None));
                }
                planned => planned?,
            };
            let before = all.iter().find(|known| known.id == export.id).cloned();
            let effect = match &before {
                Some(before) if is_same_binding(before, &export) && self.is_intact(before) => {
                    return Ok((ExportEffect::Unchanged, before.clone(), Vec::new(), None));
                }
                Some(before) if before.state != ExportState::Pending => ExportEffect::Updated,
                _ => ExportEffect::Created,
            };
            record(all, &export);
            if let Some(before) = &before {
                // What the package or Scud's own place has changed since.
                let mut old = before.clone();
                old.files.retain(|file| !export.files.contains(file));
                self.delete_files(all, &old)?;
            }
            Ok::<_, Problem>((effect, export, contents, before))
        })?;
        let (effect, export, contents, before) = claimed;
        // From here on the name is taken. After a crash the registry says what is missing.
        for file in &contents {
            if let Err(problem) = self.write(file) {
                return self.give_up(draft, export, before, problem);
            }
        }
        if draft.kind == ExportKind::DesktopEntry {
            self.refresh_menus();
        }
        Ok(change(effect, export))
    }

    /// Takes a claim back whose files could not be written, and removes those that were.
    fn give_up(
        &self,
        draft: &Draft,
        export: Export,
        before: Option<Export>,
        problem: Problem,
    ) -> Result<ExportChange> {
        self.registry.edit(|all| {
            self.delete_files(all, &export)?;
            all.retain(|known| known.id != export.id);
            let waiting = match &problem {
                Problem::Export(error) if draft.may_wait && is_about_the_name(error) => {
                    Some(self.waiting(all, draft, error)?)
                }
                _ => None,
            };
            if let Some(kept) = waiting.as_ref().or(before.as_ref()) {
                record(all, kept);
            }
            match waiting {
                Some(waiting) => Ok(change(ExportEffect::Pending, waiting)),
                None => Err(problem),
            }
        })
    }

    /// The export and the files that it needs, if its name is free.
    fn plan(&self, all: &[Export], draft: &Draft) -> Result<(Export, Vec<Contents>)> {
        let named = |known: &&Export| {
            // One that waits has no claim to the name.
            known.name == draft.name && known.state != ExportState::Pending
        };
        let existing = all.iter().find(named);
        let is_other =
            |one: &&Export| one.kind != draft.kind || !one.provider.is_same(&draft.provider);
        if let Some(existing) = existing.filter(is_other) {
            return Err(ExportError::NameTaken {
                name: draft.name.clone(),
                provider: Box::new(existing.provider.clone()),
            }
            .into());
        }
        let existing = existing.or_else(|| {
            all.iter().find(|known| {
                known.state == ExportState::Pending
                    && known.kind == draft.kind
                    && known.provider.is_same(&draft.provider)
            })
        });
        if draft.kind == ExportKind::Command && !draft.overrides {
            self.check_shadow(&draft.name, existing)?;
        }
        let id = match existing {
            Some(existing) => existing.id.clone(),
            None => new_id()?,
        };
        let contents = match draft.desktop {
            Some(desktop) => desktop.contents(&id, &draft.name, &draft.provider, self.places),
            None => vec![command::contents(
                &id,
                &draft.name,
                &draft.provider,
                self.places,
            )],
        };
        for file in &contents {
            let own = file.managed();
            let is_known = |file: &ManagedFile| all.iter().any(|known| known.files.contains(file));
            // The file of this export as Scud wrote it before, which `create` replaces.
            let is_before = |found: &Digest| {
                let mut files = existing.iter().flat_map(|known| &known.files);
                files.any(|known| known.path == own.path && known.sha256 == *found)
            };
            match digest(&file.path) {
                Ok(None) => {}
                // Two entries can share an icon.
                Ok(Some(found)) if found == own.sha256 && is_known(&own) => {}
                Ok(Some(found)) if is_before(&found) => {}
                _ => return Err(ExportError::Occupied(file.path.clone()).into()),
            }
        }
        let export = Export {
            id,
            kind: draft.kind,
            name: draft.name.clone(),
            owner: self.owner,
            provider: draft.provider.clone(),
            created_at: existing
                .map_or_else(|| draft.now.clone(), |known| known.created_at.clone()),
            checked_at: draft.now.clone(),
            state: ExportState::Active,
            reason: None,
            files: contents.iter().map(Contents::managed).collect(),
            defaults: existing.map_or_else(Vec::new, |known| known.defaults.clone()),
        };
        Ok((export, contents))
    }

    fn waiting(&self, all: &[Export], draft: &Draft, reason: &ExportError) -> Result<Export> {
        let mut known = all.iter();
        let known = known.find(|known| {
            known.kind == draft.kind
                && known.provider.is_same(&draft.provider)
                && known.state == ExportState::Pending
        });
        Ok(Export {
            id: known.map_or_else(new_id, |known| Ok(known.id.clone()))?,
            kind: draft.kind,
            name: draft.name.clone(),
            owner: self.owner,
            provider: draft.provider.clone(),
            created_at: draft.now.clone(),
            checked_at: draft.now.clone(),
            state: ExportState::Pending,
            reason: Some(reason.to_string()),
            files: Vec::new(),
            defaults: Vec::new(),
        })
    }

    /// Looks whether the user's shell already finds a program with this name.
    fn check_shadow(&self, name: &str, existing: Option<&Export>) -> Result<()> {
        let is_own = |path: &Path| {
            let mut files = existing.iter().flat_map(|known| &known.files);
            files.any(|file| file.path == path)
        };
        let found = self
            .places
            .search
            .iter()
            .map(|directory| directory.join(name));
        let found = found.filter(|path| !is_own(path) && *path != self.places.commands.join(name));
        for path in found {
            let is_program = fs::metadata(&path)
                .is_ok_and(|found| found.is_file() && found.permissions().mode() & 0o111 != 0);
            if is_program {
                let name = name.to_owned();
                return Err(ExportError::Shadows { name, path }.into());
            }
        }
        Ok(())
    }

    /// Everything about the files of an export that is not as Scud wrote it. It writes nothing.
    pub fn findings(&self, export: &Export) -> Vec<Finding> {
        let name = &export.name;
        let mut found = Vec::new();
        let reason = export.reason.clone().unwrap_or_default();
        match export.state {
            ExportState::Active => {}
            ExportState::Pending => found.push(Finding {
                code: FindingCode::Pending,
                path: None,
                message: format!("it waits for a free name: {reason}"),
                repair: format!(
                    "scud export {} --env {} --as <other name>",
                    export.provider.package, export.provider.environment_id
                ),
            }),
            ExportState::Disabled => found.push(Finding {
                code: FindingCode::Disabled,
                path: None,
                message: format!("it starts nothing: {reason}"),
                repair: format!("scud unexport {name}"),
            }),
        }
        for file in &export.files {
            let path = file.path.display();
            let (code, message, repair) = match digest(&file.path) {
                Ok(Some(found)) if found == file.sha256 => continue,
                Ok(Some(_)) => (
                    FindingCode::EditedFile,
                    format!("{path} was changed since Scud wrote it"),
                    // It forgets the export and leaves the file.
                    format!("scud unexport {name}"),
                ),
                Ok(None) => (
                    FindingCode::MissingFile,
                    format!("{path} is missing"),
                    format!("scud exports {name} --repair"),
                ),
                Err(error) => (
                    FindingCode::UnreadableFile,
                    format!("{path} cannot be read: {error}"),
                    format!("scud unexport {name}"),
                ),
            };
            found.push(Finding {
                code,
                path: Some(file.path.clone()),
                message,
                repair,
            });
        }
        found
    }

    fn is_intact(&self, export: &Export) -> bool {
        let same = |file: &ManagedFile| {
            digest(&file.path).is_ok_and(|found| found.as_ref() == Some(&file.sha256))
        };
        export.files.iter().all(same)
    }

    /// Writes the missing files of an export again, from the copies that Scud kept. A file that
    /// somebody changed stays as it is.
    pub fn repair(&self, reference: &str) -> Result<ExportChange> {
        let export = self.find(reference)?;
        let mut effect = ExportEffect::Unchanged;
        for file in &export.files {
            if digest(&file.path).map_err(files)?.is_some() {
                continue;
            }
            let bytes = fs::read(self.copy_of(&file.sha256)).map_err(files)?;
            let mode = match export.kind {
                ExportKind::Command => 0o755,
                ExportKind::DesktopEntry => 0o644,
            };
            let path = file.path.clone();
            self.write(&Contents { path, bytes, mode })?;
            effect = ExportEffect::Updated;
        }
        Ok(change(effect, export))
    }

    /// Records what the provider is now, or why it is not there. The files stay the same.
    pub fn rebind(
        &self,
        id: &ExportId,
        provider: std::result::Result<Provider, String>,
        now: Timestamp,
    ) -> Result<Option<ExportChange>> {
        self.registry.edit(|all| {
            let Some(export) = all.iter_mut().find(|export| export.id == *id) else {
                return Ok(None);
            };
            if export.state == ExportState::Pending {
                return Ok(None);
            }
            let before = (export.provider.clone(), export.state);
            match provider {
                Ok(provider) => {
                    export.provider = provider;
                    export.state = ExportState::Active;
                    export.reason = None;
                }
                Err(reason) => {
                    export.state = ExportState::Disabled;
                    export.reason = Some(reason);
                }
            }
            let effect = match export.state {
                ExportState::Disabled => ExportEffect::Disabled,
                state if before == (export.provider.clone(), state) => {
                    return Ok(Some(change(ExportEffect::Unchanged, export.clone())));
                }
                _ => ExportEffect::Updated,
            };
            export.checked_at = now;
            Ok(Some(change(effect, export.clone())))
        })
    }

    /// Forgets an export and deletes its files, except those that somebody changed or that
    /// another export needs too.
    pub fn retire(&self, reference: &str) -> Result<ExportChange> {
        let retired = self.registry.edit(|all| {
            let at = all.iter().position(|export| is_called(export, reference));
            let at = at.ok_or_else(|| ExportError::Unknown(reference.to_owned()))?;
            let export = all.remove(at);
            for chosen in &export.defaults {
                handlers::restore(self.places, chosen, &export.name)?;
            }
            let kept_files = self.delete_files(all, &export)?;
            Ok::<_, Problem>(ExportChange {
                effect: ExportEffect::Retired,
                export,
                kept_files,
            })
        })?;
        if retired.export.kind == ExportKind::DesktopEntry {
            self.refresh_menus();
        }
        Ok(retired)
    }

    /// Deletes the unchanged files of an export that no other one has, and returns the changed.
    fn delete_files(&self, others: &[Export], export: &Export) -> Result<Vec<PathBuf>> {
        let mut kept = Vec::new();
        for file in &export.files {
            let mut others = others.iter().filter(|other| other.id != export.id);
            if others.any(|other| other.files.contains(file)) {
                continue;
            }
            match digest(&file.path).map_err(files)? {
                Some(found) if found == file.sha256 => {
                    fs::remove_file(&file.path).map_err(files)?;
                }
                Some(_) => kept.push(file.path.clone()),
                None => {}
            }
            let _ = fs::remove_file(self.copy_of(&file.sha256));
        }
        Ok(kept)
    }

    /// Who opens files of a type now: the desktop entry, and the file that says so.
    pub fn handler(&self, mime_type: &str) -> Result<Option<(String, PathBuf)>> {
        handlers::current(self.places, mime_type)
    }

    /// Makes a desktop entry the user's own choice for a type. The caller has asked the user.
    pub fn choose_handler(&self, reference: &str, mime_type: &str) -> Result<ExportChange> {
        self.registry.edit(|all| {
            let mut found = all.iter_mut();
            let export = found
                .find(|export| {
                    export.kind == ExportKind::DesktopEntry && is_called(export, reference)
                })
                .ok_or_else(|| ExportError::Unknown(reference.to_owned()))?;
            if export.defaults.iter().any(|one| one.mime_type == mime_type) {
                return Ok(change(ExportEffect::Unchanged, export.clone()));
            }
            let replaced = handlers::choose(self.places, mime_type, &export.name)?;
            export.defaults.push(DefaultHandler {
                mime_type: mime_type.to_owned(),
                replaced,
            });
            Ok(change(ExportEffect::Updated, export.clone()))
        })
    }

    fn copy_of(&self, sha256: &Digest) -> PathBuf {
        self.places.records.join("files").join(sha256.as_str())
    }

    fn write(&self, file: &Contents) -> Result<()> {
        let sha256 = Digest::of(&file.bytes);
        let copy = self.copy_of(&sha256);
        if digest(&copy).map_err(files)?.as_ref() != Some(&sha256) {
            place(&copy, &file.bytes, 0o600, RenameFlags::empty()).map_err(files)?;
        }
        if digest(&file.path).is_ok_and(|found| found.as_ref() == Some(&sha256)) {
            return Ok(());
        }
        match place(&file.path, &file.bytes, file.mode, RenameFlags::NOREPLACE) {
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                Err(ExportError::Occupied(file.path.clone()).into())
            }
            placed => placed.map_err(files),
        }
    }

    /// Lets the desktop know which files the entries open. Without that program, a new entry is
    /// in the menu all the same, and is only not offered for its file types.
    fn refresh_menus(&self) {
        let program = "/usr/bin/update-desktop-database";
        let _ = std::process::Command::new(program)
            .arg("-q")
            .arg(&self.places.applications)
            .status();
    }
}

fn is_called(export: &Export, reference: &str) -> bool {
    export.name == reference || export.id.as_str() == reference
}

fn is_about_the_name(error: &ExportError) -> bool {
    matches!(
        error,
        ExportError::NameTaken { .. } | ExportError::Occupied(_) | ExportError::Shadows { .. }
    )
}

fn is_same_binding(one: &Export, other: &Export) -> bool {
    (&one.name, &one.provider, one.state, &one.files)
        == (&other.name, &other.provider, other.state, &other.files)
}

fn record(all: &mut Vec<Export>, export: &Export) {
    match all.iter_mut().find(|known| known.id == export.id) {
        Some(known) => *known = export.clone(),
        None => all.push(export.clone()),
    }
}

fn change(effect: ExportEffect, export: Export) -> ExportChange {
    ExportChange {
        effect,
        export,
        kept_files: Vec::new(),
    }
}

fn new_id() -> Result<ExportId> {
    let mut bytes = [0; 16];
    getrandom(&mut bytes, GetRandomFlags::empty()).map_err(|error| files(error.into()))?;
    let digits: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    Ok(format!("exp-{digits}").parse().expect("allowed characters"))
}

/// The digest of a file, without following a link: a link is never what Scud wrote.
fn digest(path: &Path) -> io::Result<Option<Digest>> {
    match fs::symlink_metadata(path) {
        Ok(found) if found.is_file() => Digest::of_file(path).map(Some),
        Ok(_) => Err(io::Error::other("it is no regular file")),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// Writes a complete file in one step.
fn place(path: &Path, bytes: &[u8], mode: u32, flags: RenameFlags) -> io::Result<()> {
    let directory = path.parent().unwrap_or(Path::new("/"));
    DirBuilder::new()
        .recursive(true)
        .mode(0o755)
        .create(directory)?;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let new = directory.join(format!(".{name}.scud-{}", std::process::id()));
    let _ = fs::remove_file(&new);
    let mut file = File::options()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(&new)?;
    let placed = file
        .write_all(bytes)
        .and_then(|()| file.sync_all())
        .and_then(|()| Ok(renameat_with(CWD, &new, CWD, path, flags)?));
    if placed.is_err() {
        let _ = fs::remove_file(&new);
    }
    placed
}

fn files(error: io::Error) -> Problem {
    ExportError::Files(error.to_string()).into()
}
