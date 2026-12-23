//! Runs `curl` and GnuPG. Every Arch system has both, because pacman needs them.

use std::{
    ffi::OsStr,
    fs, io,
    path::Path,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use scud_core::{SourceFailure, SourceProblem};

use crate::{failure, local};

const PROXIES: [&str; 5] = [
    "http_proxy",
    "https_proxy",
    "HTTPS_PROXY",
    "no_proxy",
    "NO_PROXY",
];

/// The largest file that Scud reads. Ubuntu's `universe` has less than 20 MB.
const LARGEST: u64 = 512 << 20;

/// The programs of one directory, and the end of the time for one source.
pub struct Tools<'a> {
    pub directory: &'a Path,
    pub deadline: Instant,
}

impl Tools<'_> {
    pub fn left(&self) -> Duration {
        self.deadline.saturating_duration_since(Instant::now())
    }

    /// The same programs with less time.
    pub fn until(&self, deadline: Instant) -> Self {
        Self {
            directory: self.directory,
            deadline,
        }
    }

    /// Fetches one file. What it is worth is decided by its digest or signature alone.
    pub fn download(&self, address: &str, to: &Path) -> Result<(), SourceFailure> {
        let left = self.left();
        let mut command = self.command("curl");
        command.args(["--disable", "--fail", "--silent", "--location"]);
        command.args(["--proto", "=http,https,file"]);
        command.args(["--proto-redir", "=http,https"]);
        command
            .arg("--max-time")
            .arg(format!("{:.3}", left.as_secs_f64()));
        command.arg("--max-filesize").arg(LARGEST.to_string());
        command.arg("--output").arg(to).arg("--").arg(address);
        for name in PROXIES {
            if let Some(value) = std::env::var_os(name) {
                command.env(name, value);
            }
        }
        // curl ends with 28 when its own limit is over.
        match self.finish(command)?.code() {
            Some(0) => Ok(()),
            Some(28) => Err(timeout()),
            code => Err(failure(
                SourceProblem::Unreachable,
                format!(
                    "{address} could not be fetched (curl ended with {})",
                    code.map_or_else(|| "a signal".to_owned(), |code| code.to_string())
                ),
            )),
        }
    }

    /// Checks a signature with the keys in `keyring` and nothing else. `signed` holds its
    /// signature, or has it in the file `apart`.
    pub fn verify(
        &self,
        signed: &Path,
        apart: Option<&Path>,
        keyring: &Path,
    ) -> Result<Signed, SourceFailure> {
        let status = signed.with_extension("status");
        let inside = signed.with_extension("text");
        let mut command = self.command("gpgv");
        command
            .arg("--homedir")
            .arg(signed.parent().unwrap_or(signed));
        command.args(["--status-fd", "1", "--keyring"]).arg(keyring);
        let text = match apart {
            Some(signature) => {
                command.arg(signature).arg(signed);
                signed
            }
            None => {
                command.arg("--output").arg(&inside).arg(signed);
                &inside
            }
        };
        command.stdout(fs::File::create(&status).map_err(local)?);
        self.finish(command)?;
        // The exit code also counts a second signature by a key that this keyring does not have.
        let report = fs::read_to_string(&status).map_err(local)?;
        let report: Vec<Vec<_>> = report
            .lines()
            .filter_map(|line| line.strip_prefix("[GNUPG:] "))
            .map(|line| line.split(' ').collect())
            .collect();
        let bad = ["BADSIG", "EXPKEYSIG", "REVKEYSIG", "EXPSIG"];
        let refused = report.iter().any(|words| bad.contains(&words[0]));
        // `VALIDSIG` names the signing key and, at its end, the primary key.
        let signers: Vec<_> = report
            .iter()
            .filter(|words| words[0] == "VALIDSIG" && words.len() > 10)
            .map(|words| words[10].to_owned())
            .collect();
        if refused || signers.is_empty() || !text.exists() {
            let states: Vec<_> = report.iter().map(|words| words[0]).collect();
            return Err(failure(
                SourceProblem::Signature,
                format!(
                    "the metadata is not signed as the source's keyring asks for; gpgv reports {}",
                    if states.is_empty() {
                        "nothing".to_owned()
                    } else {
                        states.join(", ")
                    }
                ),
            ));
        }
        Ok(Signed {
            text: fs::read_to_string(text).map_err(local)?,
            signers,
        })
    }

    /// The fingerprints of the primary keys in a keyring, so that a person can compare them.
    pub fn fingerprints(&self, keyring: &Path) -> Result<Vec<String>, SourceFailure> {
        let home = tempfile::tempdir().map_err(local)?;
        let listing = home.path().join("listing");
        let mut command = self.command("gpg");
        command.arg("--homedir").arg(home.path());
        command.args(["--batch", "--no-options", "--with-colons", "--show-keys"]);
        command.arg("--").arg(keyring);
        command.stdout(fs::File::create(&listing).map_err(local)?);
        self.finish(command)?;
        let text = fs::read_to_string(&listing).map_err(local)?;
        let mut primary = false;
        let mut found = Vec::new();
        for line in text.lines() {
            let fields: Vec<_> = line.split(':').collect();
            match fields[0] {
                "pub" => primary = true,
                "fpr" if primary && fields.len() > 9 => {
                    found.push(fields[9].to_owned());
                    primary = false;
                }
                _ => {}
            }
        }
        if found.is_empty() {
            return Err(failure(
                SourceProblem::Signature,
                format!("{} holds no public key", keyring.display()),
            ));
        }
        Ok(found)
    }

    fn command(&self, program: impl AsRef<OsStr>) -> Command {
        let mut command = Command::new(self.directory.join(program.as_ref()));
        command
            .env_clear()
            .env("LC_ALL", "C.UTF-8")
            .env("PATH", "/usr/bin")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        command
    }

    /// Waits for a program, and not longer than the source's time.
    fn finish(&self, mut command: Command) -> Result<std::process::ExitStatus, SourceFailure> {
        let mut child = command.spawn().map_err(|error| {
            let program = command.get_program().display().to_string();
            local(io::Error::new(error.kind(), format!("{program}: {error}")))
        })?;
        loop {
            if let Some(status) = child.try_wait().map_err(local)? {
                return Ok(status);
            }
            if Instant::now() >= self.deadline {
                let _ = child.kill();
                let _ = child.wait();
                return Err(timeout());
            }
            thread::sleep(Duration::from_millis(5));
        }
    }
}

/// A text and the fingerprints of the keys that signed it.
pub struct Signed {
    pub text: String,
    pub signers: Vec<String>,
}

fn timeout() -> SourceFailure {
    failure(
        SourceProblem::Timeout,
        "the source did not answer in its time".to_owned(),
    )
}
