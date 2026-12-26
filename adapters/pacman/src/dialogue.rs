//! Holds a conversation with pacman, the way a person at a terminal would.
//!
//! pacman takes its lock, prepares a transaction, prints exactly what it selected and asks
//! whether to go on. That question is the one moment at which its answer is final and nothing has
//! changed. No structured output exists for it: `--print` leaves out conflicts.
//!
//! pacman writes to a file rather than to a pipe, so that it can finish what it has started even
//! if Scud is killed.

use std::{
    fs::{self, File},
    io::{ErrorKind, Read, Write},
    os::unix::process::ExitStatusExt,
    path::Path,
    process::{Command, Stdio},
    thread,
    time::Duration,
};

use rustix::{
    fs::{FallocateFlags, fallocate},
    io::Errno,
};
use scud_core::BackendFailure;

use crate::command::{Progress, read_failure, unknown};

/// The room for what pacman prints. Scud keeps it free from the start: without its question, pacman
/// and Scud would wait for each other on a full disk.
const ROOM: u64 = 1 << 20;

pub enum Reply {
    Yes,
    No,
    /// Hangs up. pacman takes no for an answer to every later question.
    Stop,
    /// Agrees and hangs up, so that later questions still get no.
    LastYes,
}

pub struct Transcript {
    pub text: String,
    code: Option<i32>,
    signal: Option<i32>,
}

/// One package that pacman listed before it asked.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Listed {
    pub name: String,
    pub version: String,
    pub removal: bool,
}

/// How the system calls a full disk, in the locale that every program gets.
const NO_SPACE: &str = "No space left on device";

/// Runs `command` and lets `answer` reply to each question. It gets everything that pacman
/// printed so far and the question itself.
pub fn hold(
    command: &mut Command,
    directory: &Path,
    mut answer: impl FnMut(&str, &str) -> Reply,
) -> Result<Transcript, BackendFailure> {
    let failed = |error: std::io::Error| read_failure(error.kind());
    let path = directory.join("transcript");
    let output = File::create(&path).map_err(failed)?;
    match fallocate(&output, FallocateFlags::KEEP_SIZE, 0, ROOM) {
        // Not every file system can do that.
        Ok(()) | Err(Errno::OPNOTSUPP | Errno::NOSYS) => {}
        Err(error) => return Err(failed(error.into())),
    }
    let mut transcript = File::open(&path).map_err(failed)?;
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(output.try_clone().map_err(failed)?)
        .stderr(output)
        .spawn()
        .map_err(failed)?;
    let mut input = child.stdin.take();
    let mut printed = Vec::new();
    let mut answered = 0;
    let status = loop {
        // In this order, so that nothing printed before the end is missed.
        let ended = child.try_wait().map_err(failed)?;
        transcript.read_to_end(&mut printed).map_err(failed)?;
        if let Some(status) = ended {
            break status;
        }
        let text = String::from_utf8_lossy(&printed);
        if printed.len() > answered
            && input.is_some()
            && let Some(question) = open_question(&text)
        {
            answered = printed.len();
            let (reply, hang_up) = match answer(&text, question) {
                Reply::Yes => ("y\n", false),
                Reply::No => ("n\n", false),
                Reply::Stop => ("", true),
                Reply::LastYes => ("y\n", true),
            };
            if let Some(input) = &mut input {
                match input.write_all(reply.as_bytes()) {
                    // It ended on its own. The transcript says why.
                    Err(error) if error.kind() == ErrorKind::BrokenPipe => {}
                    written => written.map_err(failed)?,
                }
            }
            if hang_up {
                input = None;
            }
        }
        thread::sleep(Duration::from_millis(10));
    };
    let _ = fs::remove_file(&path);
    Ok(Transcript {
        text: String::from_utf8_lossy(&printed).into_owned(),
        code: status.code(),
        signal: status.signal(),
    })
}

/// The question that pacman waits on. It is always the last thing printed and has no line end.
fn open_question(text: &str) -> Option<&str> {
    let line = text.rsplit('\n').next()?;
    let waits = line.starts_with(":: ")
        && (line.ends_with("? [Y/n] ") || line.ends_with("? [y/N] "))
        || line == "Do you want to delete it? [Y/n] "
        || line.starts_with("Enter a number (default=") && line.contains("): ");
    waits.then_some(line)
}

