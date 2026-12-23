//! Starts a program in a root, for a person or a script.

use std::{
    io,
    os::unix::process::ExitStatusExt,
    thread,
    time::{Duration, Instant},
};

use scud_core::{EnvironmentError, TargetIdentity};
use signal_hook::{
    consts::{SIGHUP, SIGINT, SIGTERM},
    iterator::Signals,
};

use crate::{Environments, Program, Result, Runtime, Session, Streams, random_digits};

/// Marks every process of one job. A program's children inherit it, so an interruption finds all
/// of them and nothing else.
const JOB: &str = "SCUD_JOB";

/// The volume, so that what a program keeps for the user outlives the root.
const HOME: &str = "/home";

/// How long an interrupted job may take to end, before it gets a stronger signal.
const GRACE: Duration = Duration::from_secs(5);

/// Sends a signal to every process of a job and prints how many there are. `0` only counts.
const SIGNAL: &str = r#"count=0
for process in /proc/[0-9]*; do
    if tr '\0' '\n' < "$process/environ" 2> /dev/null | grep -Fqx "$1"; then
        kill -s "$2" "${process#/proc/}" 2> /dev/null && count=$((count + 1))
    fi
done
echo $count"#;

/// The first word is looked up in the root as the runtime does it, before anything is started.
const FIND: &str = r#"case $1 in
    */*) test -f "$1" && test -x "$1" && exit ;;
    ?*)
        IFS=:
        for directory in $PATH; do
            test -f "$directory/$1" && test -x "$directory/$1" && exit
        done
        ;;
esac
exit 1"#;

/// A program that a user wants to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    /// The program and its arguments, exactly as given.
    pub arguments: Vec<String>,
    pub streams: Streams,
    /// The name of the caller's terminal type.
    pub terminal_type: Option<String>,
}

impl Environments<'_> {
    /// Runs a job in the current root of an environment and returns its exit code. If this process
    /// is interrupted, the job gets the same signal and is gone when this returns.
    pub fn exec(&self, target: &TargetIdentity, job: &Job) -> Result<u8> {
        // From here on a signal does not end this process, so the root is not left running.
        let mut signals = Signals::new([SIGHUP, SIGINT, SIGTERM]).map_err(failed)?;
        let session = Session::open(self.registry, self.runtime, target)?;
        let root = session.root();
        let name = job.arguments.first().map_or("", String::as_str);
        let find = Program {
            directory: HOME,
            ..Program::new(["/usr/bin/sh", "-c", FIND, "sh", name])
        };
        if self.runtime.execute(root, &find)?.code != 0 {
            return Err(EnvironmentError::CommandNotFound(name.to_owned()));
        }
        let id = random_digits()?;
        let mut variables = vec![("HOME", HOME), (JOB, id.as_str())];
        if let Some(kind) = &job.terminal_type {
            variables.push(("TERM", kind));
        }
        let program = Program {
            arguments: job.arguments.iter().map(String::as_str).collect(),
            directory: HOME,
            variables,
        };
        let processes = Processes {
            runtime: self.runtime,
            root,
            mark: format!("{JOB}={id}"),
        };
        if let Some(signal) = signals.pending().next() {
            return Ok(interrupted_by(signal));
        }
        let mut child = self.runtime.attach(root, &program, job.streams)?;
        let handle = signals.handle();
        let (status, forwarded) = thread::scope(|scope| {
            let forwarder = scope.spawn(|| {
                let signal = signals.forever().next()?;
                // The program may only be about to start.
                let sent = Instant::now();
                while processes.signal(&signal.to_string()) == Some(0)
                    && !handle.is_closed()
                    && sent.elapsed() < GRACE
                {
                    thread::sleep(Duration::from_millis(100));
                }
                // The runtime's client may go on until the program does, so this cannot wait for
                // it. More signals than the first one change nothing.
                processes.end();
                Some(signal)
            });
            let status = child.wait();
            handle.close();
            (status, forwarder.join().unwrap_or_default())
        });
        let status = status.map_err(failed)?;
        // The terminal sends an interruption to the runtime's client too. It ends then, and the
        // program inside does not.
        if let Some(signal) = status.signal().filter(|_| forwarded.is_none()) {
            processes.signal(&signal.to_string());
            processes.end();
        }
        Ok(match (status.code(), status.signal()) {
            (Some(code), _) => u8::try_from(code).unwrap_or(u8::MAX),
            (None, signal) => interrupted_by(signal.unwrap_or_default()),
        })
    }
}

/// The exit code that shells use for a program that a signal ended.
fn interrupted_by(signal: i32) -> u8 {
    128 + u8::try_from(signal).unwrap_or_default()
}

/// The processes of one job, wherever its program put them.
struct Processes<'a> {
    runtime: &'a dyn Runtime,
    root: &'a str,
    mark: String,
}

impl Processes<'_> {
    /// How many got the signal. `None` when that is not known.
    fn signal(&self, signal: &str) -> Option<u32> {
        let program = Program::new(["/usr/bin/sh", "-c", SIGNAL, "sh", &self.mark, signal]);
        let finished = self.runtime.execute(self.root, &program).ok()?;
        finished.stdout.trim().parse().ok()
    }

    /// Waits until all of them are gone, and insists after a while.
    fn end(&self) {
        for stronger in ["TERM", "KILL"] {
            let started = Instant::now();
            while started.elapsed() < GRACE {
                if self.signal("0") == Some(0) {
                    return;
                }
                thread::sleep(Duration::from_millis(100));
            }
            self.signal(stronger);
        }
    }
}

fn failed(error: io::Error) -> EnvironmentError {
    EnvironmentError::Runtime(error.to_string())
}
