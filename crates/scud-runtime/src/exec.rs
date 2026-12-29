//! Starts a program in a root, for a person or a script.

use std::{
    collections::BTreeMap,
    fs, io,
    os::unix::{fs::MetadataExt, process::ExitStatusExt},
    path::PathBuf,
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

use crate::{
    Display, Environments, Program, Result, Runtime, Session, Streams, display::Window,
    random_digits,
};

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

/// The first word is looked up in the root as the runtime does it, before anything is started.
/// The others are the directory that it starts in and which one that has to be, if there is one.
const FIND: &str = r#"if test -n "$2"; then
    cd "$2" 2> /dev/null && test "$(stat --format %d:%i .)" = "$3" || exit 3
fi
case $1 in
    */*) test -f "$1" && test -x "$1" && exit ;;
    ?*)
        IFS=:
        for directory in $PATH; do
            test -f "$directory/$1" && test -x "$directory/$1" && exit
        done
        ;;
esac
exit 1"#;
const REPLACED: i32 = 3;

/// A program that a user wants to run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    /// The program and its arguments, exactly as given.
    pub arguments: Vec<String>,
    pub streams: Streams,
    /// The name of the caller's terminal type.
    pub terminal_type: Option<String>,
    /// The caller's directory, without symbolic links. The program starts there if the
    /// environment has it, and otherwise in `/home`. It never gets access to it by this.
    pub directory: Option<PathBuf>,
    /// The screen for the program's windows. Without it there is none. As long as the program
    /// runs, every other one in the same root can use it too.
    pub display: Option<Display>,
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
        let view = self.registry.read()?.current(target)?;
        let mut shares = view.environment.root().shares.iter();
        let own = job.directory.as_deref().and_then(|own| {
            let inside = shares.find_map(|share| share.inside(own))?;
            Some((own, inside))
        });
        let (directory, identity) = match &own {
            // A root keeps the directory that it was started with, whatever has its name now.
            Some((own, inside)) => {
                let now = fs::metadata(own).map_err(failed)?;
                (inside.as_str(), format!("{}:{}", now.dev(), now.ino()))
            }
            None => ("", String::new()),
        };
        // It starts in a directory that every root has, because the runtime refuses any other.
        let find = Program {
            directory: HOME,
            ..Program::new(["/usr/bin/sh", "-c", FIND, "sh", name, directory, &identity])
        };
        match (self.runtime.execute(root, &find)?.code, &own) {
            (0, _) => {}
            (REPLACED, Some((own, _))) => {
                let own = own.display().to_string();
                return Err(EnvironmentError::DirectoryReplaced(own));
            }
            _ => return Err(EnvironmentError::CommandNotFound(name.to_owned())),
        }
        let id = random_digits()?;
        let mut variables = vec![("HOME", HOME), (JOB, id.as_str())];
        if let Some(kind) = &job.terminal_type {
            variables.push(("TERM", kind));
        }
        let window = job.display.as_ref();
        let window = window.map(|display| Window::open(display, self.runtime.sockets(root)?));
        let window = window.transpose()?;
        if let Some(window) = &window {
            variables.push(("DISPLAY", &window.name));
        }
        let program = Program {
            arguments: job.arguments.iter().map(String::as_str).collect(),
            directory: own.as_ref().map_or(HOME, |(_, inside)| inside),
            variables,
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
                    processes.signal(Signal::from_named_raw(signal)) != Some(0) || has_ended()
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
                processes.signal(Signal::from_named_raw(signal));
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
    ///
    /// Nobody in the root is asked. A program there could have replaced the ones that would answer.
    fn look(&mut self) -> Option<usize> {
        let found = self.runtime.find(self.root, &self.mark).ok()?;
        let seen: Vec<_> = found
            .into_iter()
            .filter_map(|(id, has_mark)| Process::read(id, has_mark))
            .collect();
        self.known = members(&seen, &self.known);
        Some(self.known.len())
    }

    /// How many there were to get the signal. `None` when that is not known.
    fn signal(&mut self, signal: Option<Signal>) -> Option<usize> {
        let count = self.look()?;
        for (&id, &started) in &self.known {
            let Some(pid) = i32::try_from(id).ok().and_then(Pid::from_raw) else {
                continue;
            };
            let Ok(process) = pidfd_open(pid, PidfdFlags::empty()) else {
                continue;
            };
            // From here on the number cannot get another owner. One that is gone needs no signal.
            let is_same = Process::read(id, true).is_some_and(|now| now.started == started);
            if let Some(signal) = signal.filter(|_| is_same) {
                let _ = pidfd_send_signal(&process, signal);
            }
        }
        Some(count)
    }

    /// Waits until all of them are gone, and insists after a while. Returns whether they are.
    fn end(&mut self) -> bool {
        for stronger in [Signal::TERM, Signal::KILL] {
            if within(GRACE, || self.look() == Some(0)) {
                return true;
            }
            self.signal(Some(stronger));
        }
        within(LAST, || self.look() == Some(0))
    }
}

/// What the kernel of the machine says about one process.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Process {
    id: u32,
    parent: u32,
    started: u64,
    has_mark: bool,
}

impl Process {
    /// `None` for one that is gone, or that ended and that nobody may ever wait for.
    fn read(id: u32, has_mark: bool) -> Option<Self> {
        Self::parse(id, has_mark, &fs::read(format!("/proc/{id}/stat")).ok()?)
    }

    fn parse(id: u32, has_mark: bool, stat: &[u8]) -> Option<Self> {
        // Only the numbers behind the name of the program are read, because a name can hold
        // anything.
        let end = stat.iter().rposition(|&byte| byte == b')')?;
        let numbers: Vec<_> = str::from_utf8(&stat[end + 1..])
            .ok()?
            .split_whitespace()
            .collect();
        let is_gone = *numbers.first()? == "Z";
        let process = Self {
            id,
            parent: numbers.get(1)?.parse().ok()?,
            started: numbers.get(19)?.parse().ok()?,
            has_mark,
        };
        (!is_gone).then_some(process)
    }
}

/// The processes that have the mark, were known, or were started by one of the others, with the
/// time when each started.
fn members(seen: &[Process], known: &BTreeMap<u32, u64>) -> BTreeMap<u32, u64> {
    let mut found = BTreeMap::new();
    loop {
        let before = found.len();
        for process in seen {
            let is_known = known.get(&process.id) == Some(&process.started);
            if process.has_mark || is_known || found.contains_key(&process.parent) {
                found.insert(process.id, process.started);
            }
        }
        if found.len() == before {
            return found;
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
        let ids = |seen: &[(u32, u32, u64, bool)], known: &BTreeMap<u32, u64>| {
            let seen: Vec<_> = seen
                .iter()
                .map(|&(id, parent, started, has_mark)| Process {
                    id,
                    parent,
                    started,
                    has_mark,
                })
                .collect();
            members(&seen, known)
        };
        // 7 has the mark, 8 comes from it and 9 from that one. 1 and 5 belong to somebody else.
        let known = ids(
            &[
                (1, 0, 10, false),
                (5, 0, 20, false),
                (9, 8, 40, false),
                (7, 0, 30, true),
                (8, 7, 31, false),
            ],
            &BTreeMap::new(),
        );
        assert_eq!(known, BTreeMap::from([(7, 30), (8, 31), (9, 40)]));
        // 7 ended, so nothing leads to the others any more, and 9 is another process by now.
        let left = ids(
            &[(1, 0, 10, false), (8, 1, 31, false), (9, 1, 50, false)],
            &known,
        );
        assert_eq!(left, BTreeMap::from([(8, 31)]));
    }

    #[test]
    fn the_name_of_a_program_says_nothing_about_its_process() {
        let numbers = "7 1 1 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 4711 0";
        let read = |text: String| Process::parse(9, false, text.as_bytes());
        let found = read(format!("9 (a) Z 1 (b) S {numbers}")).unwrap();
        assert_eq!((found.parent, found.started), (7, 4711));
        assert_eq!(read(format!("9 (a) Z {numbers}")), None);
        assert_eq!(read("9 (a) S 7".to_owned()), None);
        let own = Process::read(std::process::id(), false).unwrap();
        assert_eq!(own.parent, std::os::unix::process::parent_id());
    }
}
