//! Fetches package lists for Scud alone, and hands exactly those to pacman for an update.
//!
//! pacman's own lists belong to the installed packages: a newer list without the update would make
//! every later installation a partial upgrade. So looking for updates never touches them. They
//! change only inside the one pacman run that also updates the packages.

use std::{
    fs::{self, Permissions},
    io,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    time::SystemTime,
};

use scud_core::{BackendFailure, Blocker, BlockerCode, PackageIndex};

use crate::{
    PacmanBackend,
    change::{blocker, failed, forward_proxies},
    command::{Programs, Progress, unknown},
    dialogue::{self, Reply},
};

/// The link to the lists of the last complete fetch, and the start of the directory names.
const CURRENT: &str = "native";

impl PacmanBackend {
    /// The directory with the lists of the last complete fetch.
    pub(crate) fn fetched_lists(&self) -> PathBuf {
        self.lists.join(CURRENT).join("sync")
    }

    /// `checkupdates` from Arch's `pacman-contrib` does the same: a refresh with a database
    /// directory of its own. pacman checks the lists under its own policy.
    pub(crate) fn fetch_lists(
        &self,
        progress: Progress,
    ) -> Result<Vec<PackageIndex>, BackendFailure> {
        self.database(progress)?;
        fs::create_dir_all(&self.lists).map_err(failed)?;
        let directory = tempfile::Builder::new()
            .prefix(&format!("{CURRENT}-"))
            .tempdir_in(&self.lists)
            .map_err(failed)?;
        // pacman downloads as a user of its own, and everybody may plan an update, whatever the
        // umask of the administrator is.
        let own = [
            self.lists.parent(),
            Some(&self.lists),
            Some(directory.path()),
        ];
        for path in own.into_iter().flatten() {
            fs::set_permissions(path, Permissions::from_mode(0o755)).map_err(failed)?;
        }
        let mut command = self.programs.command("pacman");
        command.arg("--config").arg(&self.programs.config);
        command.arg("--dbpath").arg(directory.path());
        command.arg("--logfile").arg(directory.path().join("log"));
        command.args(["--color", "never", "-Sy"]);
        forward_proxies(&mut command);
        let transcript = dialogue::hold(&mut command, directory.path(), |_, _| Reply::Stop)?;
        if !transcript.succeeded() {
            return Err(match transcript.failure(progress) {
                known @ (BackendFailure::VerificationFailed | BackendFailure::NoSpace) => known,
                // The lists that were there before are still in use.
                _ => BackendFailure::Unavailable,
            });
        }
        let indexes = self.described(&directory.path().join("sync"), progress)?;

        // One link names the whole set, so nobody ever sees a new list beside an old one.
        let new = self.lists.join(format!("{CURRENT}.new"));
        let _ = fs::remove_file(&new);
        let name = directory.path().file_name().expect("it was just named");
        symlink(name, &new).map_err(failed)?;
        fs::rename(&new, self.lists.join(CURRENT)).map_err(failed)?;
        let kept = directory.keep();
        for entry in fs::read_dir(&self.lists).map_err(failed)?.flatten() {
            let old = entry.file_name().to_string_lossy().starts_with("native-");
            if old && entry.path() != kept {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
        Ok(indexes)
    }

    /// When the list of each repository in a directory was published.
    pub(crate) fn described(
        &self,
        lists: &Path,
        progress: Progress,
    ) -> Result<Vec<PackageIndex>, BackendFailure> {
        let names = self.programs.configuration(&["--repo-list"], progress)?;
        let described = names.lines().map(|name| {
            Ok(PackageIndex {
                source_id: self.source.clone(),
                repository: name.to_owned(),
                published_at: published(lists, name)?.map(Into::into),
            })
        });
        described.collect()
    }

    /// Why the fetched lists cannot be the basis of an update. An update never goes back to an
    /// older list than the one that the installed packages came from.
    pub(crate) fn unusable_lists(
        &self,
        native: &Path,
        progress: Progress,
    ) -> Result<Option<Blocker>, BackendFailure> {
        let names = self.programs.configuration(&["--repo-list"], progress)?;
        let mut reasons = Vec::new();
        for name in names.lines() {
            let usage = self
                .programs
                .configuration(&["--repo", name, "Usage"], progress)?;
            if !usage.lines().any(|use_| matches!(use_, "All" | "Sync")) {
                return Ok(Some(blocker(
                    BlockerCode::PackageLists,
                    format!(
                        "pacman never fetches the package list of {name}, because its `Usage` in \
                         pacman's configuration has no `Sync`. An update needs the lists of all \
                         repositories. Add `Sync`, or take the repository out, then run \
                         `scud sources refresh`"
                    ),
                )));
            }
            match (
                published(&self.fetched_lists(), name)?,
                published(native, name)?,
            ) {
                (None, _) => reasons.push(format!("there is no fetched package list of {name}")),
                (Some(fetched), Some(native)) if native > fetched => reasons.push(format!(
                    "pacman's own package list of {name} is newer than the fetched one"
                )),
                _ => {}
            }
        }
        Ok((!reasons.is_empty()).then(|| {
            blocker(
                BlockerCode::PackageLists,
                format!(
                    "{}. Run `scud sources refresh`, then ask for a new plan",
                    reasons.join(" and ")
                ),
            )
        }))
    }

    /// Writes pacman's effective configuration to `path`, with the fetched lists as the first
    /// server of each repository. pacman then takes over exactly these lists, by itself and under
    /// its own lock, whatever the mirrors have by now. The packages are in its cache already.
    pub(crate) fn configure_fetched_lists(
        &self,
        path: &Path,
        progress: Progress,
    ) -> Result<(), BackendFailure> {
        let lists = self.fetched_lists().canonicalize().map_err(failed)?;
        let server = format!("Server = file://{}", lists.display());
        let plain = self.programs.configuration(&[], progress)?;
        let is_repository = |line: &&str| line.starts_with('[') && *line != "[options]";
        let mut lines = Vec::new();
        for line in plain.lines() {
            lines.push(line);
            if is_repository(&line) {
                lines.push(&server);
            }
        }
        fs::write(path, lines.join("\n") + "\n").map_err(failed)?;
        // What pacman-conf prints has to mean the same when it is read again, apart from the server.
        let copy = Programs {
            directory: self.programs.directory.clone(),
            config: path.to_owned(),
        };
        let text = copy.configuration(&[], progress)?;
        let (added, others): (Vec<_>, Vec<_>) = text.lines().partition(|line| *line == server);
        let expected: Vec<_> = plain.lines().collect();
        // pacman 7.1 prints its default directories with a slash at the end and drops it when it
        // reads them.
        let same =
            |before: &str, after: &str| before.trim_end_matches('/') == after.trim_end_matches('/');
        let equal = others.len() == expected.len()
            && expected
                .iter()
                .zip(&others)
                .all(|(before, after)| same(before, after));
        if equal && added.len() == plain.lines().filter(is_repository).count() {
            return Ok(());
        }
        let differs = |(before, after): &(&&str, &&str)| !same(before, after);
        if let Some((before, after)) = expected.iter().zip(&others).find(differs) {
            progress(&format!(
                "pacman-conf reads its own answer `{before}` as `{after}`"
            ));
        }
        Err(unknown("ambiguous-configuration"))
    }
}

/// When a repository published the list, which is the date that pacman gives the file. `None`
/// when there is no list.
fn published(lists: &Path, repository: &str) -> Result<Option<SystemTime>, BackendFailure> {
    match fs::metadata(lists.join(format!("{repository}.db"))).and_then(|list| list.modified()) {
        Ok(time) => Ok(Some(time)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(failed(error)),
    }
}
