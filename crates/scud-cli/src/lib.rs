//! The command line in front of [`scud_core`].
//!
//! It is a library so that every binary, and every test, runs the same code with its own set of
//! backends. Results go to standard output; progress and human error messages go to standard
//! error.

use std::{
    cell::OnceCell,
    env,
    ffi::OsString,
    io::{self, IsTerminal, Write},
    path::{Path, PathBuf},
    process::ExitCode,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, SystemTime},
};

use clap::{Parser, Subcommand, ValueEnum, error::ErrorKind};
use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    io::Errno,
    termios::{QueueSelector, tcflush, tcgetwinsize},
};
use scud_adapter_apt::AptBackend;
use scud_adapter_dnf::DnfBackend;
use scud_core::{
    Backend, Cause, ChangeRequest, Diagnostic, Domain, EffectiveSettings, Envelope,
    EnvironmentError, Error, Inventory, Layer, LayerSettings, Observation, Operation, Owner,
    PackageSelector, Payload, Requester, RequesterError, Retry, Router, Scope, SelectorError,
    Severity, Status, Timestamp,
};
use scud_runtime::{ApprovedImages, Ended, Runtime};
use scud_store::{EnvironmentRegistry, InventoryStore, StoreError, reconcile};
use signal_hook::{
    consts::{SIGHUP, SIGINT, SIGTERM},
    flag,
};

use catalog::SearchFilters;
use change::ChangeOptions;

mod catalog;
mod change;
mod doctor;
mod environments;
mod exports;
mod human;
mod inspect;
mod intents;
mod placement;
mod rollback;
mod roots;
mod sources;

pub use environments::Foreign;
pub use scud_exports::Places;

