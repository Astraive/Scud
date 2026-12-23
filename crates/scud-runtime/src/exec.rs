//! Starts a program in a root, for a person or a script.

use std::{
    collections::BTreeMap,
    io,
    os::unix::process::ExitStatusExt,
    thread,
    time::{Duration, Instant},
};

use rustix::{
    process::{Pid, PidfdFlags, Signal, pidfd_open, pidfd_send_signal},
    termios::{self, OptionalActions},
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

/// How long the kernel may need to take away what got `SIGKILL`.
const LAST: Duration = Duration::from_secs(1);

const PAUSE: Duration = Duration::from_millis(100);

/// Prints the ID, the parent's ID and the starting time of every process, and `1` if it has the
/// mark. Only the numbers behind the name of the program are read, because a name can hold
/// anything.
const LOOK: &str = r#"for process in /proc/[0-9]*; do
    stat=$(cat "$process/stat" 2> /dev/null) || continue
    mark=0
    tr '\0' '\n' < "$process/environ" 2> /dev/null | grep -Fqx "$1" && mark=1
    # Nobody may ever wait for one that ended.
    (set -f; set -- ${stat##*) }; test "$1" != Z && echo "${process#/proc/} $2 ${20} $mark")
done"#;

/// Sends a signal to processes. One that is gone by now needs none.
const SIGNAL: &str = r#"signal=$1; shift; kill -s "$signal" "$@" 2> /dev/null; true"#;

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

/// How a job ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ended {
    pub code: u8,
    /// An interrupted job can leave processes behind that Scud cannot find or end. They keep the
    /// root running.
    pub left_behind: bool,
}

impl Environments<'_> {
    /// Runs a job in the current root of an environment. If this process is interrupted, the job
    /// gets the same signal, and this returns after a limited time, whatever the job does.
    pub fn exec(&self, target: &TargetIdentity, job: &Job) -> Result<Ended> {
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
            sees_all: false,
        };
        let mut processes = Processes {
            runtime: self.runtime,
            root,
            mark: format!("{JOB}={id}"),
            known: BTreeMap::new(),
        };
        if let Some(signal) = signals.pending().next() {
            return Ok(Ended {
                code: interrupted_by(signal),
                left_behind: false,
            });
        }
        let settings = match job.streams {
            Streams::Terminal => termios::tcgetattr(io::stdin()).ok(),
            Streams::Output | Streams::InputAndOutput => None,
        };
        let mut child = self.runtime.attach(root, &program, job.streams)?;
        // It names this one process, also when its number has a new owner.
        let client = pidfd_open(Pid::from_child(&child), PidfdFlags::empty());
        let handle = signals.handle();
        let (status, forwarded) = thread::scope(|scope| {
            let forwarder = scope.spawn(|| {
                let signal = signals.forever().next()?;
                let has_ended = || handle.is_closed();
                // The program may only be about to start.
                within(GRACE, || {
                    processes.signal(&signal.to_string()) != Some(0) || has_ended()
                });
                // More signals than the first one change nothing.
                let mut left_behind = !processes.end();
                // The runtime's client goes on as long as the program, also if nobody found that.
                if !within(GRACE, has_ended) {
                    left_behind = true;
                    if let Ok(client) = &client {
                        let _ = pidfd_send_signal(client, Signal::KILL);
                    }
                }
                Some((signal, left_behind))
            });
            let status = child.wait();
            handle.close();
            (status, forwarder.join().unwrap_or_default())
        });
        let status = status.map_err(failed)?;
        // A client that is killed leaves the terminal as the program had it.
        if let Some(settings) = settings.filter(|_| status.signal().is_some()) {
            let _ = termios::tcsetattr(io::stdin(), OptionalActions::Now, &settings);
        }
        Ok(match (status.code(), status.signal(), forwarded) {
            (Some(code), _, _) => Ended {
                code: u8::try_from(code).unwrap_or(u8::MAX),
                left_behind: forwarded.is_some_and(|(_, left_behind)| left_behind),
            },
            (None, _, Some((signal, left_behind))) => Ended {
                code: interrupted_by(signal),
                left_behind,
            },
            // The terminal sends an interruption to the runtime's client too. It ends then, and
            // the program inside does not.
            (None, signal, None) => {
                let signal = signal.unwrap_or_default();
                processes.signal(&signal.to_string());
                Ended {
                    code: interrupted_by(signal),
                    left_behind: !processes.end(),
                }
            }
        })
    }
}

