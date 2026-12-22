//! The command line in front of [`scud_core`].
//!
//! It is a library so that every binary, and every test, runs the same code with its own set of
//! backends. Results go to standard output; progress and human error messages go to standard
//! error.

use std::{
    env,
    ffi::OsString,
    io::{self, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};

use clap::{Parser, Subcommand, ValueEnum, error::ErrorKind};
use scud_core::{
    Backend, Cause, EffectiveSettings, Envelope, Error, Layer, LayerSettings, Operation,
    PackageSelector, Payload, Router, Scope, Status,
};

mod human;

/// One package interface for native and foreign Linux packages.
#[derive(Parser)]
#[command(name = "scud", version = VERSION, after_help = exit_code_help())]
struct Arguments {
    /// Print one JSON result on standard output.
    #[arg(long, global = true)]
    json: bool,
    /// Use this environment.
    #[arg(long = "env", value_name = "ID", global = true)]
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
    /// Search the sources of one environment.
    Search {
        /// `[source:]name[version]`, such as `jq`, `arch:jq` or `jq>=1.7`.
        package: String,
    },
    /// List the installed packages of one environment.
    List,
    /// Show the settings in effect and where each one comes from.
    Settings,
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
}

/// Runs the process's own command line.
pub fn main(backends: &[&dyn Backend], system_settings: impl AsRef<Path>) -> ExitCode {
    let context = Context {
        backends,
        system_settings: system_settings.as_ref(),
        user_settings: user_settings(),
    };
    match run(
        env::args_os(),
        &context,
        &mut io::stdout().lock(),
        &mut io::stderr().lock(),
    ) {
        Ok(status) => status.exit_code().into(),
        // The result could not be delivered, so the caller must not read this as an outcome.
        Err(_) => Status::Unknown.exit_code().into(),
    }
}

/// `$XDG_CONFIG_HOME/scud/settings.toml`. The XDG specification ignores relative paths.
fn user_settings() -> Option<PathBuf> {
    let absolute = |name| {
        env::var_os(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    let config = absolute("XDG_CONFIG_HOME").or_else(|| Some(absolute("HOME")?.join(".config")))?;
    Some(config.join("scud/settings.toml"))
}

/// Runs one command line and writes its result. Fails only when the result cannot be written.
/// Messages on `stderr` are best effort: a closed standard error must not change the outcome.
pub fn run(
    arguments: impl IntoIterator<Item = OsString>,
    context: &Context,
    stdout: &mut dyn Write,
    stderr: &mut dyn Write,
) -> io::Result<Status> {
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
            return Ok(Status::Success);
        }
        // Parsing failed, so look for the flag itself to answer in the requested format.
        Err(error) if arguments.iter().any(|argument| argument == "--json") => {
            let text = error.to_string();
            let summary = text.lines().next().unwrap_or_default();
            let cause = Cause::Arguments(summary.trim_start_matches("error: ").to_owned());
            return write_json(&Envelope::failure(&Error::new(cause, None)), stdout);
        }
        Err(error) => {
            let _ = write!(stderr, "{error}");
            return Ok(Status::Rejected);
        }
    };

    let result = execute(&parsed, context, &mut |message| {
        let _ = writeln!(stderr, "{}", human::plain(message));
    });
    if parsed.json {
        let envelope = result.unwrap_or_else(|error| Envelope::failure(&error));
        return write_json(&envelope, stdout);
    }
    match result {
        Ok(envelope) => {
            stdout.write_all(human::render(&envelope).as_bytes())?;
            stdout.flush()?;
            Ok(envelope.status)
        }
        Err(error) => {
            let message = human::plain(&error.to_string());
            let _ = writeln!(stderr, "error[{}]: {message}", error.cause.code());
            Ok(error.cause.status())
        }
    }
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
        effective_settings(arguments, context).map_err(|cause| Error::new(cause, Some(operation)))
    };
    match &arguments.command {
        Command::Search { package } => {
            let operation = Operation::Search;
            let selector = package
                .parse::<PackageSelector>()
                .map_err(|error| Error::new(error, Some(operation)))?;
            let settings = settings(operation)?;
            let answer = Router::new(context.backends, &settings).search(&selector, progress)?;
            let payload = Payload::Search {
                candidates: answer.value,
            };
            Ok(Envelope::success(operation, Some(answer.target), payload))
        }
        Command::List => {
            let operation = Operation::Inventory;
            let settings = settings(operation)?;
            let answer = Router::new(context.backends, &settings).inventory(progress)?;
            let payload = Payload::Inventory {
                packages: answer.value,
            };
            Ok(Envelope::success(operation, Some(answer.target), payload))
        }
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

fn effective_settings(
    arguments: &Arguments,
    context: &Context,
) -> Result<EffectiveSettings, Cause> {
    let scope = arguments.scope.map(|scope| match scope {
        ScopeArgument::System => Scope::System,
        ScopeArgument::User => Scope::User,
    });
    let environment = arguments
        .environment
        .as_deref()
        .map(str::parse)
        .transpose()?;
    let mut layers = vec![LayerSettings::read(Layer::System, context.system_settings)?];
    if let Some(path) = &arguments.settings {
        layers.push(LayerSettings::read_required(Layer::User, path)?);
    } else if let Some(path) = &context.user_settings {
        layers.push(LayerSettings::read(Layer::User, path)?);
    }
    layers.push(LayerSettings::invocation(scope, environment));
    Ok(EffectiveSettings::resolve(layers))
}