/// One package interface for native and foreign Linux packages.
#[derive(Parser)]
#[command(name = "scud", version = VERSION, after_help = exit_code_help())]
struct Arguments {
    /// Print one JSON result on standard output.
    #[arg(long, global = true)]
    json: bool,
    /// Use this environment, by its name or ID.
    #[arg(long = "env", value_name = "ENVIRONMENT", global = true)]
    environment: Option<String>,
    /// Look for an environment in this scope.
    #[arg(long, global = true)]
    scope: Option<ScopeArgument>,
    /// Read this file instead of the user settings.
    #[arg(long, value_name = "PATH", global = true)]
    settings: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

const VERSION: &str = concat!(
    env!("CARGO_PKG_VERSION"),
    " (revision ",
    env!("SCUD_REVISION"),
    ")"
);

#[derive(Clone, Copy, ValueEnum)]
enum ScopeArgument {
    System,
    User,
}

#[derive(Subcommand)]
enum Command {
    /// Search the sources of one environment and every approved source. It reads what is there
    /// and fetches nothing.
    Search {
        /// `[source:][repository/]name[version]`, such as `jq`, `arch:jq` or `jq>=1.7`.
        package: String,
        #[command(flatten)]
        filters: SearchFilters,
    },
    /// Show everything known about one package.
    Info {
        /// `[source:][repository/]name[version]`. It has to fit exactly one package.
        package: String,
    },
    /// List the installed packages of one environment.
    List,
    /// Create and look after the environments of other distributions.
    #[command(name = "env")]
    Environments {
        #[command(subcommand)]
        command: environments::Command,
    },
    /// Run a program in an environment. Its output, errors and exit code are its own. Scud's own
    /// refusals end with 125, or 127 when the root has no such program.
    Exec(environments::ExecArguments),
    /// Show what installing a package would do, and do it once you agree.
    Install {
        /// `[source:][repository/]name[version]`.
        package: String,
        /// Whoever asks: `manual`, `profile:<name>` or `project:<name>`. The package stays as
        /// long as one of them wants it.
        #[arg(long = "for", value_name = "REQUESTER", default_value = "manual")]
        requester: String,
        /// Also make a command on the host that starts the package's program.
        #[arg(long)]
        export: bool,
        /// The name of that command.
        #[arg(long = "as", value_name = "NAME", requires = "export")]
        name: Option<String>,
        /// Make the environment with this proposal first. An installation that needs one shows it.
        #[arg(long, value_name = "ID", conflicts_with_all = ["dry_run", "plan", "environment"])]
        new_env: Option<String>,
        #[command(flatten)]
        options: ChangeOptions,
    },
    /// Show what removing a package would do, and do it once you agree.
    Remove {
        /// The name of an installed package.
        package: String,
        /// Whoever does not want it any more. A request of anybody else stands in the way.
        #[arg(long = "for", value_name = "REQUESTER", default_value = "manual")]
        requester: String,
        #[command(flatten)]
        options: ChangeOptions,
    },
    /// Show what updating every package would do, and do it once you agree. It uses the package
    /// lists that `scud sources refresh` fetched.
    Update {
        /// Go through all your environments and the host, one after the other. Each has a plan
        /// and a result of its own. `--plan` can be repeated then.
        #[arg(long)]
        all: bool,
        /// Do not take a checkpoint of the environment first. There is no way back then.
        #[arg(long)]
        no_checkpoint: bool,
        #[command(flatten)]
        options: ChangeOptions,
    },
    /// Show what going back to the time before an operation in an environment would mean, and do
    /// it with `--yes`. `/home` stays as it is, and so does the old root.
    Rollback(rollback::RollbackArguments),
    /// Finish what an operation left behind that did not end as planned. The package manager of
    /// the environment plans it, and nothing happens without your consent.
    Repair {
        #[command(flatten)]
        options: ChangeOptions,
    },
    /// Look after the sources of packages.
    Sources {
        #[command(subcommand)]
        command: SourcesCommand,
    },
    /// Explain why an installed package stays.
    Why {
        /// The name of an installed package.
        package: String,
    },
    /// Take one request for a package back. The package stays, and `scud why` says who still
    /// wants it.
    Release {
        /// The name of the package.
        package: String,
        /// Whoever does not want it any more.
        #[arg(long = "for", value_name = "REQUESTER")]
        requester: String,
        /// Only show what would be left.
        #[arg(long)]
        dry_run: bool,
    },
    /// Make a command or a desktop entry on the host that starts a program of an environment.
    Export(exports::ExportArguments),
    /// Show the exports and whether their files and programs are still there.
    Exports(exports::ExportsArguments),
    /// Remove an export. A file that somebody changed stays.
    Unexport {
        /// Its name or ID.
        name: String,
    },
    /// Start the program of an export. The files that `scud export` makes do this.
    Launch {
        /// Its ID or name.
        export: String,
        #[arg(last = true)]
        arguments: Vec<OsString>,
    },
    /// Show the recorded operations.
    History {
        /// Show only this one.
        id: Option<String>,
    },
    /// Show one recorded operation without names, paths and addresses that are about you, so that
    /// you can read it and then decide to pass it on.
    Inspect {
        operation: String,
        /// Also show what the package manager and its scripts printed. Scud replaces what it
        /// knows to be private, but scripts can print anything.
        #[arg(long)]
        messages: bool,
    },
    /// Say what needs attention on the host, in every environment and in Scud's own records, and
    /// which command leads on. It changes nothing and starts nothing.
    Doctor,
    /// Find out how interrupted operations ended. Changes no package.
    Reconcile,
    /// Show the settings in effect and where each one comes from.
    Settings,
}

#[derive(Subcommand)]
enum SourcesCommand {
    /// List every source, whether it may be used and how old its metadata is.
    List,
    /// Fetch current metadata. As root this includes the package lists for `scud update`. The
    /// native lists stay as they are.
    Refresh {
        /// Only this source. Repeat it for several.
        #[arg(long = "source", value_name = "ID")]
        sources: Vec<String>,
    },
    /// Look at a configured source and its keys, and approve exactly that.
    Approve {
        source: String,
        /// Approve the policy with this revision without asking. If it is not the current one any
        /// more, nothing is approved.
        #[arg(long, value_name = "REVISION")]
        policy: Option<String>,
    },
    /// Take no new packages from a source. Installed packages stay as they are.
    Disable {
        source: String,
        /// Only show what it would mean.
        #[arg(long)]
        dry_run: bool,
    },
    /// Use a disabled source again.
    Enable { source: String },
}

fn exit_code_help() -> String {
    let mut help = String::from("Exit codes:");
    for status in Status::PUBLISHED {
        help += &format!(
            "\n  {}  {status:<19} {}",
            status.exit_code(),
            status.meaning()
        );
    }
    help + "\n  Any other code means that the outcome is not known."
}

/// What a frontend provides besides the arguments.
pub struct Context<'a> {
    pub backends: &'a [&'a dyn Backend],
    pub system_settings: &'a Path,
    /// Absent when the user has no configuration directory.
    pub user_settings: Option<PathBuf>,
    /// Where Scud keeps its own records. Absent when the user has no state directory.
    pub state: Option<PathBuf>,
    /// Where Scud keeps the metadata of configured sources, and the decisions about them. Absent
    /// when the user has no data directory.
    pub data: Option<PathBuf>,
    /// Holds the programs that fetch and check metadata.
    pub programs: PathBuf,
    /// The clock.
    pub now: &'a dyn Fn() -> SystemTime,
    /// Where the operations that change the machine are recorded.
    pub operations: PathBuf,
    /// The effective user.
    pub actor_uid: u32,
    /// Shows a plan and returns whether the user agrees. Absent when nobody can answer.
    pub ask: Option<&'a dyn Fn(&str) -> bool>,
    /// The width of the terminal, when standard output is one.
    pub width: Option<usize>,
    /// What holds the environments of other distributions. Absent when nothing does.
    pub foreign: Option<Foreign<'a>>,
    /// Where commands and desktop entries belong. Absent without a home directory.
    pub places: Option<Places>,
    /// Whether the user has interrupted Scud. After the first call, an interruption is only
    /// noticed, and a second one ends the process.
    pub interrupted: &'a dyn Fn() -> bool,
}