/// The exit code that shells use for a program that a signal ended.
fn interrupted_by(signal: i32) -> u8 {
    128 + u8::try_from(signal).unwrap_or_default()
}

/// Asks until the answer is yes, or the time is over.
fn within(time: Duration, mut is_so: impl FnMut() -> bool) -> bool {
    let started = Instant::now();
    loop {
        if is_so() {
            return true;
        }
        if started.elapsed() >= time {
            return false;
        }
        thread::sleep(PAUSE);
    }
}

/// The processes of one job, wherever its program put them.
struct Processes<'a> {
    runtime: &'a dyn Runtime,
    root: &'a str,
    mark: String,
    /// Those that were there at the last look, with the time when each started. A process that
    /// lost both its mark and its parent is still one of them.
    known: BTreeMap<u32, u64>,
}

impl Processes<'_> {
    /// How many there are. `None` when that is not known.
    fn look(&mut self) -> Option<usize> {
        // Without more rights, the kernel hides the variables of another user's processes.
        let look = Program {
            sees_all: true,
            ..Program::new(["/usr/bin/sh", "-c", LOOK, "sh", &self.mark])
        };
        let finished = self.runtime.execute(self.root, &look).ok()?;
        self.known = members(&finished.stdout, &self.known)?;
        Some(self.known.len())
    }

    /// How many there were to get the signal. `None` when that is not known.
    fn signal(&mut self, signal: &str) -> Option<usize> {
        let count = self.look()?;
        if count > 0 {
            let numbers: Vec<_> = self.known.keys().map(ToString::to_string).collect();
            let fixed = ["/usr/bin/sh", "-c", SIGNAL, "sh", signal];
            let words = fixed.into_iter().chain(numbers.iter().map(String::as_str));
            self.runtime.execute(self.root, &Program::new(words)).ok()?;
        }
        Some(count)
    }

    /// Waits until all of them are gone, and insists after a while. Returns whether they are.
    fn end(&mut self) -> bool {
        for stronger in ["TERM", "KILL"] {
            if within(GRACE, || self.look() == Some(0)) {
                return true;
            }
            self.signal(stronger);
        }
        within(LAST, || self.look() == Some(0))
    }
}

/// The processes that have the mark, were known, or were started by one of the others.
fn members(seen: &str, known: &BTreeMap<u32, u64>) -> Option<BTreeMap<u32, u64>> {
    let mut others = Vec::new();
    let mut found = BTreeMap::new();
    for line in seen.lines() {
        let mut words = line.split(' ');
        let id = words.next()?.parse().ok()?;
        let parent: u32 = words.next()?.parse().ok()?;
        let started: u64 = words.next()?.parse().ok()?;
        if words.next()? == "1" || known.get(&id) == Some(&started) {
            found.insert(id, started);
        } else {
            others.push((id, parent, started));
        }
    }
    loop {
        let before = found.len();
        for (id, parent, started) in &others {
            if found.contains_key(parent) {
                found.insert(*id, *started);
            }
        }
        if found.len() == before {
            return Some(found);
        }
    }
}

fn failed(error: io::Error) -> EnvironmentError {
    EnvironmentError::Runtime(error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_job_keeps_the_processes_that_hide_from_it() {
        let ids = |seen: &str, known: &BTreeMap<u32, u64>| -> Vec<u32> {
            members(seen, known).unwrap().into_keys().collect()
        };
        // 7 has the mark, 8 comes from it and 9 from that one. 1 and 5 belong to somebody else.
        let seen = "1 0 10 0\n5 0 20 0\n9 8 40 0\n7 0 30 1\n8 7 31 0\n";
        assert_eq!(ids(seen, &BTreeMap::new()), [7, 8, 9]);
        // 7 ended, so nothing leads to the others any more, and 9 is another process by now.
        let known = members(seen, &BTreeMap::new()).unwrap();
        assert_eq!(ids("1 0 10 0\n8 1 31 0\n9 1 50 0\n", &known), [8]);
        assert_eq!(members("7 0 1", &known), None);
    }
}
