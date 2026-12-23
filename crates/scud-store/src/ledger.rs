use std::{
    fs::{self, DirBuilder, File},
    io::{self, ErrorKind},
    marker::PhantomData,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{StoreError, store::replace};

const FORMAT: u32 = 1;

/// One list in one JSON file, which is only ever replaced as a whole. The requests for packages
/// are one, and the exports another.
pub struct Ledger<T> {
    path: PathBuf,
    written_by: String,
    holds: PhantomData<T>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Document<T> {
    format: u32,
    written_by: String,
    records: Vec<T>,
}

impl<T: Clone + PartialEq + Serialize + DeserializeOwned> Ledger<T> {
    /// Creates nothing. `written_by` names the Scud version and revision in what it writes.
    pub fn new(path: impl Into<PathBuf>, written_by: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            written_by: written_by.into(),
            holds: PhantomData,
        }
    }

    /// Everything in the list. Without a file it is empty.
    pub fn read(&self) -> Result<Vec<T>, StoreError> {
        let contents = match fs::read(&self.path) {
            Ok(contents) => contents,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(self.at(error)),
        };
        #[derive(Deserialize)]
        struct Version {
            format: u32,
        }
        let invalid = |error: serde_json::Error| StoreError::Invalid {
            path: self.path.clone(),
            reason: error.to_string(),
        };
        let Version { format } = serde_json::from_slice(&contents).map_err(invalid)?;
        if format > FORMAT {
            return Err(StoreError::NewerFormat {
                path: self.path.clone(),
                found: format,
                known: FORMAT,
            });
        }
        let document: Document<T> = serde_json::from_slice(&contents).map_err(invalid)?;
        Ok(document.records)
    }

    /// Changes the list while no other process can. If `change` fails, nothing is written.
    pub fn edit<R, E: From<StoreError>>(
        &self,
        change: impl FnOnce(&mut Vec<T>) -> Result<R, E>,
    ) -> Result<R, E> {
        let directory = self.path.parent().unwrap_or(Path::new("/"));
        let mut builder = DirBuilder::new();
        builder.recursive(true).mode(0o755);
        let locked = builder.create(directory).and_then(|()| {
            let lock = File::create(self.path.with_extension("lock"))?;
            lock.lock()?;
            Ok(lock)
        });
        // It is held until this returns.
        let _lock = locked.map_err(|error| self.at(error))?;
        let mut records = self.read()?;
        let before = records.clone();
        let result = change(&mut records)?;
        if records != before {
            let document = Document {
                format: FORMAT,
                written_by: self.written_by.clone(),
                records,
            };
            serde_json::to_vec_pretty(&document)
                .map_err(io::Error::from)
                .and_then(|contents| replace(&self.path, &contents))
                .map_err(|error| self.at(error))?;
        }
        Ok(result)
    }

    fn at(&self, error: io::Error) -> StoreError {
        StoreError::Io {
            path: self.path.clone(),
            error,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::thread;

    use super::*;

    #[test]
    fn a_change_is_complete_or_it_never_was() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("data/list.json");
        let ledger = || Ledger::<u32>::new(&path, "test");
        assert_eq!(ledger().read().unwrap(), Vec::<u32>::new());
        assert!(!path.exists(), "reading creates nothing");
        // Each of them sees what the others did.
        thread::scope(|scope| {
            for number in 0..20 {
                scope.spawn(move || {
                    let add = |list: &mut Vec<u32>| {
                        list.push(number);
                        Ok::<_, StoreError>(())
                    };
                    ledger().edit(add).unwrap();
                });
            }
        });
        let mut found = ledger().read().unwrap();
        found.sort_unstable();
        assert_eq!(found, (0..20).collect::<Vec<_>>());
        let failed = ledger().edit(|list| {
            list.clear();
            Err::<(), _>(StoreError::Busy)
        });
        assert!(failed.is_err());
        assert_eq!(ledger().read().unwrap().len(), 20);
        let text = fs::read_to_string(&path).unwrap();
        fs::write(&path, text.replace("\"format\": 1", "\"format\": 2")).unwrap();
        assert!(matches!(
            ledger().read(),
            Err(StoreError::NewerFormat { found: 2, .. })
        ));
    }
}