/// Runs the process's own command line.
pub fn main(
    backends: &[&dyn Backend],
    system_settings: impl AsRef<Path>,
    operations: impl Into<PathBuf>,
    runtime: Option<&dyn Runtime>,
) -> ExitCode {
    let interactive = io::stdin().is_terminal() && io::stderr().is_terminal();
    let images = ApprovedImages::built_in();
    let uid = rustix::process::geteuid().as_raw();
    let foreign = runtime.and_then(|runtime| {
        let data = xdg("XDG_DATA_HOME", ".local/share")?;
        Some(Foreign {
            runtime,
            images: &images,
            uid,
            user_records: data.join("environments"),
            home: env::var_os("HOME").map(PathBuf::from),
            session: env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from),
            system_records: "/var/lib/scud/environments".into(),
            user_operations: data.join("operations"),
            input_is_terminal: io::stdin().is_terminal(),
            output_is_terminal: io::stdout().is_terminal(),
            terminal_type: env::var("TERM").ok().filter(|name| {
                let plain = |c: char| c.is_ascii_alphanumeric() || "-+._".contains(c);
                !name.is_empty() && name.chars().all(plain)
            }),
            directory: env::current_dir().ok(),
            display: env::var("DISPLAY").ok(),
            displays: "/tmp/.X11-unix".into(),
            display_grants: env::var_os("XAUTHORITY").map(PathBuf::from).or_else(|| {
                let home = PathBuf::from(env::var_os("HOME")?);
                Some(home.join(".Xauthority"))
            }),
        })
    });
    let registry = |foreign: &Foreign| {
        let owner = Owner::User { uid };
        EnvironmentRegistry::new(&foreign.user_records, owner, VERSION)
    };
    let guests = foreign.as_ref().map(|foreign| {
        (
            AptBackend::new(foreign.runtime, registry(foreign)),
            DnfBackend::new(foreign.runtime, registry(foreign)),
        )
    });
    let mut backends = backends.to_vec();
    if let Some((apt, dnf)) = &guests {
        backends.extend([apt as &dyn Backend, dnf]);
    }
    let data = base("XDG_DATA_HOME", ".local/share");
    let records = data.as_ref().map(|data| data.join("scud"));
    let places = exports::places(
        base("HOME", "").as_deref(),
        data.as_deref(),
        base("XDG_CONFIG_HOME", ".config").as_deref(),
        env::var_os("XDG_DATA_DIRS"),
        env::var_os("PATH"),
        records.as_deref(),
    );
    let interruption = Interruption::default();
    let ask = |question: &str| ask(question, &interruption);
    let context = Context {
        backends: &backends,
        system_settings: system_settings.as_ref(),
        user_settings: xdg("XDG_CONFIG_HOME", ".config").map(|path| path.join("settings.toml")),
        state: xdg("XDG_STATE_HOME", ".local/state"),
        data: xdg("XDG_DATA_HOME", ".local/share"),
        programs: "/usr/bin".into(),
        now: &SystemTime::now,
        operations: operations.into(),
        actor_uid: uid,
        ask: interactive.then_some(&ask),
        width: tcgetwinsize(io::stdout())
            .ok()
            .map(|size| size.ws_col.into())
            .filter(|columns| *columns > 0),
        foreign,
        places,
        interrupted: &|| interruption.watch(),
    };
    match run(
        env::args_os(),
        &context,
        &mut io::stdout().lock(),
        &mut io::stderr().lock(),
    ) {
        Ok(end) => end.exit_code().into(),
        // The result could not be delivered, so the caller must not read this as an outcome.
        Err(_) => Status::Unknown.exit_code().into(),
    }
}

