use std::{
    fs::{self, DirBuilder, File, TryLockError},
    io::{self, ErrorKind},
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

use scud_core::{InstalledPackage, Receipt, Timestamp};
use serde::{Deserialize, Serialize};

use crate::{StoreError, store::replace};

/// The first format had no events. A record of that time keeps it, also when its outcome is added.
const WITHOUT_EVENTS: u32 = 1;
const FORMAT: u32 = 2;

/// The operations that changed one machine, or tried to. Each has one JSON file, which exists
/// before the native package manager is started and is only ever replaced as a whole.
pub struct Journal {
    directory: PathBuf,
    written_by: String,
}

/// The right to change the machine through Scud, until it is dropped.
pub struct JournalWriter<'j> {
    journal: &'j Journal,
    _lock: File,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Document {
    format: u32,
    written_by: String,
    receipt: Receipt,
    /// The installed packages before the operation.
    baseline: Vec<InstalledPackage>,
}

/// One recorded operation with what a later inspection needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub receipt: Receipt,
    pub baseline: Vec<InstalledPackage>,
}

impl Journal {
    /// Creates nothing. `written_by` names the Scud version and revision in what it writes.
    pub fn new(directory: impl Into<PathBuf>, written_by: impl Into<String>) -> Self {
        Self {
            directory: directory.into(),
            written_by: written_by.into(),
        }
    }

    /// Every operation, oldest first. An unfinished write is no operation: nothing was started
    /// for it.
    pub fn entries(&self) -> Result<Vec<Entry>, StoreError> {
        self.each()?.into_iter().collect()
    }

    /// Like [`entries`](Self::entries), with an answer of its own for each record. It fails only
    /// when nobody can say which records there are.
    pub fn each(&self) -> Result<Vec<Result<Entry, StoreError>>, StoreError> {
        let at = |error| self.at(&self.directory, error);
        let files = match fs::read_dir(&self.directory) {
            Ok(files) => files,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(at(error)),
        };
        let mut paths = files
            .map(|file| file.map(|file| file.path()))
            .collect::<io::Result<Vec<_>>>()
            .map_err(at)?;
        paths.retain(|path| {
            path.extension()
                .is_some_and(|extension| extension == "json")
        });
        // An ID starts with its time.
        paths.sort();
        Ok(paths.iter().map(|path| self.read(path)).collect())
    }

    /// Whether anybody ever changed something here through Scud, or is about to.
    pub fn exists(&self) -> bool {
        self.directory.exists()
    }

    /// Waits until the deadline for another process that changes the machine through Scud.
    pub fn lock(&self, deadline: Instant) -> Result<JournalWriter<'_>, StoreError> {
        // Everybody may see what changed the system, as in the native log.
        let mut builder = DirBuilder::new();
        builder.recursive(true).mode(0o755);
        let at = |error| self.at(&self.directory, error);
        builder.create(&self.directory).map_err(at)?;
        let lock = File::create(self.directory.join("lock")).map_err(at)?;
        loop {
            match lock.try_lock() {
                Ok(()) => break,
                Err(TryLockError::Error(error)) => return Err(at(error)),
                Err(TryLockError::WouldBlock) if Instant::now() >= deadline => {
                    return Err(StoreError::Busy);
                }
                Err(TryLockError::WouldBlock) => thread::sleep(Duration::from_millis(100)),
            }
        }
        Ok(JournalWriter {
            journal: self,
            _lock: lock,
        })
    }

    fn path(&self, id: &str) -> PathBuf {
        self.directory.join(format!("{id}.json"))
    }

    fn at(&self, path: &Path, error: io::Error) -> StoreError {
        StoreError::Io {
            path: path.to_owned(),
            error,
        }
    }

    fn read(&self, path: &Path) -> Result<Entry, StoreError> {
        let contents = fs::read(path).map_err(|error| self.at(path, error))?;
        #[derive(Deserialize)]
        struct Version {
            format: u32,
        }
        let invalid = |error: serde_json::Error| StoreError::Invalid {
            path: path.to_owned(),
            reason: error.to_string(),
        };
        let Version { format } = serde_json::from_slice(&contents).map_err(invalid)?;
        if format > FORMAT {
            return Err(StoreError::NewerFormat {
                path: path.to_owned(),
                found: format,
                known: FORMAT,
            });
        }
        let document: Document = serde_json::from_slice(&contents).map_err(invalid)?;
        let entry = Entry {
            receipt: document.receipt,
            baseline: document.baseline,
        };
        let id = path.file_stem().and_then(|name| name.to_str());
        let has_events = !entry.receipt.events.is_empty();
        let problem = if entry.receipt.operation_id.as_deref() != id {
            Some("it is the record of another operation".to_owned())
        } else if has_events != (format > WITHOUT_EVENTS) {
            Some("its history is missing or does not belong to its format".to_owned())
        } else {
            let checked = entry.receipt.check_history();
            checked.err().map(|error| error.to_string())
        };
        match problem {
            Some(reason) => Err(StoreError::Invalid {
                path: path.to_owned(),
                reason,
            }),
            None => Ok(entry),
        }
    }
}

impl JournalWriter<'_> {
    /// An ID that no operation has yet, such as `20261222T130700Z-1`.
    pub fn new_id(&self, now: &Timestamp) -> String {
        let time = now.to_string().replace(['-', ':'], "");
        (1..)
            .map(|count| format!("{time}-{count}"))
            .find(|id| !self.journal.path(id).exists())
            .expect("a free number")
    }

    /// Stores the entry and reads it back from the file, so that whoever continues has a record
    /// that a later process can read too. What was recorded before cannot be taken back.
    pub fn write(&self, id: &str, entry: &Entry) -> Result<(), StoreError> {
        let path = self.journal.path(id);
        let refused = |reason: String| StoreError::Invalid {
            path: path.clone(),
            reason,
        };
        let checked = entry.receipt.check_history();
        checked.map_err(|error| refused(error.to_string()))?;
        if path.exists() {
            let known = self.journal.read(&path)?;
            if !entry.receipt.events.starts_with(&known.receipt.events) {
                let reason = "the new record does not go on from the events in it";
                return Err(refused(reason.to_owned()));
            }
        }
        let document = Document {
            format: match entry.receipt.events.is_empty() {
                true => WITHOUT_EVENTS,
                false => FORMAT,
            },
            written_by: self.journal.written_by.clone(),
            receipt: entry.receipt.clone(),
            baseline: entry.baseline.clone(),
        };
        let contents = serde_json::to_vec_pretty(&document).map_err(io::Error::from);
        contents
            .and_then(|contents| replace(&path, &contents))
            .map_err(|error| self.journal.at(&path, error))?;
        if self.journal.read(&path)? == *entry {
            Ok(())
        } else {
            Err(StoreError::Invalid {
                path,
                reason: "it does not read back as written".to_owned(),
            })
        }
    }
}