impl Transcript {
    pub fn succeeded(&self) -> bool {
        self.code == Some(0)
    }

    /// Whether pacman itself came to an end, well or not.
    pub fn has_ended(&self) -> bool {
        self.signal.is_none()
    }

    /// Whether a file did not come. pacman does not say in one place which one.
    pub fn lacks_files(&self) -> bool {
        self.text.contains("(failed to retrieve some files)")
    }

    pub fn has_nothing_to_do(&self) -> bool {
        self.succeeded()
            && self
                .text
                .lines()
                .any(|line| line == " there is nothing to do")
    }

    /// pacman's own warnings and errors, the files that are in its way, and what a script says
    /// about a full disk.
    pub fn messages(&self) -> Vec<String> {
        let own = ["error: ", "warning: "];
        self.text
            .lines()
            .filter(|line| {
                own.iter().any(|start| line.starts_with(start))
                    || line.ends_with(" exists in filesystem")
                    || line.contains(NO_SPACE)
            })
            .map(str::to_owned)
            .collect()
    }

    /// Why a transaction could not be prepared, one sentence each. Empty for any other failure.
    pub fn unprepared(&self) -> Vec<&str> {
        let mut lines = self
            .text
            .lines()
            .skip_while(|line| !line.starts_with("error: failed to prepare transaction ("));
        lines.next();
        lines.map_while(|line| line.strip_prefix(":: ")).collect()
    }

    /// The errors since the first `agreed` bytes. pacman reports success even if a script or hook
    /// failed or could not be started, so any error that it prints after the yes counts.
    pub fn failed_steps(&self, agreed: usize) -> Vec<String> {
        let since = self.text.get(agreed..).unwrap_or(&self.text);
        since
            .lines()
            .filter(|line| line.starts_with("error: "))
            .map(str::to_owned)
            .collect()
    }

    /// The configuration files of `warning: /etc/foo installed as /etc/foo.pacnew`.
    pub fn new_configuration(&self) -> Vec<String> {
        self.text
            .lines()
            .filter_map(|line| line.strip_prefix("warning: "))
            .filter_map(|line| {
                let (_, file) = line
                    .split_once(" installed as ")
                    .or_else(|| line.split_once(" saved as "))?;
                [".pacnew", ".pacsave", ".pacorig"]
                    .iter()
                    .any(|end| file.ends_with(end))
                    .then(|| file.to_owned())
            })
            .collect()
    }

    /// Whether pacman ended because another program holds its lock. A script of a package that
    /// calls pacman prints the same line, so this means nothing once a transaction has started.
    pub fn found_the_lock_held(&self) -> bool {
        self.text.lines().any(|line| {
            line == "error: failed to init transaction (unable to lock database)"
                || line == "error: failed to synchronize all databases (unable to lock database)"
        })
    }

    /// Translates an ended conversation that did not reach its goal. It never says that nothing
    /// was changed.
    pub fn failure(&self, progress: Progress) -> BackendFailure {
        let says = |text: &str| self.text.contains(text);
        for message in self.messages() {
            progress(&format!("pacman: {message}"));
        }
        if says("(invalid or corrupted database")
            || says("invalid or corrupted package")
            || says(" is invalid or corrupted")
        {
            BackendFailure::VerificationFailed
        } else if says("(not enough free disk space)")
            || says("Failure writing output to destination")
            || says(NO_SPACE)
        {
            BackendFailure::NoSpace
        } else if says("(conflicting files)") {
            unknown("conflicting-files")
        } else if self.signal.is_some() {
            unknown("pacman-interrupted")
        } else {
            unknown("pacman-error")
        }
    }
}

