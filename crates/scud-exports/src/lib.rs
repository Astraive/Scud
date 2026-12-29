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
use scud_store::{Held, Ledger, StoreError};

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
    /// Holds the desktop entries of the system, which one of the user with the same ID replaces.
    /// Scud only reads them.
    pub system_applications: Vec<PathBuf>,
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
    /// Whether the program gets the user's screen while it runs.
    pub display: bool,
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

/// A file that the plan allows, and what was at that path before the claim was recorded.
struct Planned {
    file: Contents,
    observed: Option<Digest>,
}

/// A file that a call has put in place, and what it took the place of.
struct Placed {
    file: ManagedFile,
    mode: u32,
    before: Option<Digest>,
}

/// What is at the place of a file that Scud wrote.
#[derive(Debug, PartialEq, Eq)]
enum Condition {
    Intact,
    Missing,
    /// Another file.
    Edited,
    /// A link, a directory or something else that Scud cannot read as a file, and why.
    Unreadable(String),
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
        find(&self.all()?, reference).cloned()
    }

    /// What creating an export would do. It writes nothing.
    pub fn propose(&self, draft: &Draft) -> Result<ExportChange> {
        let (export, _) = self.plan(&self.all()?, draft)?;
        Ok(change(ExportEffect::Proposed, export))
    }

    /// Records an export and writes its files. A file of somebody else is never replaced, whoever
    /// comes first. The same export again changes nothing.
    pub fn create(&self, draft: &Draft) -> Result<ExportChange> {
        // Until the end, so that nobody sees or removes a claim without its files.
        let mut held = self.registry.hold()?;
        let (export, contents) = match self.plan(&held.records, draft) {
            Err(Problem::Export(error)) if draft.may_wait && is_about_the_name(&error) => {
                return self.wait(&mut held, draft, &error);
            }
            planned => planned?,
        };
        let mut known = held.records.iter();
        let before = known.find(|known| known.id == export.id).cloned();
        let effect = match &before {
            Some(before) if is_same_binding(before, &export) && self.is_intact(before) => {
                return Ok(change(ExportEffect::Unchanged, before.clone()));
            }
            Some(before) if before.state != ExportState::Pending => ExportEffect::Updated,
            _ => ExportEffect::Created,
        };
        let old = before.as_ref().map_or(&[][..], |before| &before.files);
        if old.is_empty() {
            // After a crash the registry says what is missing. The other way around there would be
            // a file that nobody knows.
            record(&mut held.records, &export);
            held.save()?;
        }
        let mut placed = Vec::new();
        let written = contents
            .iter()
            .try_for_each(|one| self.write(&one.file, one.observed.as_ref(), &mut placed))
            .and_then(|()| {
                record(&mut held.records, &export);
                Ok(held.save()?)
            });
        if let Err(problem) = written {
            self.take_back(&placed);
            match &before {
                Some(before) => record(&mut held.records, before),
                None => held.records.retain(|known| known.id != export.id),
            }
            for file in &export.files {
                self.drop_copy(&held.records, file);
            }
            return match problem {
                Problem::Export(error) if draft.may_wait && is_about_the_name(&error) => {
                    self.wait(&mut held, draft, &error)
                }
                problem => held.save().map_err(Problem::from).and(Err(problem)),
            };
        }
        // What the package or Scud's own place has changed since.
        let (replaced, left): (Vec<_>, Vec<_>) = old.iter().cloned().partition(|file| {
            let mut paths = export.files.iter().map(|new| &new.path);
            paths.any(|path| *path == file.path)
        });
        for file in &replaced {
            self.drop_copy(&held.records, file);
        }
        let kept_files = self.delete_files(&held.records, &left)?;
        drop(held);
        if draft.kind == ExportKind::DesktopEntry {
            self.refresh_menus();
        }
        Ok(ExportChange {
            kept_files,
            ..change(effect, export)
        })
    }

    /// Remembers an export whose name is not free.
    fn wait(
        &self,
        held: &mut Held<Export>,
        draft: &Draft,
        reason: &ExportError,
    ) -> Result<ExportChange> {
        let waiting = self.waiting(&held.records, draft, reason)?;
        record(&mut held.records, &waiting);
        held.save()?;
        Ok(change(ExportEffect::Pending, waiting))
    }

    /// Undoes what one call has written, and nothing else.
    fn take_back(&self, placed: &[Placed]) {
        for Placed { file, mode, before } in placed.iter().rev() {
            if self.condition(file) != Condition::Intact {
                continue;
            }
            // What cannot be undone is reported as a difference by `scud exports`.
            let _ = match before {
                None => fs::remove_file(&file.path),
                Some(before) => fs::read(self.copy_of(before))
                    .and_then(|bytes| place(&file.path, &bytes, *mode, RenameFlags::empty())),
            };
        }
    }

    /// The export and the files that it needs, if its name is free.
    fn plan(&self, all: &[Export], draft: &Draft) -> Result<(Export, Vec<Planned>)> {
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
        match draft.kind {
            ExportKind::Command if draft.overrides => {}
            ExportKind::Command => self.check_shadow(&draft.name, existing)?,
            ExportKind::DesktopEntry => desktop::check_id(&draft.name, self.places)?,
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
        let mut planned = Vec::new();
        for file in contents {
            let own = file.managed();
            // The file of this export as Scud wrote it before, which `create` replaces.
            let is_before = |found: &Digest| {
                let mut files = existing.iter().flat_map(|known| &known.files);
                files.any(|known| known.path == own.path && known.sha256 == *found)
            };
            let observed = match digest(&file.path) {
                Ok(None) => None,
                // Two entries can share an icon that the registry already claims. Identical bytes
                // at an unclaimed path are not evidence that Scud wrote the file.
                Ok(Some(found)) if found == own.sha256 && is_used(all, &own) => Some(found),
                Ok(Some(found)) if is_before(&found) => Some(found),
                _ => return Err(ExportError::Occupied(file.path.clone()).into()),
            };
            planned.push(Planned { file, observed });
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
            display: draft.display,
            files: planned.iter().map(|one| one.file.managed()).collect(),
            defaults: existing.map_or_else(Vec::new, |known| known.defaults.clone()),
        };
        Ok((export, planned))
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
            display: draft.display,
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
            let (code, message, repair) = match self.condition(file) {
                Condition::Intact => continue,
                Condition::Edited => (
                    FindingCode::EditedFile,
                    format!("{path} was changed since Scud wrote it"),
                    // It forgets the export and leaves the file.
                    format!("scud unexport {name}"),
                ),
                Condition::Missing => (
                    FindingCode::MissingFile,
                    format!("{path} is missing"),
                    format!("scud exports {name} --repair"),
                ),
                Condition::Unreadable(reason) => (
                    FindingCode::UnreadableFile,
                    format!("{path} cannot be read: {reason}"),
                    // Like an edited one, it stays.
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
        let mut files = export.files.iter();
        files.all(|file| self.condition(file) == Condition::Intact)
    }

    fn condition(&self, file: &ManagedFile) -> Condition {
        match digest(&file.path) {
            Ok(Some(found)) if found == file.sha256 => Condition::Intact,
            Ok(Some(_)) => Condition::Edited,
            Ok(None) => Condition::Missing,
            Err(error) => Condition::Unreadable(error.to_string()),
        }
    }

    /// Writes the missing files of an export again, from the copies that Scud kept. A file that
    /// somebody changed stays as it is.
    pub fn repair(&self, reference: &str) -> Result<ExportChange> {
        // Nobody retires the export meanwhile.
        let held = self.registry.hold()?;
        let export = find(&held.records, reference)?;
        let mut effect = ExportEffect::Unchanged;
        for file in &export.files {
            if self.condition(file) != Condition::Missing {
                continue;
            }
            let bytes = fs::read(self.copy_of(&file.sha256)).map_err(files)?;
            let mode = match export.kind {
                ExportKind::Command => 0o755,
                ExportKind::DesktopEntry => 0o644,
            };
            let path = file.path.clone();
            self.write(&Contents { path, bytes, mode }, None, &mut Vec::new())?;
            effect = ExportEffect::Updated;
        }
        Ok(change(effect, export.clone()))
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
            forget_choice(all, &export, None);
            let kept_files = self.delete_files(all, &export.files)?;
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

    /// Deletes those files that no export has any more, and returns those that stay, because
    /// somebody put something else in their place.
    fn delete_files(&self, all: &[Export], left: &[ManagedFile]) -> Result<Vec<PathBuf>> {
        let mut kept = Vec::new();
        for file in left.iter().filter(|file| !is_used(all, file)) {
            match self.condition(file) {
                Condition::Intact => fs::remove_file(&file.path).map_err(files)?,
                Condition::Edited | Condition::Unreadable(_) => kept.push(file.path.clone()),
                Condition::Missing => {}
            }
            self.drop_copy(all, file);
        }
        Ok(kept)
    }

    fn drop_copy(&self, all: &[Export], file: &ManagedFile) {
        if !is_used(all, file) {
            let _ = fs::remove_file(self.copy_of(&file.sha256));
        }
    }

    /// Who opens files of a type now: the desktop entry, and the file that says so.
    pub fn handler(&self, mime_type: &str) -> Result<Option<(String, PathBuf)>> {
        handlers::current(self.places, mime_type)
    }

    /// Makes a desktop entry the user's own choice for a type. The caller has asked the user.
    pub fn choose_handler(&self, reference: &str, mime_type: &str) -> Result<ExportChange> {
        self.registry.edit(|all| {
            let mut found = all.iter();
            let at = found.position(|export| {
                export.kind == ExportKind::DesktopEntry && is_called(export, reference)
            });
            let at = at.ok_or_else(|| ExportError::Unknown(reference.to_owned()))?;
            let export = all[at].clone();
            // The file says what counts, because somebody may have chosen again since.
            let current = handlers::current(self.places, mime_type)?;
            if current.is_some_and(|(entry, _)| entry == handlers::entry(&export.name)) {
                return Ok(change(ExportEffect::Unchanged, export));
            }
            let replaced = handlers::choose(self.places, mime_type, &export.name)?
                .and_then(|value| handlers::without(&value, &export.name, None));
            // An earlier choice of this entry is over.
            forget_choice(all, &export, Some(mime_type));
            let export = &mut all[at];
            export.defaults.retain(|one| one.mime_type != mime_type);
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

    /// Puts a planned file in its place and notes what it writes in `placed`. A path that was
    /// absent must still be free, even if another file with matching bytes has appeared.
    fn write(
        &self,
        file: &Contents,
        observed: Option<&Digest>,
        placed: &mut Vec<Placed>,
    ) -> Result<()> {
        let sha256 = Digest::of(&file.bytes);
        let copy = self.copy_of(&sha256);
        if digest(&copy).map_err(files)?.as_ref() != Some(&sha256) {
            place(&copy, &file.bytes, 0o600, RenameFlags::empty()).map_err(files)?;
        }
        let before = match digest(&file.path) {
            Ok(found) if found.as_ref() == observed => found,
            _ => return Err(ExportError::Occupied(file.path.clone()).into()),
        };
        if before.as_ref() == Some(&sha256) {
            return Ok(());
        }
        let flags = match before {
            Some(_) => RenameFlags::empty(),
            None => RenameFlags::NOREPLACE,
        };
        match place(&file.path, &file.bytes, file.mode, flags) {
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {
                return Err(ExportError::Occupied(file.path.clone()).into());
            }
            done => done.map_err(files)?,
        }
        placed.push(Placed {
            file: file.managed(),
            mode: file.mode,
            before,
        });
        Ok(())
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

fn find<'e>(all: &'e [Export], reference: &str) -> Result<&'e Export> {
    let found = all.iter().find(|export| is_called(export, reference));
    Ok(found.ok_or_else(|| ExportError::Unknown(reference.to_owned()))?)
}

/// Whether an export has this file. Two entries can share an icon.
fn is_used(all: &[Export], file: &ManagedFile) -> bool {
    all.iter().any(|export| export.files.contains(file))
}

/// Takes an entry out of what the other ones would bring back, for one type or for all. Whatever
/// it had replaced itself takes its place there.
fn forget_choice(all: &mut [Export], export: &Export, mime_type: Option<&str>) {
    let others = all.iter_mut().filter(|other| other.id != export.id);
    for chosen in others.flat_map(|other| &mut other.defaults) {
        if mime_type.is_some_and(|mime_type| mime_type != chosen.mime_type) {
            continue;
        }
        let mut own = export.defaults.iter();
        let own = own.find(|own| own.mime_type == chosen.mime_type);
        let own = own.and_then(|own| own.replaced.as_deref());
        if let Some(value) = &chosen.replaced {
            chosen.replaced = handlers::without(value, &export.name, own);
        }
    }
}

fn is_about_the_name(error: &ExportError) -> bool {
    matches!(
        error,
        ExportError::NameTaken { .. }
            | ExportError::Occupied(_)
            | ExportError::Shadows { .. }
            | ExportError::ShadowsEntry { .. }
    )
}

fn is_same_binding(one: &Export, other: &Export) -> bool {
    (&one.name, &one.provider, one.state, one.display, &one.files)
        == (
            &other.name,
            &other.provider,
            other.state,
            other.display,
            &other.files,
        )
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

#[cfg(test)]
mod icon_ownership {
    use super::*;
    use std::{
        os::unix::fs::{MetadataExt, symlink},
        time::SystemTime,
    };

    fn places(home: &Path) -> Places {
        Places {
            commands: home.join("bin"),
            applications: home.join("applications"),
            system_applications: Vec::new(),
            icons: home.join("icons"),
            handlers: home.join("mimeapps.list"),
            system_handlers: Vec::new(),
            search: Vec::new(),
            launcher: home.join("scud"),
            records: home.join("exports"),
        }
    }

    fn picture() -> Vec<u8> {
        let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        bytes.extend([48u32.to_be_bytes(), 48u32.to_be_bytes()].concat());
        bytes.extend(b"\0\0\0\0IEND\xaeB`\x82");
        bytes
    }

    fn desktop() -> DesktopFile {
        DesktopFile::read(
            "viewer.desktop",
            "[Desktop Entry]\nType=Application\nName=Viewer\nExec=view\nIcon=viewer\nTerminal=true\n",
            false,
        )
        .unwrap()
        .with(Icon::new(picture()))
    }

    fn draft<'a>(name: &str, desktop: &'a DesktopFile) -> Draft<'a> {
        Draft {
            kind: ExportKind::DesktopEntry,
            name: name.to_owned(),
            provider: Provider {
                environment_id: "env-1".parse().unwrap(),
                generation: None,
                source_id: "ubuntu".parse().unwrap(),
                package: "view".to_owned(),
                arch: "amd64".to_owned(),
                version_raw: "1.0-1".to_owned(),
                executable: "/usr/bin/view".to_owned(),
            },
            now: Timestamp::from(SystemTime::now()),
            overrides: false,
            may_wait: false,
            display: false,
            desktop: Some(desktop),
        }
    }

    fn icon_path(places: &Places) -> PathBuf {
        let sha = Digest::of(picture());
        places.icons.join(format!(
            "hicolor/48x48/apps/scud-{}.png",
            &sha.as_str()[..16]
        ))
    }

    fn write_icon(path: &Path, bytes: &[u8]) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    fn occupied(result: Result<ExportChange>, path: &Path) {
        assert!(matches!(
            result,
            Err(Problem::Export(ExportError::Occupied(found))) if found == path
        ));
    }

    #[test]
    fn an_unowned_icon_is_not_claimed_even_when_its_bytes_match() {
        for bytes in [picture(), b"somebody else's icon".to_vec()] {
            let home = tempfile::tempdir().unwrap();
            let places = places(home.path());
            let path = icon_path(&places);
            write_icon(&path, &bytes);
            let inode = fs::metadata(&path).unwrap().ino();
            let exports = Exports::new(&places, Owner::User { uid: 1000 }, "test");
            let desktop = desktop();
            let mut draft = draft("test-view", &desktop);
            occupied(exports.propose(&draft), &path);
            occupied(exports.create(&draft), &path);
            assert!(exports.all().unwrap().is_empty());
            assert!(!places.applications.join("test-view.desktop").exists());
            draft.may_wait = true;
            let change = exports.create(&draft).unwrap();
            assert_eq!(change.effect, ExportEffect::Pending);
            assert!(change.export.files.is_empty());
            exports.retire("test-view").unwrap();
            assert_eq!(fs::read(&path).unwrap(), bytes);
            assert_eq!(fs::metadata(&path).unwrap().ino(), inode);
        }
    }

    #[test]
    fn two_recorded_exports_can_share_an_intact_icon_until_the_last_retires() {
        let home = tempfile::tempdir().unwrap();
        let places = places(home.path());
        let exports = Exports::new(&places, Owner::User { uid: 1000 }, "test");
        let desktop = desktop();
        let a = draft("first-view", &desktop);
        let b = draft("second-view", &desktop);
        let path = icon_path(&places);
        let first = exports.create(&a).unwrap().export;
        let inode = fs::metadata(&path).unwrap().ino();
        let second = exports.create(&b).unwrap().export;
        let managed_icon = |one: &Export| {
            one.files
                .iter()
                .any(|file| file.path == path && file.sha256 == Digest::of(picture()))
        };
        assert!(managed_icon(&first));
        assert!(managed_icon(&second));
        assert_eq!(exports.create(&a).unwrap().effect, ExportEffect::Unchanged);
        assert_eq!(fs::metadata(&path).unwrap().ino(), inode);
        exports.retire("first-view").unwrap();
        assert_eq!(fs::read(&path).unwrap(), picture());
        assert_eq!(fs::metadata(&path).unwrap().ino(), inode);
        exports.retire("second-view").unwrap();
        assert!(!path.exists());
        assert!(exports.all().unwrap().is_empty());
    }

    #[test]
    fn recorded_entry_updates_and_missing_icon_repair_still_work() {
        let home = tempfile::tempdir().unwrap();
        let places = places(home.path());
        let exports = Exports::new(&places, Owner::User { uid: 1000 }, "test");
        let desktop = desktop();
        let first = exports
            .create(&draft("test-view", &desktop))
            .unwrap()
            .export;
        let path = icon_path(&places);
        let inode = fs::metadata(&path).unwrap().ino();
        let entry = places.applications.join("test-view.desktop");
        let before = fs::read(&entry).unwrap();
        let desktop = desktop.labeled(None, "work");
        let updated = exports.create(&draft("test-view", &desktop)).unwrap();
        assert_eq!(updated.effect, ExportEffect::Updated);
        assert_eq!(updated.export.id, first.id);
        assert_ne!(fs::read(&entry).unwrap(), before);
        assert_eq!(fs::metadata(&path).unwrap().ino(), inode);
        fs::remove_file(&path).unwrap();
        assert_eq!(
            exports.repair("test-view").unwrap().effect,
            ExportEffect::Updated
        );
        assert_eq!(fs::read(&path).unwrap(), picture());
        assert_eq!(exports.findings(&updated.export), []);
        exports.retire("test-view").unwrap();
        assert!(!path.exists());
    }

    #[test]
    fn retirement_keeps_an_edited_icon_or_a_link() {
        for link in [false, true] {
            let home = tempfile::tempdir().unwrap();
            let places = places(home.path());
            let exports = Exports::new(&places, Owner::User { uid: 1000 }, "test");
            let desktop = desktop();
            let draft = draft("test-view", &desktop);
            let path = icon_path(&places);
            exports.create(&draft).unwrap();
            let replacement = home.path().join("replacement");
            if link {
                fs::remove_file(&path).unwrap();
                fs::write(&replacement, picture()).unwrap();
                symlink(&replacement, &path).unwrap();
            } else {
                fs::write(&path, b"changed icon").unwrap();
            }
            occupied(exports.create(&draft), &path);
            let retired = exports.retire("test-view").unwrap();
            assert!(retired.kept_files.contains(&path));
            if link {
                assert_eq!(fs::read_link(&path).unwrap(), replacement);
                assert_eq!(fs::read(&replacement).unwrap(), picture());
            } else {
                assert_eq!(fs::read(&path).unwrap(), b"changed icon");
            }
        }
    }

    #[test]
    fn a_file_appearing_after_planning_absence_is_never_adopted() {
        let home = tempfile::tempdir().unwrap();
        let places = places(home.path());
        let exports = Exports::new(&places, Owner::User { uid: 1000 }, "test");
        let desktop = desktop();
        let draft = draft("test-view", &desktop);
        let (_, contents) = exports.plan(&[], &draft).unwrap();
        let path = icon_path(&places);
        let planned = contents.iter().find(|one| one.file.path == path).unwrap();
        assert!(planned.observed.is_none());
        assert!(!path.exists());
        write_icon(&path, &picture());
        let inode = fs::metadata(&path).unwrap().ino();
        let mut placed = Vec::new();
        let error = exports
            .write(&planned.file, planned.observed.as_ref(), &mut placed)
            .unwrap_err();
        assert!(matches!(error, Problem::Export(ExportError::Occupied(found)) if found == path));
        assert!(placed.is_empty());
        assert_eq!(fs::read(&path).unwrap(), picture());
        assert_eq!(fs::metadata(&path).unwrap().ino(), inode);
    }
}
