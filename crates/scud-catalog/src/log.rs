//! What happened to one source: every decision about it and every attempt to fetch it.
//!
//! Lines are only ever added, so an earlier approval or validation stays readable after a key or
//! mirror has changed. What counts now follows from reading them in order.

use std::{
    collections::BTreeMap,
    fs::{self, DirBuilder, File},
    io::{self, ErrorKind, Seek, SeekFrom, Write},
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
};

use scud_core::{Attempt, Digest, Snapshot, SourceApproval, SourcePolicy, Timestamp};
use serde::{Deserialize, Serialize};

pub const FILE: &str = "log.jsonl";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(
    tag = "event",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum Event {
    Approved(SourceApproval),
    Disabled {
        actor_uid: u32,
        at: Timestamp,
    },
    Enabled {
        actor_uid: u32,
        at: Timestamp,
    },
    /// A complete set of metadata passed every check and is in use from now on.
    Fetched {
        at: Timestamp,
        snapshot: Snapshot,
    },
    Failed(Attempt),
}

/// What counts now.
#[derive(Default)]
pub struct State {
    /// The last approval of any policy. It counts only while the policy is still that one.
    pub approval: Option<SourceApproval>,
    pub disabled: bool,
    pub fetched: Option<(Timestamp, Snapshot)>,
    pub last_attempt: Option<Attempt>,
    /// Every policy that was ever approved, by its revision.
    policies: BTreeMap<Digest, SourcePolicy>,
    /// The policy and the publication of every set that was ever in use.
    published: Vec<(Digest, Timestamp)>,
}

impl State {
    /// When the newest metadata was published that Scud ever took from the authority that is
    /// approved now. Another suite or key says nothing about it.
    pub fn newest(&self) -> Option<&Timestamp> {
        let policy = &self.approval.as_ref()?.policy;
        let same = |revision| {
            let earlier = self.policies.get(revision);
            earlier.is_some_and(|earlier| earlier.same_authority(policy))
        };
        let published = self.published.iter();
        published
            .filter(|(revision, _)| same(revision))
            .map(|(_, at)| at)
            .max()
    }
}

/// The directory of one source. It exists once there is something to record.
pub struct SourceLog {
    pub directory: PathBuf,
}

/// Keeps every other process from changing the source, or from reading it half changed.
pub struct Lock(#[expect(dead_code, reason = "closing it releases the lock")] File);

impl SourceLog {
    /// Waits for whoever changes the source right now. `None` when nothing is recorded yet.
    pub fn read_lock(&self) -> io::Result<Option<Lock>> {
        match File::open(self.directory.join("lock")) {
            Ok(file) => {
                file.lock_shared()?;
                Ok(Some(Lock(file)))
            }
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub fn write_lock(&self) -> io::Result<Lock> {
        let file = self.create("lock")?;
        file.lock()?;
        Ok(Lock(file))
    }

    /// Fetching takes long, so it has a lock of its own that no reader waits for. `None` when
    /// another process has it.
    pub fn fetch_lock(&self) -> io::Result<Option<Lock>> {
        let file = self.create("fetching")?;
        Ok(file.try_lock().is_ok().then_some(Lock(file)))
    }

    fn create(&self, name: &str) -> io::Result<File> {
        let mut builder = DirBuilder::new();
        builder
            .recursive(true)
            .mode(0o700)
            .create(&self.directory)?;
        File::create(self.directory.join(name))
    }

    /// The caller holds a lock.
    pub fn state(&self) -> io::Result<State> {
        let mut state = State::default();
        for event in self.events()? {
            match event {
                Event::Approved(approval) => {
                    let policy = &approval.policy;
                    state.policies.insert(policy.revision(), policy.clone());
                    state.approval = Some(approval);
                    state.disabled = false;
                }
                Event::Disabled { .. } => state.disabled = true,
                Event::Enabled { .. } => state.disabled = false,
                Event::Fetched { at, snapshot } => {
                    state.last_attempt = Some(Attempt {
                        at: at.clone(),
                        failure: None,
                    });
                    let published = snapshot.published_at.clone();
                    let policy = snapshot.policy_revision.clone();
                    state.published.push((policy, published));
                    state.fetched = Some((at, snapshot));
                }
                Event::Failed(attempt) => state.last_attempt = Some(attempt),
            }
        }
        Ok(state)
    }

    fn events(&self) -> io::Result<Vec<Event>> {
        let text = match fs::read_to_string(self.path()) {
            Ok(text) => text,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        complete(&text)
            .lines()
            .map(|line| {
                serde_json::from_str(line).map_err(|error| {
                    let path = self.path();
                    io::Error::new(
                        ErrorKind::InvalidData,
                        format!(
                            "{} has a line that this version cannot read: {error}",
                            path.display()
                        ),
                    )
                })
            })
            .collect()
    }

    /// The caller holds the write lock.
    pub fn add(&self, event: &Event) -> io::Result<()> {
        let mut file = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(self.path())?;
        let written = fs::read_to_string(self.path())?;
        // A line without its end was cut off by a crash, so nothing followed from it.
        let end = complete(&written).len() as u64;
        file.set_len(end)?;
        file.seek(SeekFrom::Start(end))?;
        let mut line = serde_json::to_vec(event)?;
        line.push(b'\n');
        file.write_all(&line)?;
        file.sync_all()
    }

    pub fn path(&self) -> PathBuf {
        self.directory.join(FILE)
    }

    pub fn snapshot(&self, snapshot: &Snapshot) -> PathBuf {
        // The same metadata under another policy was checked again, and is another set.
        let name = |digest: &Digest| digest.as_str()[..16].to_owned();
        self.directory.join(format!(
            "set-{}-{}",
            name(&snapshot.revision),
            name(&snapshot.policy_revision)
        ))
    }

    /// Removes every set but the one in `keep`, and what an interrupted fetch left.
    pub fn clean(&self, keep: &Path) -> io::Result<()> {
        for entry in fs::read_dir(&self.directory)?.flatten() {
            let name = entry.file_name();
            if name.to_string_lossy().starts_with("set-") && entry.path() != keep {
                fs::remove_dir_all(entry.path())?;
            }
        }
        Ok(())
    }
}

fn complete(text: &str) -> &str {
    &text[..text.rfind('\n').map_or(0, |at| at + 1)]
}
