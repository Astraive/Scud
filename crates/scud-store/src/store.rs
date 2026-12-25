use std::{
    fs::{self, DirBuilder, File},
    io::{self, ErrorKind, Write},
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
};

use scud_core::{InstalledPackage, Observation, Outcome, TargetIdentity, Timestamp};

use crate::{
    format::{self, Document, FORMAT, Unusable},
    reconcile,
};

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("{}: {error}", path.display())]
    Io { path: PathBuf, error: io::Error },
    #[error("{} is not a valid record: {reason}", path.display())]
    Invalid { path: PathBuf, reason: String },
    #[error("{} has format {found} of a newer Scud; this one knows up to {known}", path.display())]
    NewerFormat {
        path: PathBuf,
        found: u32,
        known: u32,
    },
    #[error("{} belongs to another backend, `{backend}`", path.display())]
    OtherTarget { path: PathBuf, backend: String },
    #[error("another Scud operation is running")]
    Busy,
    #[error("the backend reported a package twice")]
    DuplicatePackage,
}

/// The inventories of one user. Each environment has one JSON file, which is only ever replaced
/// as a whole: a reader sees the old observation or the new one.
pub struct InventoryStore {
    directory: PathBuf,
    written_by: String,
}

/// The right to write the inventory of one environment, until it is dropped.
pub struct Recorder<'s> {
    store: &'s InventoryStore,
    target: TargetIdentity,
    _lock: File,
}

struct Stored {
    contents: Vec<u8>,
    document: Document,
}

impl InventoryStore {
    /// Creates nothing. `written_by` names the Scud version and revision in what it writes.
    pub fn new(directory: impl Into<PathBuf>, written_by: impl Into<String>) -> Self {
        Self {
            directory: directory.into(),
            written_by: written_by.into(),
        }
    }

    /// The last complete observation. Reading never changes the file, even one in an old format.
    pub fn last(&self, target: &TargetIdentity) -> Result<Option<Observation>, StoreError> {
        let stored = self.read(target)?;
        Ok(stored.map(|stored| stored.document.observation))
    }

    /// Waits until no other process records this environment. Take it before asking the backend:
    /// a read that is older than the stored one would undo it and report changes that never were.
    pub fn lock(&self, target: &TargetIdentity) -> Result<Recorder<'_>, StoreError> {
        let path = self.path(target);
        let at = |error| StoreError::Io {
            path: path.clone(),
            error,
        };
        let mut builder = DirBuilder::new();
        builder.recursive(true).mode(0o700);
        builder.create(&self.directory).map_err(at)?;
        // Closing the file releases the lock, also after a crash.
        let lock = File::create(beside(&path, "lock")).map_err(at)?;
        lock.lock().map_err(at)?;
        Ok(Recorder {
            store: self,
            target: target.clone(),
            _lock: lock,
        })
    }

    fn path(&self, target: &TargetIdentity) -> PathBuf {
        // An environment ID holds no `/` and does not start with a dot.
        self.directory
            .join(format!("{}.json", target.environment_id))
    }

    fn read(&self, target: &TargetIdentity) -> Result<Option<Stored>, StoreError> {
        let path = self.path(target);
        let contents = match fs::read(&path) {
            Ok(contents) => contents,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(StoreError::Io { path, error }),
        };
        match format::parse(&contents) {
            Ok(document) if document.target.backend != target.backend => {
                Err(StoreError::OtherTarget {
                    path,
                    backend: document.target.backend.into(),
                })
            }
            Ok(document) => Ok(Some(Stored { contents, document })),
            Err(Unusable::Newer(found)) => Err(StoreError::NewerFormat {
                path,
                found,
                known: FORMAT,
            }),
            Err(Unusable::Invalid(reason)) => Err(StoreError::Invalid { path, reason }),
        }
    }
}

impl Recorder<'_> {
    /// Reconciles a complete read with the last observation and stores the result. The read must
    /// be newer than this lock and not partial: every package that is missing counts as removed.
    /// `operations` are the ones that Scud has recorded.
    pub fn record(
        self,
        packages: Vec<InstalledPackage>,
        now: Timestamp,
        operations: &[Outcome],
    ) -> Result<Observation, StoreError> {
        let path = self.store.path(&self.target);
        let at = |error| StoreError::Io {
            path: path.clone(),
            error,
        };
        let stored = self.store.read(&self.target)?;
        let (mut previous, mut upgraded_from) = (None, None);
        if let Some(Stored { contents, document }) = stored {
            if document.format != FORMAT {
                replace(&backup_path(&path, document.format), &contents).map_err(at)?;
            }
            (previous, upgraded_from) = (Some(document.observation), document.upgraded_from);
        }
        let observation = reconcile(previous, packages, now, operations);
        let duplicate = observation.packages.windows(2).any(|pair| {
            let [one, other] = [&pair[0].package, &pair[1].package];
            (&one.name, &one.arch) == (&other.name, &other.arch)
        });
        if duplicate {
            return Err(StoreError::DuplicatePackage);
        }
        let document = Document {
            format: FORMAT,
            written_by: self.store.written_by.clone(),
            target: self.target.clone(),
            observation,
            upgraded_from,
        };
        let contents = serde_json::to_vec(&document).map_err(|error| at(error.into()))?;
        replace(&path, &contents).map_err(at)?;
        Ok(document.observation)
    }
}

/// `native.json` and `lock` make `native.json.lock`, which is no environment's inventory.
fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".");
    name.push(suffix);
    name.into()
}

/// Where an upgrade keeps the old contents. Copying them back undoes the upgrade.
pub fn backup_path(path: &Path, format: u32) -> PathBuf {
    beside(path, &format!("format-{format}"))
}

/// Puts new contents in place in one step. The caller holds the lock.
pub fn replace(path: &Path, contents: &[u8]) -> io::Result<()> {
    let new = beside(path, "new");
    let mut file = File::create(&new)?;
    file.write_all(contents)?;
    file.sync_all()?;
    fs::rename(&new, path)?;
    match path.parent() {
        Some(directory) => File::open(directory)?.sync_all(),
        None => Ok(()),
    }
}