/// How a command line ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    Status(Status),
    /// The exit code of a program that Scud was asked to run, or of its refusal to do so.
    Program(u8),
}

impl End {
    fn exit_code(self) -> u8 {
        match self {
            Self::Status(status) => status.exit_code(),
            Self::Program(code) => code,
        }
    }
}

const NOTICED: &[u8] =
    b"\nInterrupted. A change that has begun comes to its end, and no other one \
    starts. Interrupt again to end Scud at once.\n";

/// Signals that ask this process to end, once it watches for them.
#[derive(Default)]
struct Interruption(OnceCell<Arc<Noticed>>);

#[derive(Default)]
struct Noticed {
    signal: Arc<AtomicBool>,
    is_said: AtomicBool,
}

impl Noticed {
    fn look(&self) -> bool {
        let noticed = self.signal.load(Ordering::Relaxed);
        if noticed && !self.is_said.swap(true, Ordering::Relaxed) {
            // Not through the standard library, because the result has its lock.
            let _ = rustix::io::write(io::stderr(), NOTICED);
        }
        noticed
    }
}

impl Interruption {
    fn watch(&self) -> bool {
        let noticed = self.0.get_or_init(|| {
            let noticed = Arc::<Noticed>::default();
            for signal in [SIGHUP, SIGINT, SIGTERM] {
                // In this order the first signal is noticed and the second one ends the process.
                // Without a handler, the first one does.
                let _ = flag::register_conditional_default(signal, noticed.signal.clone())
                    .and_then(|_| flag::register(signal, noticed.signal.clone()));
            }
            // The rest of Scud can be busy for a long time.
            let watcher = noticed.clone();
            thread::spawn(move || {
                while !watcher.look() {
                    thread::sleep(Duration::from_millis(100));
                }
            });
            noticed
        });
        noticed.look()
    }

    /// Whether there is something to read before an interruption. Without a watch, the
    /// interruption itself ends the process.
    fn waits_for_input(&self) -> bool {
        let input = io::stdin();
        while self.0.get().is_some() {
            if self.watch() {
                return false;
            }
            let pause = Timespec {
                tv_sec: 0,
                tv_nsec: 200_000_000,
            };
            match poll(&mut [PollFd::new(&input, PollFlags::IN)], Some(&pause)) {
                Ok(0) | Err(Errno::INTR) => {}
                _ => break,
            }
        }
        true
    }
}

/// Asks on standard error, so that standard output holds only the result.
fn ask(question: &str, interruption: &Interruption) -> bool {
    let mut answer = String::new();
    // Whatever was typed before the plan could be read is no answer to it.
    if tcflush(io::stdin(), QueueSelector::IFlush).is_err() {
        return false;
    }
    let mut stderr = io::stderr().lock();
    let asked = write!(stderr, "{question}").and_then(|()| stderr.flush());
    asked.is_ok()
        && interruption.waits_for_input()
        && io::stdin().read_line(&mut answer).is_ok()
        && matches!(answer.trim().to_lowercase().as_str(), "y" | "yes")
}

/// Scud's directory in one of the XDG base directories. The specification ignores relative paths.
fn xdg(variable: &str, default: &str) -> Option<PathBuf> {
    Some(base(variable, default)?.join("scud"))
}

