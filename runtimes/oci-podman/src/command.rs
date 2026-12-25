use std::{
    ffi::OsStr,
    io::ErrorKind,
    os::unix::process::CommandExt,
    process::{Command, Stdio},
};

use scud_core::EnvironmentError;
use scud_runtime::Finished;
use serde::de::DeserializeOwned;

use crate::{Podman, Result};

pub struct Reply {
    text: String,
    code: Option<i32>,
    messages: String,
}

impl Podman {
    /// Podman with a short list of variables. A neutral one does not see `containers.conf`.
    pub(crate) fn command(&self, is_neutral: bool) -> Command {
        let mut command = Command::new(&self.program);
        command.env_clear();
        if is_neutral {
            command.env("CONTAINERS_CONF", "/dev/null");
        }
        command
            // Podman reads the current directory and fails when it may not.
            .current_dir("/")
            .env("LC_ALL", "C")
            .env(
                "PATH",
                "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin",
            )
            .envs(self.environment.iter().map(|(name, value)| (name, value)));
        command
    }

    pub(crate) fn podman<S: AsRef<OsStr>>(
        &self,
        arguments: impl IntoIterator<Item = S>,
    ) -> Result<Reply> {
        let arguments: Vec<S> = arguments.into_iter().collect();
        // The user's `containers.conf` may say how images are downloaded, such as through a proxy.
        // It has no say about containers.
        let is_neutral = arguments
            .first()
            .is_none_or(|first| first.as_ref() != "pull");
        reply(self.command(is_neutral).args(arguments))
    }

    /// The same in a process group of its own, which no key on the terminal interrupts.
    pub(crate) fn podman_apart<S: AsRef<OsStr>>(
        &self,
        arguments: impl IntoIterator<Item = S>,
    ) -> Result<Reply> {
        reply(self.command(true).args(arguments).process_group(0))
    }
}

fn reply(command: &mut Command) -> Result<Reply> {
    let output = command
        .stdin(Stdio::null())
        .output()
        .map_err(|error| not_started(&error))?;
    let messages = String::from_utf8_lossy(&output.stderr);
    Ok(Reply {
        text: String::from_utf8_lossy(&output.stdout).into_owned(),
        code: output.status.code(),
        messages: messages.into_owned(),
    })
}

pub fn not_started(error: &std::io::Error) -> EnvironmentError {
    EnvironmentError::Runtime(match error.kind() {
        ErrorKind::NotFound => "Podman is not installed".to_owned(),
        kind => format!("Podman cannot be started: {kind}"),
    })
}

impl Reply {
    /// Warnings come first. The last line says why it failed.
    fn failure(&self) -> EnvironmentError {
        let last = self.messages.lines().rfind(|line| !line.trim().is_empty());
        let reason = last.map_or("it gave no reason", |line| {
            line.trim_start_matches("Error: ")
        });
        EnvironmentError::Runtime(reason.to_owned())
    }

    /// The end of a program inside a container. Podman uses three codes when it could not start
    /// one.
    pub fn finished(self) -> Result<Finished> {
        match self.code {
            Some(code) if !(125..=127).contains(&code) => Ok(Finished {
                code,
                stdout: self.text,
                stderr: self.messages,
            }),
            _ => Err(self.failure()),
        }
    }

    pub fn success(self) -> Result<String> {
        match self.code {
            Some(0) => Ok(self.text),
            _ => Err(self.failure()),
        }
    }

    /// The answer of `podman ... exists`. Any other exit code than 0 and 1 is no answer.
    pub fn yes_or_no(self) -> Result<bool> {
        match self.code {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            _ => Err(self.failure()),
        }
    }
}

pub fn json<T: DeserializeOwned>(text: &str) -> Result<T> {
    serde_json::from_str(text).map_err(|error| {
        EnvironmentError::Runtime(format!("its answer is not understood: {error}"))
    })
}
