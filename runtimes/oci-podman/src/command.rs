use std::{
    ffi::OsStr,
    io::ErrorKind,
    process::{Command, Stdio},
};

use scud_core::EnvironmentError;
use serde::de::DeserializeOwned;

use crate::{Podman, Result};

pub struct Reply {
    text: String,
    code: Option<i32>,
    message: String,
}

impl Podman {
    pub(crate) fn podman<S: AsRef<OsStr>>(
        &self,
        arguments: impl IntoIterator<Item = S>,
    ) -> Result<Reply> {
        let arguments: Vec<S> = arguments.into_iter().collect();
        let mut command = Command::new(&self.program);
        command.env_clear();
        // The user's `containers.conf` may say how images are downloaded, such as through a proxy.
        // It has no say about containers.
        if arguments
            .first()
            .is_none_or(|first| first.as_ref() != "pull")
        {
            command.env("CONTAINERS_CONF", "/dev/null");
        }
        let output = command
            // Podman reads the current directory and fails when it may not.
            .current_dir("/")
            .env("LC_ALL", "C")
            .env(
                "PATH",
                "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin",
            )
            .envs(self.environment.iter().map(|(name, value)| (name, value)))
            .args(arguments)
            .stdin(Stdio::null())
            .output()
            .map_err(|error| {
                EnvironmentError::Runtime(match error.kind() {
                    ErrorKind::NotFound => "Podman is not installed".to_owned(),
                    kind => format!("Podman cannot be started: {kind}"),
                })
            })?;
        let messages = String::from_utf8_lossy(&output.stderr);
        // Warnings come first. The last line says why it failed.
        let last = messages.lines().rfind(|line| !line.trim().is_empty());
        Ok(Reply {
            text: String::from_utf8_lossy(&output.stdout).into_owned(),
            code: output.status.code(),
            message: last
                .map_or("it gave no reason", |line| {
                    line.trim_start_matches("Error: ")
                })
                .to_owned(),
        })
    }
}

impl Reply {
    pub fn success(self) -> Result<String> {
        match self.code {
            Some(0) => Ok(self.text),
            _ => Err(EnvironmentError::Runtime(self.message)),
        }
    }

    /// The answer of `podman ... exists`. Any other exit code than 0 and 1 is no answer.
    pub fn yes_or_no(self) -> Result<bool> {
        match self.code {
            Some(0) => Ok(true),
            Some(1) => Ok(false),
            _ => Err(EnvironmentError::Runtime(self.message)),
        }
    }
}

pub fn json<T: DeserializeOwned>(text: &str) -> Result<T> {
    serde_json::from_str(text).map_err(|error| {
        EnvironmentError::Runtime(format!("its answer is not understood: {error}"))
    })
}