/// The packages of the line `Packages (2) libfoo-1.0-1  bar-2-1 [removal]`. `None` when pacman
/// has not listed any, or not as many as it says.
pub fn listed(text: &str) -> Option<Vec<Listed>> {
    let line = text
        .lines()
        .rev()
        .find(|line| line.starts_with("Packages ("))?;
    let (count, names) = line.strip_prefix("Packages (")?.split_once(") ")?;
    let packages = names
        .split("  ")
        .map(|item| {
            let (item, removal) = match item.strip_suffix(" [removal]") {
                Some(item) => (item, true),
                None => (item, false),
            };
            let (name, version) = split_version(item)?;
            Some(Listed {
                name: name.to_owned(),
                version: version.to_owned(),
                removal,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    (count.parse() == Ok(packages.len())).then_some(packages)
}

/// Splits `foo-bar-1.0-1` before its version and release, which hold no `-` themselves.
fn split_version(item: &str) -> Option<(&str, &str)> {
    let (rest, _) = item.rsplit_once('-')?;
    let (name, _) = rest.rsplit_once('-')?;
    let version = &item[name.len() + 1..];
    let plain = |text: &str| !text.is_empty() && !text.contains(char::is_whitespace);
    (plain(name) && plain(version)).then_some((name, version))
}

/// The two packages of `:: new-1-1 and old-1-1 are in conflict. Remove old? [y/N] `: the one that
/// is being installed, with its version, and the name of the one that would go.
pub fn conflict(question: &str) -> Option<(&str, &str)> {
    let (new, rest) = question.strip_prefix(":: ")?.split_once(" and ")?;
    let (reason, removed) = rest.rsplit_once(". Remove ")?;
    let removed = removed.strip_suffix("? [y/N] ")?;
    reason
        .contains(" are in conflict")
        .then_some((new, removed))
}

/// The two packages of `:: Replace old with extra/new? [Y/n] `, the new one first.
pub fn replacement(question: &str) -> Option<(&str, &str)> {
    let names = question.strip_prefix(":: Replace ")?;
    let (gone, new) = names.strip_suffix("? [Y/n] ")?.split_once(" with ")?;
    Some((new.split_once('/')?.1, gone))
}

/// The dependencies that several packages provide, as pacman asked about them.
pub fn provider_choices(text: &str) -> Vec<&str> {
    text.lines()
        .filter_map(|line| line.strip_prefix(":: There are "))
        .filter(|line| line.contains(" providers available for "))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_listing_has_to_be_complete() {
        let package = |name: &str, version: &str, removal| Listed {
            name: name.into(),
            version: version.into(),
            removal,
        };
        assert_eq!(
            listed("\nPackages (3) gcc-libs-1:15-2  old-1-1 [removal]  jq-1.8.1-1\n\nTotal"),
            Some(vec![
                package("gcc-libs", "1:15-2", false),
                package("old", "1-1", true),
                package("jq", "1.8.1-1", false),
            ])
        );
        for text in [
            "",
            "Packages (2) jq-1.8.1-1\n",
            "Packages (1) jq\n",
            "Packages (1) jq-1-1 [entfernen]\n",
            "Package (1)  Old Version  New Version\n",
            "Packages (x) jq-1-1\n",
        ] {
            assert_eq!(listed(text), None, "{text:?}");
        }
    }

    #[test]
    fn only_an_unanswered_question_at_the_end_counts() {
        let proceed = ":: Proceed with installation? [Y/n] ";
        assert_eq!(open_question(&format!("text\n{proceed}")), Some(proceed));
        for text in [
            "",
            "text",
            ":: Proceed with installation? [Y/n] y\n",
            "    :: Proceed with installation? [Y/n] ",
            ":: jq optionally requires this? ",
        ] {
            assert_eq!(open_question(text), None, "{text:?}");
        }
    }

    #[test]
    fn a_conflict_names_both_packages() {
        for question in [
            ":: new-1-1 and old-1-1 are in conflict. Remove old? [y/N] ",
            ":: new-1-1 and old-1-1 are in conflict (virtual). Remove old? [y/N] ",
        ] {
            assert_eq!(conflict(question), Some(("new-1-1", "old")));
        }
        assert_eq!(conflict(":: Import PGP key X? [Y/n] "), None);
        let question = ":: Replace old with extra/new? [Y/n] ";
        assert_eq!(replacement(question), Some(("new", "old")));
    }
}