fn base(variable: &str, default: &str) -> Option<PathBuf> {
    let absolute = |name| {
        env::var_os(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    absolute(variable).or_else(|| Some(absolute("HOME")?.join(default)))
}

/// Runs one command line and writes its result. Fails only when the result cannot be written.
/// Messages on `stderr` are best effort: a closed standard error must not change the outcome.
pub fn run(
    arguments: impl IntoIterator<Item = OsString>,
    context: &Context,
    stdout: &mut dyn Write,
    stderr: &mut dyn Write,
) -> io::Result<End> {
    let arguments: Vec<_> = arguments.into_iter().collect();
    let parsed = match Arguments::try_parse_from(&arguments) {
        Ok(parsed) => parsed,
        Err(error)
            if matches!(
                error.kind(),
                ErrorKind::DisplayHelp | ErrorKind::DisplayVersion
            ) =>
        {
            write!(stdout, "{error}")?;
            stdout.flush()?;
            return Ok(End::Status(Status::Success));
        }
        // Parsing failed, so look for the flag itself to answer in the requested format.
        Err(error) if arguments.iter().any(|argument| argument == "--json") => {
            let text = error.to_string();
            let summary = text.lines().next().unwrap_or_default();
            let cause = Cause::Arguments(summary.trim_start_matches("error: ").to_owned());
            return write_json(&Envelope::failure(&Error::new(cause, None)), stdout)
                .map(End::Status);
        }
        Err(error) => {
            let _ = write!(stderr, "{error}");
            return Ok(End::Status(Status::Rejected));
        }
    };

    if let Some(result) = start(&parsed, context) {
        // Standard output belongs to the program. Scud only writes there if it never started one.
        let error = match result {
            Ok(ended) => {
                if ended.left_behind {
                    let _ = writeln!(
                        stderr,
                        "Not every process of the interrupted program is known to have ended. What \
                         is left goes on in the environment."
                    );
                }
                return Ok(End::Program(ended.code));
            }
            Err(error) => error,
        };
        let is_unknown = |cause: &Cause| {
            matches!(
                cause,
                Cause::Environment(EnvironmentError::CommandNotFound(_))
            )
        };
        let code = if is_unknown(&error.cause) { 127 } else { 125 };
        write_result(&Envelope::failure(&error), &parsed, context, stdout, stderr)?;
        return Ok(End::Program(code));
    }
    let envelope = execute(&parsed, context, &mut |message| {
        let _ = writeln!(stderr, "{}", human::plain(message));
    })
    .unwrap_or_else(|error| Envelope::failure(&error));
    write_result(&envelope, &parsed, context, stdout, stderr).map(End::Status)
}

/// Runs the commands that hand this process's streams to a program of an environment.
fn start(arguments: &Arguments, context: &Context) -> Option<Result<Ended, Error>> {
    let settings = |operation| {
        effective_settings(arguments, context).map_err(|cause| Error::new(cause, Some(operation)))
    };
    match &arguments.command {
        Command::Exec(asked) => Some(
            settings(Operation::Exec)
                .and_then(|settings| environments::exec(asked, &settings, arguments, context)),
        ),
        Command::Environments {
            command: environments::Command::Enter { target },
        } => Some(
            settings(Operation::EnvironmentEnter)
                .and_then(|settings| environments::enter(target, &settings, arguments, context)),
        ),
        Command::Launch {
            export,
            arguments: words,
        } => Some(
            settings(Operation::Launch)
                .and_then(|settings| exports::launch(export, words, &settings, context)),
        ),
        _ => None,
    }
}

fn write_result(
    envelope: &Envelope,
    arguments: &Arguments,
    context: &Context,
    stdout: &mut dyn Write,
    stderr: &mut dyn Write,
) -> io::Result<Status> {
    if arguments.json {
        return write_json(envelope, stdout);
    }
    stdout.write_all(human::render(envelope, context.width).as_bytes())?;
    stdout.flush()?;
    for diagnostic in &envelope.diagnostics {
        let _ = writeln!(stderr, "{}", human::diagnostic(diagnostic));
    }
    Ok(envelope.status)
}

fn write_json(envelope: &Envelope, stdout: &mut dyn Write) -> io::Result<Status> {
    serde_json::to_writer_pretty(&mut *stdout, envelope)?;
    writeln!(stdout)?;
    stdout.flush()?;
    Ok(envelope.status)
}

fn execute(
    arguments: &Arguments,
    context: &Context,
    progress: &mut dyn FnMut(&str),
) -> Result<Envelope, Error> {
    let settings = |operation| {
        effective_settings(arguments, context)
            .and_then(|settings| sources::with_disabled(settings, context))
            .map_err(|cause| Error::new(cause, Some(operation)))
    };
    if let Command::Install { options, .. }
    | Command::Remove { options, .. }
    | Command::Update {
        all: false,
        options,
        ..
    } = &arguments.command
        && options.plans().len() > 1
    {
        let message = "one change has one plan; only `scud update --all` takes several";
        return Err(Error::new(Cause::Arguments(message.to_owned()), None));
    }
    match &arguments.command {
        Command::Search { package, filters } => {
            let operation = Operation::Search;
            let selector = selector(package, operation)?;
            catalog::search(selector, filters, &settings(operation)?, context, progress)
        }
        Command::Info { package } => {
            let operation = Operation::Info;
            let selector = selector(package, operation)?;
            catalog::info(&selector, &settings(operation)?, context, progress)
        }
        Command::List => {
            let operation = Operation::Inventory;
            let settings = settings(operation)?;
            list(&Router::new(context.backends, &settings), context, progress)
        }
        Command::Environments { command } => {
            let operation = command.operation();
            environments::run(command, &settings(operation)?, arguments, context, progress)
        }
        Command::Install {
            package,
            requester,
            export,
            name,
            new_env,
            options,
        } => {
            let operation = Operation::Install;
            let selector = selector(package, operation)?;
            let requester = asked_by(requester, operation)?;
            let accepted = new_env.as_ref().map(|id| id.parse()).transpose();
            let accepted =
                accepted.map_err(|error| Error::new(Cause::Identifier(error), Some(operation)))?;
            let settings = settings(operation)?;
            let json = arguments.json;
            let request = catalog::Installation {
                selector: &selector,
                requester: &requester,
                asked: &change::asked(Some(&selector), &settings),
                options,
                accepted: accepted.as_ref(),
                json,
            };
            let mut envelope = catalog::install(&request, &settings, context, progress)?;
            if *export && matches!(envelope.payload, Some(Payload::Plan { .. })) {
                progress("The plan is about packages only. Pass `--export` again to apply it.");
            }
            if *export {
                let wish = exports::Wish {
                    name: name.as_deref(),
                };
                exports::after_install(
                    &mut envelope,
                    &selector,
                    &wish,
                    &settings,
                    context,
                    progress,
                );
            }
            Ok(envelope)
        }
        Command::Why { package } => {
            let operation = Operation::Why;
            let router_settings = settings(operation)?;
            let router = Router::new(context.backends, &router_settings);
            intents::why(&selector(package, operation)?, &router, context, progress)
        }
        Command::Release {
            package,
            requester,
            dry_run,
        } => {
            let operation = Operation::Release;
            let router_settings = settings(operation)?;
            intents::release(
                &selector(package, operation)?,
                &asked_by(requester, operation)?,
                *dry_run,
                &Router::new(context.backends, &router_settings),
                context,
                progress,
            )
        }
        Command::Export(asked) => {
            let operation = Operation::Export;
            let router_settings = settings(operation)?;
            let router = Router::new(context.backends, &router_settings);
            let selector = selector(&asked.package, operation)?;
            exports::export(&selector, asked, &router, context, progress)
        }
        Command::Exports(asked) => {
            let router_settings = settings(Operation::Exports)?;
            let router = Router::new(context.backends, &router_settings);
            exports::inspect(asked, &router, arguments.json, context)
        }
        Command::Unexport { name } => exports::unexport(name, context),
        Command::Remove {
            package,
            requester,
            options,
        } => {
            let selector = selector(package, Operation::Remove)?;
            let requester = asked_by(requester, Operation::Remove)?;
            let settings = settings(Operation::Remove)?;
            let request = change::Request {
                change: ChangeRequest::Remove,
                package: Some(&selector),
                requester: Some(&requester),
                asked: &change::asked(Some(&selector), &settings),
                chosen: None,
                no_checkpoint: false,
            };
            let router = Router::new(context.backends, &settings);
            let json = arguments.json;
            change::answer_or_run(&request, options, json, &router, context, progress)
        }
        Command::Update {
            all: true,
            no_checkpoint,
            options,
        } => {
            if arguments.environment.is_some() || arguments.scope.is_some() {
                let message = "`--all` is about every root, so `--env` and `--scope` do not go \
                               with it";
                let cause = Cause::Arguments(message.to_owned());
                return Err(Error::new(cause, Some(Operation::Update)));
            }
            let settings = settings(Operation::Update)?;
            let json = arguments.json;
            roots::update(options, *no_checkpoint, json, &settings, context, progress)
        }
        Command::Update {
            no_checkpoint,
            options,
            ..
        } => {
            let settings = settings(Operation::Update)?;
            let request = change::Request {
                change: ChangeRequest::Update,
                package: None,
                requester: None,
                asked: &change::asked(None, &settings),
                chosen: None,
                no_checkpoint: *no_checkpoint,
            };
            let router = Router::new(context.backends, &settings);
            let json = arguments.json;
            change::answer_or_run(&request, options, json, &router, context, progress)
        }
        Command::Repair { options } => {
            let settings = settings(Operation::Repair)?;
            let request = change::Request {
                change: ChangeRequest::Repair,
                package: None,
                requester: None,
                asked: &change::asked(None, &settings),
                chosen: None,
                no_checkpoint: false,
            };
            let router = Router::new(context.backends, &settings);
            let json = arguments.json;
            change::answer_or_run(&request, options, json, &router, context, progress)
        }
        Command::Rollback(asked) => {
            let settings = settings(Operation::Rollback)?;
            rollback::run(asked, &settings, arguments, context, progress)
        }
        Command::Sources { command } => {
            let settings = settings(command.operation())?;
            sources::run(command, &settings, arguments.json, context, progress)
        }
        Command::Inspect {
            operation,
            messages,
        } => inspect::run(
            operation,
            *messages,
            &effective_settings(arguments, context)
                .map_err(|cause| Error::new(cause, Some(Operation::Inspect)))?,
            context,
        ),
        // That the decisions about sources cannot be read is something for it to find.
        Command::Doctor => effective_settings(arguments, context)
            .map(|settings| doctor::run(&settings, context))
            .map_err(|cause| Error::new(cause, Some(Operation::Doctor))),
        Command::History { id } => change::history(id.as_deref(), context),
        Command::Reconcile => change::reconcile(
            &Router::new(context.backends, &settings(Operation::Reconcile)?),
            context,
            progress,
        ),
        Command::Exec(_) | Command::Launch { .. } => unreachable!("it was started before"),
        Command::Settings => {
            let operation = Operation::Settings;
            Ok(Envelope::success(
                operation,
                None,
                Payload::Settings(Box::new(settings(operation)?)),
            ))
        }
    }
}

fn asked_by(text: &str, operation: Operation) -> Result<Requester, Error> {
    text.parse()
        .map_err(|error: RequesterError| Error::new(error, Some(operation)))
}

fn selector(package: &str, operation: Operation) -> Result<PackageSelector, Error> {
    package
        .parse()
        .map_err(|error: SelectorError| Error::new(error, Some(operation)))
}

/// Lists what is installed now and records it. When the backend cannot say, the command fails but
/// still shows the last observation, marked as such.
fn list(
    router: &Router,
    context: &Context,
    progress: &mut dyn FnMut(&str),
) -> Result<Envelope, Error> {
    let store = context
        .state
        .as_ref()
        .map(|state| InventoryStore::new(state.join("inventory"), VERSION));
    let payload = |current, observation, intents| {
        Payload::Inventory(Box::new(Inventory {
            current,
            observation,
            intents,
        }))
    };
    // From here on the read that follows is newer than any stored one.
    let recorder = match &store {
        Some(store) => Some(store.lock(&router.target(Operation::Inventory)?)),
        None => None,
    };
    let answer = match router.inventory(progress) {
        Ok(answer) => answer,
        Err(error) => {
            let mut envelope = Envelope::failure(&error);
            if let (Some(store), Some(target)) = (&store, &error.target) {
                match store.last(target) {
                    Ok(last) => {
                        envelope.payload =
                            last.map(|observation| payload(false, observation, Vec::new()));
                    }
                    Err(error) => envelope.diagnostics.push(store_warning(&error)),
                }
            }
            return Ok(envelope);
        }
    };
    let now = Timestamp::from((context.now)());
    // Without the journal, a change that Scud made itself looks external.
    let mut unreadable = Vec::new();
    let mut operations = Vec::new();
    for records in change::records(context) {
        match records.journal.entries() {
            Ok(entries) => operations.extend(
                entries
                    .into_iter()
                    .map(|entry| entry.receipt)
                    .filter(|receipt| {
                        receipt.plan.target.environment_id == answer.target.environment_id
                    })
                    .filter_map(|receipt| receipt.outcome),
            ),
            Err(error) => unreadable.push(store_warning(&error)),
        }
    }
    let intents = match intents::observe(&answer.target, &answer.value, &now, context) {
        Ok(intents) => intents,
        Err(error) => {
            unreadable.push(store_warning(&error));
            Vec::new()
        }
    };
    let recorded = recorder.map(|recorder| {
        recorder.and_then(|lock| lock.record(answer.value.clone(), now.clone(), &operations))
    });
    let mut warning = None;
    let observation = match recorded {
        Some(Ok(observation)) => observation,
        failed => {
            warning = failed.and_then(Result::err);
            Observation {
                generation: None,
                ..reconcile(None, answer.value, now, &[])
            }
        }
    };
    let mut envelope = Envelope::success(
        Operation::Inventory,
        Some(answer.target),
        payload(true, observation, intents),
    );
    envelope.diagnostics.extend(
        warning
            .as_ref()
            .map(store_warning)
            .into_iter()
            .chain(unreadable),
    );
    Ok(envelope)
}

fn store_warning(error: &StoreError) -> Diagnostic {
    Diagnostic {
        severity: Severity::Warning,
        code: "inventory-record-unusable".to_owned(),
        domain: Domain::Store,
        retry: Retry::Safe,
        message: format!("one of Scud's own records was not used: {error}"),
    }
}

fn effective_settings(
    arguments: &Arguments,
    context: &Context,
) -> Result<EffectiveSettings, Cause> {
    let scope = arguments.scope.map(|scope| match scope {
        ScopeArgument::System => Scope::System,
        ScopeArgument::User => Scope::User,
    });
    let named = |name: &String| environments::named(name, context.foreign.as_ref()?);
    let environment = match &arguments.environment {
        Some(given) => Some(named(given).map_or_else(|| given.parse(), Ok)?),
        None => None,
    };
    let mut layers = vec![LayerSettings::read(Layer::System, context.system_settings)?];
    if let Some(path) = &arguments.settings {
        layers.push(LayerSettings::read_required(Layer::User, path)?);
    } else if let Some(path) = &context.user_settings {
        layers.push(LayerSettings::read(Layer::User, path)?);
    }
    layers.push(LayerSettings::invocation(scope, environment));
    Ok(EffectiveSettings::resolve(layers))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The commands of a page: every line of its shell blocks and every piece of code in its text
    /// that starts with `scud` and has no placeholder.
    fn commands(page: &str) -> Vec<String> {
        let mut found = Vec::new();
        for (index, part) in page.split("```").enumerate() {
            match part.strip_prefix("sh\n") {
                Some(lines) if index % 2 == 1 => found.extend(lines.lines()),
                _ => found.extend(part.split('`').skip(1).step_by(2)),
            }
        }
        found.retain(|line| line.starts_with("scud ") && !line.contains(['<', '[', '\u{2026}']));
        // What the shell does with the output and its comments are no part of the command.
        let own = |line: &str| {
            line.split(['|', '>', '#'])
                .next()
                .unwrap()
                .trim()
                .to_owned()
        };
        found.into_iter().map(own).collect()
    }

    /// The sources that a command names, with the package if it takes one.
    fn sources(command: Command) -> Vec<String> {
        let of = |package: String| {
            let parsed: Result<PackageSelector, _> = package.parse();
            let selector = parsed.unwrap_or_else(|error| panic!("`{package}`: {error}"));
            selector.source.map(|source| source.to_string())
        };
        match command {
            Command::Search { package, filters } => {
                filters.sources.into_iter().chain(of(package)).collect()
            }
            Command::Info { package } | Command::Install { package, .. } => {
                of(package).into_iter().collect()
            }
            Command::Sources { command } => match command {
                SourcesCommand::List => Vec::new(),
                SourcesCommand::Refresh { sources } => sources,
                SourcesCommand::Approve { source, .. }
                | SourcesCommand::Disable { source, .. }
                | SourcesCommand::Enable { source } => vec![source],
            },
            _ => Vec::new(),
        }
    }

    /// Only the parser, the form of the package and its source are checked. Nothing is run.
    #[test]
    fn the_commands_of_the_documentation_exist() {
        let start = include_str!("../../../README.md");
        let walk = include_str!("../../../docs/try-scud.md");
        let reference = include_str!("../../../docs/reference/command-line.md");
        // The native source, and each one that a page configures.
        let configured = [walk, reference].into_iter().flat_map(str::lines);
        let configured = configured.filter_map(|line| line.strip_prefix("id = \""));
        let known: Vec<_> = configured
            .filter_map(|id| id.strip_suffix('"'))
            .chain(["arch"])
            .collect();
        for (page, at_least) in [(start, 9), (walk, 18), (reference, 40)] {
            let found = commands(page);
            assert!(found.len() >= at_least, "{found:#?}");
            for line in found {
                let command = match Arguments::try_parse_from(line.split_whitespace()) {
                    Ok(parsed) => parsed.command,
                    Err(error) if error.kind() == ErrorKind::DisplayVersion => continue,
                    // The reference also speaks of a command by its name alone.
                    Err(error)
                        if page == reference
                            && matches!(
                                error.kind(),
                                ErrorKind::MissingRequiredArgument
                                    | ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand
                            ) =>
                    {
                        continue;
                    }
                    Err(error) => panic!("`{line}`: {error}"),
                };
                for source in sources(command) {
                    assert!(
                        known.contains(&&*source),
                        "`{line}`: there is no `{source}`"
                    );
                }
            }
        }
    }
}
