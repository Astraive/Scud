//! Runs pacman's own programs and reads their replies.
//!
//! Every program runs with an emptied environment in the locale C.UTF-8, where pacman prints the
//! untranslated text of its source code. In plain C it could not unpack a file whose name is not
//! ASCII. What a reply must look like is checked: anything else is
//! an error, never a shorter result.

use std::{
    collections::BTreeMap,
    ffi::OsStr,
    io::ErrorKind,
    path::PathBuf,
    process::{Command, Stdio},
};

use scud_core::{BackendFailure, StateCode};

pub struct Programs {
    pub directory: PathBuf,
    pub config: PathBuf,
}

pub struct Reply {
    pub text: String,
    code: Option<i32>,
    errors: Vec<String>,
}

/// Takes pacman's own messages. They are for people and never part of a result.
pub type Progress<'p> = &'p mut dyn FnMut(&str);

pub fn unknown(state: &str) -> BackendFailure {
    BackendFailure::Unknown(StateCode::new(state))
}

pub fn read_failure(kind: ErrorKind) -> BackendFailure {
    match kind {
        ErrorKind::PermissionDenied => BackendFailure::PermissionDenied,
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => BackendFailure::NoSpace,
        _ => BackendFailure::Unavailable,
    }
}

impl Programs {
    pub fn is_installed(&self) -> bool {
        self.directory.join("pacman").exists()
    }

    /// A pacman query. The caller passes only options that read.
    pub fn pacman<S: AsRef<OsStr>>(
        &self,
        arguments: impl IntoIterator<Item = S>,
    ) -> Result<Reply, BackendFailure> {
        let mut command = self.command("pacman");
        command.arg("--config").arg(&self.config);
        reply(command.args(["--color", "never"]).args(arguments))
    }

    /// One answer of `pacman-conf`, which resolves includes and defaults.
    pub fn configuration(
        &self,
        question: &[&str],
        progress: Progress,
    ) -> Result<String, BackendFailure> {
        let mut command = self.command("pacman-conf");
        reply(command.arg("--config").arg(&self.config).args(question))?.complete(progress)
    }

    /// The first line of `pacman --version` that names one, such as `7.1.0`.
    pub fn version(&self) -> Result<String, BackendFailure> {
        let text = reply(self.command("pacman").arg("--version"))?.complete(&mut |_| {})?;
        text.split_once("Pacman v")
            .and_then(|(_, rest)| rest.split_whitespace().next())
            .map(str::to_owned)
            .ok_or_else(|| unknown("malformed-pacman-version"))
    }

    /// Compares two versions with pacman's own comparator.
    pub fn compare_versions(
        &self,
        left: &str,
        right: &str,
    ) -> Result<std::cmp::Ordering, BackendFailure> {
        let text = reply(self.command("vercmp").args([left, right]))?.complete(&mut |_| {})?;
        match text.trim_end().parse::<i32>() {
            Ok(order) => Ok(order.cmp(&0)),
            Err(_) => Err(unknown("malformed-vercmp-reply")),
        }
    }

    /// One of pacman's programs, in the environment that all of them get.
    pub fn command(&self, program: &str) -> Command {
        let mut command = Command::new(self.directory.join(program));
        command
            .env_clear()
            .env("LC_ALL", "C.UTF-8")
            .env("PATH", "/usr/bin")
            .stdin(Stdio::null());
        command
    }
}

fn reply(command: &mut Command) -> Result<Reply, BackendFailure> {
    let output = command
        .output()
        .map_err(|error| read_failure(error.kind()))?;
    let messages = String::from_utf8_lossy(&output.stderr);
    Ok(Reply {
        text: String::from_utf8_lossy(&output.stdout).into_owned(),
        code: output.status.code(),
        errors: messages
            .lines()
            .filter(|line| line.starts_with("error: "))
            .map(str::to_owned)
            .collect(),
    })
}

impl Reply {
    /// Leaves out messages about something that the reply itself shows as unknown.
    pub fn ignoring(mut self, message: &str) -> Self {
        self.errors.retain(|error| !error.starts_with(message));
        self
    }

    /// The rest of each error that starts like this. pacman answers for each name of a question.
    pub fn errors(&self, start: &str) -> Vec<&str> {
        let errors = self.errors.iter();
        errors
            .filter_map(|error| error.strip_prefix(start))
            .collect()
    }

    /// The text of a query that has to succeed. pacman can print an error and still exit with
    /// zero, so both are checked.
    pub fn complete(self, progress: Progress) -> Result<String, BackendFailure> {
        if self.code == Some(0) && self.errors.is_empty() {
            return Ok(self.text);
        }
        for error in &self.errors {
            progress(&format!("pacman: {error}"));
        }
        Err(unknown("pacman-error"))
    }

    /// The text of a search. pacman ends a search without a match with 1 and no message.
    pub fn matches(self, progress: Progress) -> Result<String, BackendFailure> {
        if self.code == Some(1) && self.text.is_empty() && self.errors.is_empty() {
            Ok(self.text)
        } else {
            self.complete(progress)
        }
    }
}

/// One package as `pacman -Si` or `pacman -Qi` prints it: `Label : value` lines.
pub struct Record<'t> {
    fields: BTreeMap<&'t str, &'t str>,
    /// The whole record, as pacman printed it.
    pub text: &'t str,
}

impl<'t> Record<'t> {
    /// Records are separated by an empty line. An indented line continues a list that no caller
    /// reads.
    pub fn parse_all(text: &'t str) -> Result<Vec<Self>, BackendFailure> {
        text.split("\n\n")
            .filter(|block| !block.trim().is_empty())
            .map(|block| {
                let mut fields = BTreeMap::new();
                for line in block.lines().filter(|line| !line.starts_with(' ')) {
                    let (label, value) = line.split_once(" : ").ok_or_else(malformed)?;
                    if fields.insert(label.trim_end(), value).is_some() {
                        return Err(malformed());
                    }
                }
                Ok(Self {
                    fields,
                    text: block.trim_end(),
                })
            })
            .collect()
    }

    /// A field that every package has.
    pub fn required(&self, label: &str) -> Result<&'t str, BackendFailure> {
        self.known(label)
            .filter(|value| !value.contains(char::is_whitespace))
            .ok_or_else(malformed)
    }

    /// `None` when pacman prints that it has no value.
    pub fn known(&self, label: &str) -> Option<&'t str> {
        self.fields
            .get(label)
            .copied()
            .filter(|value| !value.is_empty() && *value != "None")
    }

    /// pacman prints a missing size as zero, so zero is not a known size.
    pub fn size(&self, label: &str) -> Option<String> {
        self.known(label)
            .filter(|value| *value != "0.00 B")
            .map(str::to_owned)
    }
}

pub fn malformed() -> BackendFailure {
    unknown("malformed-package-record")
}
