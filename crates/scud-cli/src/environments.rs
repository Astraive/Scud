//! `scud env`: the environments of other distributions.

use std::{env, path::PathBuf, process};

use clap::Subcommand;
use rustix::rand::{GetRandomFlags, getrandom};
use scud_core::{
    Access, Cause, Checkpoint, CheckpointRequester, Diagnostic, Domain, EffectiveSettings,
    Envelope, EnvironmentError, EnvironmentId, EnvironmentName, EnvironmentPayload,
    EnvironmentState, EnvironmentView, Error, Generation, HostKind, Layer, ObservedRoot, Operation,
    Owner, Payload, RequestId, Retirement, Retry, RootGeneration, RuntimeReport, Scope, Severity,
    Share, ShareRequest, SourceId, Status, TargetIdentity, Timestamp, Transition, access,
};
use scud_runtime::{
    ApprovedImages, Checkpoints, Ended, Environments, Job, Leftover, Order, Runtime, Sharing,
    Streams, prove,
};
use scud_store::{EnvironmentRegistry, Place, Snapshot, resolve};

use crate::{Arguments, Context, VERSION, exports, human::mib, rollback};

/// Where the environments of other distributions live and what may be in them.
#[derive(Clone)]
pub struct Foreign<'a> {
    pub runtime: &'a dyn Runtime,
    pub images: &'a ApprovedImages,
    /// The user who owns what Scud creates here.
    pub uid: u32,
    pub user_records: PathBuf,
    /// The user's home, of which nobody gets everything.
    pub home: Option<PathBuf>,
    /// `XDG_RUNTIME_DIR`.
    pub session: Option<PathBuf>,
    /// Only read.
    pub system_records: PathBuf,
    /// Where the package changes of the user's environments are recorded.
    pub user_operations: PathBuf,
    /// Whether standard input is a terminal.
    pub input_is_terminal: bool,
    /// Whether standard output is a terminal.
    pub output_is_terminal: bool,
    /// The name of its type, if it is a plain one.
    pub terminal_type: Option<String>,
    /// The current directory as the kernel names it, without symbolic links.
    pub directory: Option<PathBuf>,
    /// `DISPLAY`.
    pub display: Option<String>,
    /// Where the X servers of this machine have their sockets.
    pub displays: PathBuf,
    /// The file with the user's permission for them.
    pub display_grants: Option<PathBuf>,
}

/// The ID of the user's environment with this name, for package commands.
pub fn named(name: &str, foreign: &Foreign) -> Option<EnvironmentId> {
    let owner = Owner::User { uid: foreign.uid };
    let registry = EnvironmentRegistry::new(&foreign.user_records, owner, VERSION);
    let name: EnvironmentName = name.parse().ok()?;
    // A record that cannot be read is an error of the command that needs it.
    let mut views = registry.read().ok()?.views().into_iter();
    views
        .find(|view| view.name.as_ref() == Some(&name))
        .map(|view| view.environment.environment_id)
}

/// Whether an environment of the user certainly has another root than this one by now, or none.
pub fn has_moved_on(target: &TargetIdentity, context: &Context) -> bool {
    let registry = context.foreign.as_ref().map(|foreign| {
        let owner = Owner::User { uid: foreign.uid };
        EnvironmentRegistry::new(&foreign.user_records, owner, VERSION)
    });
    let snapshot = registry.and_then(|registry| registry.read().ok());
    snapshot.is_some_and(|snapshot| {
        let environment = snapshot.environment(&target.environment_id);
        environment.is_ok_and(|one| one.owner == target.owner && one.current != target.generation)
    })
}

/// `scud exec`
#[derive(clap::Args)]
pub struct ExecArguments {
    #[command(flatten)]
    target: TargetArguments,
    /// Connect the program to this terminal. Without it a program never gets one, and it reads
    /// nothing from yours.
    #[arg(long)]
    tty: bool,
    /// The program and its arguments, after `--`.
    #[arg(last = true, required = true, value_name = "COMMAND")]
    command: Vec<String>,
}

#[derive(Subcommand)]
pub enum Command {
    /// Check whether this machine can hold environments. Changes no setting.
    Doctor {
        /// Also create a container from an approved image, look at it and remove it again.
        #[arg(long)]
        cycle: bool,
    },
    /// List every environment and the storage that it owns.
    List,
    /// Show one environment with all its generations.
    Inspect {
        /// Its name or ID.
        #[arg(value_name = "ENVIRONMENT")]
        reference: String,
    },
    /// Open a shell in an environment. It starts in `/home`, which outlives the root.
    Enter {
        #[command(flatten)]
        target: TargetArguments,
    },
    /// Create an environment from an approved image.
    Create {
        name: String,
        /// Such as `ubuntu`.
        #[arg(long, value_name = "DISTRIBUTION")]
        distro: String,
        /// Such as `24.04`.
        #[arg(long)]
        release: String,
        /// Let it see one of your directories: `project=<directory>`, or `project:ro=<directory>`
        /// to only read it. Without `--yes` this shows what the environment would reach.
        #[arg(long, value_name = "RESOURCE")]
        share: Vec<String>,
        /// Create it with the access that the preview shows.
        #[arg(long)]
        yes: bool,
        /// Repeating a command with the same ID creates nothing new.
        #[arg(long, value_name = "ID")]
        request: Option<String>,
    },
    /// Give an environment a new root from the approved image. `/home` stays, and so does the
    /// old root until the environment is removed.
    Rebuild {
        #[command(flatten)]
        target: TargetArguments,
        /// Do not share any directory with it from now on.
        #[arg(long)]
        private: bool,
        /// Repeating a command with the same ID creates nothing new.
        #[arg(long, value_name = "ID")]
        request: Option<String>,
    },
    /// Keep the root of an environment as it is now, to go back to it with `scud rollback`. It
    /// leaves out `/home` and shared directories.
    Checkpoint {
        #[command(flatten)]
        target: TargetArguments,
        /// Remove the checkpoint with this ID instead.
        #[arg(long, value_name = "ID")]
        remove: Option<String>,
    },
    /// Give an environment another name. Its ID stays.
    Rename {
        #[command(flatten)]
        target: TargetArguments,
        name: String,
    },
    /// Show what removing an environment would take away, and with `--yes` do it. `/home` stays.
    Remove {
        #[command(flatten)]
        target: TargetArguments,
        #[arg(long)]
        yes: bool,
    },
}

#[derive(clap::Args)]
pub struct TargetArguments {
    /// Its name or ID.
    #[arg(value_name = "ENVIRONMENT")]
    pub reference: String,
    /// Go on only if this is still its current generation.
    #[arg(long, value_name = "NUMBER")]
    pub generation: Option<u64>,
}

impl Command {
    pub fn operation(&self) -> Operation {
        match self {
            Self::Doctor { .. } => Operation::EnvironmentDoctor,
            Self::List => Operation::EnvironmentList,
            Self::Inspect { .. } => Operation::EnvironmentInspect,
            Self::Enter { .. } => Operation::EnvironmentEnter,
            Self::Create { .. } => Operation::EnvironmentCreate,
            Self::Rebuild { .. } => Operation::EnvironmentRebuild,
            Self::Checkpoint { .. } => Operation::EnvironmentCheckpoint,
            Self::Rename { .. } => Operation::EnvironmentRename,
            Self::Remove { .. } => Operation::EnvironmentRemove,
        }
    }
}

pub type Result<T> = std::result::Result<T, Cause>;

/// What a command came to, before it is put in an envelope.
pub struct Done {
    status: Status,
    target: Option<TargetIdentity>,
    payload: EnvironmentPayload,
    leftovers: Vec<Leftover>,
}

impl Done {
    pub fn new(target: Option<TargetIdentity>, payload: EnvironmentPayload) -> Self {
        Self {
            status: Status::Success,
            target,
            payload,
            leftovers: Vec::new(),
        }
    }

    pub fn changed(
        environment: EnvironmentView,
        transitions: Vec<Transition>,
        removed: Option<Retirement>,
        leftovers: Vec<Leftover>,
    ) -> Self {
        let status = match transitions.is_empty() {
            true => Status::Unchanged,
            false => Status::Success,
        };
        let target = Some(environment.identity());
        let payload = EnvironmentPayload::Changed {
            environment: Box::new(environment),
            transitions,
            removed,
        };
        Self {
            status,
            leftovers,
            ..Self::new(target, payload)
        }
    }
}

pub fn run(
    command: &Command,
    settings: &EffectiveSettings,
    arguments: &Arguments,
    context: &Context,
    progress: &mut dyn FnMut(&str),
) -> std::result::Result<Envelope, Error> {
    let done = execute(command, settings, arguments, context, progress);
    finished(command.operation(), done)
}

/// The result of a command about an environment.
pub fn finished(operation: Operation, done: Result<Done>) -> std::result::Result<Envelope, Error> {
    match done {
        Ok(done) => {
            let payload = Payload::Environment(Box::new(done.payload));
            let mut envelope = Envelope::success(operation, done.target, payload);
            envelope.status = done.status;
            envelope.diagnostics = done.leftovers.iter().map(warning).collect();
            Ok(envelope)
        }
        // Every reason on its own, so that a program can react to it.
        Err(Cause::Environment(EnvironmentError::RuntimeNotReady(runtime))) => {
            let cause = Cause::from(EnvironmentError::RuntimeNotReady(runtime.clone()));
            let mut envelope = Envelope::failure(&Error::new(cause, Some(operation)));
            envelope.diagnostics = runtime.problems.iter().map(diagnostic).collect();
            let payload = EnvironmentPayload::Runtime { runtime };
            envelope.payload = Some(Payload::Environment(Box::new(payload)));
            Ok(envelope)
        }
        Err(cause) => Err(Error::new(cause, Some(operation))),
    }
}

fn diagnostic(problem: &scud_core::RuntimeProblem) -> Diagnostic {
    Diagnostic {
        severity: Severity::Error,
        code: problem.code.clone(),
        domain: Domain::Capability,
        retry: Retry::Never,
        message: problem.message.clone(),
    }
}

fn warning(leftover: &Leftover) -> Diagnostic {
    cleanup_failed(format!(
        "an unfinished root or checkpoint of {} could not be removed yet: {}",
        leftover.environment, leftover.reason
    ))
}

pub fn cleanup_failed(message: String) -> Diagnostic {
    Diagnostic {
        severity: Severity::Warning,
        code: "cleanup-failed".to_owned(),
        domain: Domain::Backend,
        retry: Retry::Safe,
        message,
    }
}

fn execute(
    command: &Command,
    settings: &EffectiveSettings,
    arguments: &Arguments,
    context: &Context,
    progress: &mut dyn FnMut(&str),
) -> Result<Done> {
    let foreign = foreign(arguments, context)?;
    let owner = Owner::User { uid: foreign.uid };
    let registry = EnvironmentRegistry::new(&foreign.user_records, owner, VERSION);
    let now = || Timestamp::from((context.now)());
    let environments = Environments {
        registry: &registry,
        runtime: foreign.runtime,
        images: foreign.images,
        now: &now,
    };
    let finder = Finder {
        foreign,
        registry: &registry,
        scope: scope(settings),
    };
    let scope = finder.scope;
    let snapshots = || finder.snapshots();
    let own = |asked: &TargetArguments| finder.own(asked);

    match command {
        Command::Doctor { cycle } => {
            let mut runtime = Box::new(foreign.runtime.probe());
            if !runtime.is_ready() {
                return Err(EnvironmentError::RuntimeNotReady(runtime).into());
            }
            if *cycle {
                let approved = foreign
                    .images
                    .any(&runtime.host.arch)
                    .ok_or(EnvironmentError::Unsupported)?;
                permitted(settings, &approved.distribution)?;
                runtime.cycle = Some(prove(foreign.runtime, &approved, progress)?);
            }
            Ok(Done::new(None, EnvironmentPayload::Runtime { runtime }))
        }
        Command::List => {
            let mut snapshots = snapshots()?;
            if scope == Some(Scope::System) {
                snapshots.remove(0);
            } else if scope == Some(Scope::User) {
                snapshots.pop();
            }
            let views: Vec<_> = snapshots.iter().flat_map(Snapshot::views).collect();
            let current = views
                .iter()
                .map(|view| &view.environment)
                .filter(|environment| environment.owner == owner && environment.current.is_some());
            let observed = environments.observe(
                current.map(|environment| (&environment.environment_id, environment.root())),
            );
            let payload = EnvironmentPayload::List {
                environments: views,
                storage: snapshots.iter().flat_map(Snapshot::storage).collect(),
                observed,
            };
            Ok(Done::new(None, payload))
        }
        Command::Inspect { reference } => {
            let environment = Box::new(resolve(&snapshots()?, reference, scope)?);
            let target = Some(environment.identity());
            // Another user's roots cannot be seen from here.
            let own = &environment.environment;
            let roots = own.generations.iter().filter(|root| {
                let gone = [EnvironmentState::Failed, EnvironmentState::Removed];
                own.owner == owner && !gone.contains(&root.state)
            });
            let observed = environments.observe(roots.map(|root| (&own.environment_id, root)));
            let access = match own.current {
                Some(_) => access(&own.root().shares),
                None => Vec::new(),
            };
            Ok(Done::new(
                target,
                EnvironmentPayload::Inspect {
                    environment,
                    access,
                    observed,
                },
            ))
        }
        Command::Enter { .. } => unreachable!("it was started before"),
        Command::Create {
            name,
            distro,
            release,
            share,
            yes,
            request,
        } => {
            if scope == Some(Scope::System) {
                return Err(EnvironmentError::UserScopeOnly.into());
            }
            let requests = share.iter().map(|text| text.parse());
            let requests: Vec<ShareRequest> = requests.collect::<std::result::Result<_, _>>()?;
            let name: EnvironmentName = name.parse()?;
            let order = Order {
                request_id: request_id(request.as_deref())?,
                place: Place::New(name.clone()),
                distribution: distro.parse()?,
                release: release.clone(),
                arch: env::consts::ARCH.to_owned(),
                shares: sharing(foreign, &registry)?.grant(&requests)?,
                restore: None,
            };
            permitted(settings, &order.distribution)?;
            if !order.shares.is_empty() && !yes {
                let images = foreign.images;
                images.select(&order.distribution, &order.release, &order.arch)?;
                let payload = EnvironmentPayload::AccessPreview {
                    name,
                    distribution: order.distribution,
                    release: order.release,
                    access: access(&order.shares),
                    shares: order.shares,
                };
                return Ok(Done::new(None, payload));
            }
            let built = environments.build(&order, progress)?;
            Ok(Done::changed(
                built.environment,
                built.transitions,
                None,
                built.leftovers,
            ))
        }
        Command::Rebuild {
            target,
            private,
            request,
        } => {
            let request_id = request_id(request.as_deref())?;
            // A repeated request names the generation that it has already replaced.
            let repeated = request.is_some();
            let view = match own(target) {
                Err(Cause::Environment(EnvironmentError::StaleGeneration { .. })) if repeated => {
                    let view = resolve(&snapshots()?, &target.reference, scope)?;
                    let mut roots = view.environment.generations.iter();
                    if !roots.any(|root| root.request_id == request_id) {
                        own(target)?;
                    }
                    view
                }
                found => found?,
            };
            let root = view.environment.root();
            let order = Order {
                request_id,
                place: Place::Successor(view.identity()),
                distribution: root.distribution.clone(),
                release: root.release.clone(),
                arch: root.arch.clone(),
                shares: match private {
                    true => Vec::new(),
                    false => root.shares.clone(),
                },
                restore: None,
            };
            // The new root sees the same directories or is not built.
            sharing(foreign, &registry)?.renew(&order.shares)?;
            permitted(settings, &order.distribution)?;
            let built = environments.build(&order, progress)?;
            Ok(Done::changed(
                built.environment,
                built.transitions,
                None,
                built.leftovers,
            ))
        }
        Command::Checkpoint { target, remove } => {
            let view = own(target)?;
            let target = view.identity();
            let checkpoints = Checkpoints {
                registry: &registry,
                runtime: foreign.runtime,
            };
            let id = target.environment_id.as_str();
            if let Some(remove) = remove {
                let transition = checkpoints.remove(&target, &remove.parse()?)?;
                let view = resolve(&[registry.read()?], id, None)?;
                return Ok(Done::changed(view, vec![transition], None, Vec::new()));
            }
            let by_user = CheckpointRequester::User;
            let taken = checkpoints.take(&target, by_user, None, now(), progress)?;
            let payload = EnvironmentPayload::CheckpointTaken {
                environment: Box::new(resolve(&[registry.read()?], id, None)?),
                checkpoint: taken.checkpoint.id,
                excluded: taken.excluded,
                transitions: taken.transitions,
            };
            Ok(Done {
                leftovers: taken.leftovers,
                ..Done::new(Some(target), payload)
            })
        }
        Command::Rename { target, name } => {
            let target = own(target)?.identity();
            let transition = registry.rename(&target, &name.parse()?)?;
            let id = target.environment_id.as_str();
            let view = resolve(&[registry.read()?], id, None)?;
            Ok(Done::changed(view, vec![transition], None, Vec::new()))
        }
        Command::Remove { target, yes } => {
            let view = own(target)?;
            let target = view.identity();
            if !yes {
                let id = &view.environment.environment_id;
                let retirement = registry.read()?.retirement(id)?;
                let environment = Box::new(view);
                let payload = EnvironmentPayload::Preview {
                    environment,
                    retirement,
                };
                return Ok(Done::new(Some(target), payload));
            }
            let removed = environments.remove(&target, progress)?;
            exports::forget(&target.environment_id, context, progress);
            Ok(Done::changed(
                removed.environment,
                removed.transitions,
                Some(removed.retirement),
                removed.leftovers,
            ))
        }
    }
}

pub fn sharing(
    foreign: &Foreign,
    registry: &EnvironmentRegistry,
) -> std::result::Result<Sharing, EnvironmentError> {
    Ok(Sharing {
        uid: foreign.uid,
        homes: foreign
            .home
            .clone()
            .into_iter()
            .chain(listed(foreign.uid).map(|(_, home)| home))
            .collect(),
        records: foreign.user_records.clone(),
        session: foreign.session.clone(),
        taken: registry.read()?.shares(),
    })
}

/// The name and the home that the machine has for a user, wherever it keeps its users. `HOME` can
/// say something else.
pub fn listed(uid: u32) -> Option<(String, PathBuf)> {
    let listed = process::Command::new("/usr/bin/getent")
        .args(["passwd", &uid.to_string()])
        .stdin(process::Stdio::null())
        .output()
        .ok()?;
    let line = String::from_utf8(listed.stdout).ok()?;
    let mut fields = line.trim_end().split(':');
    let name = fields.next()?.to_owned();
    let home = PathBuf::from(fields.nth(4)?);
    home.is_absolute().then_some((name, home))
}

pub fn foreign<'c>(arguments: &Arguments, context: &'c Context) -> Result<&'c Foreign<'c>> {
    if arguments.environment.is_some() {
        let message = "`--env` chooses where package commands act; name the environment itself";
        return Err(Cause::Arguments(message.to_owned()));
    }
    let foreign = context.foreign.as_ref();
    Ok(foreign.ok_or(EnvironmentError::Unsupported)?)
}

/// A scope in the settings chooses between package backends. Only the flag is about environments.
pub fn scope(settings: &EffectiveSettings) -> Option<Scope> {
    let chosen = settings.scope.origin.layer == Layer::Invocation;
    chosen.then_some(settings.scope.value)
}

/// Finds environments by what the command line says.
pub struct Finder<'a> {
    pub foreign: &'a Foreign<'a>,
    pub registry: &'a EnvironmentRegistry,
    pub scope: Option<Scope>,
}

impl Finder<'_> {
    pub fn snapshots(&self) -> Result<Vec<Snapshot>> {
        let system = EnvironmentRegistry::new(&self.foreign.system_records, Owner::System, VERSION);
        Ok(vec![self.registry.read()?, system.read()?])
    }

    /// An environment that Scud may use and change, if it still has the generation that was named.
    pub fn own(&self, asked: &TargetArguments) -> Result<EnvironmentView> {
        let view = resolve(&self.snapshots()?, &asked.reference, self.scope)?;
        let owner = Owner::User {
            uid: self.foreign.uid,
        };
        if view.environment.owner != owner {
            return Err(EnvironmentError::UserScopeOnly.into());
        }
        match asked.generation.map(Generation) {
            Some(asked) if view.environment.current != Some(asked) => {
                Err(Cause::from(EnvironmentError::StaleGeneration {
                    environment: view.environment.environment_id,
                    asked,
                    current: view.environment.current,
                }))
            }
            _ => Ok(view),
        }
    }
}

/// Runs a program for `scud exec`. An error means that it was never started.
pub fn exec(
    asked: &ExecArguments,
    settings: &EffectiveSettings,
    arguments: &Arguments,
    context: &Context,
) -> std::result::Result<Ended, Error> {
    let start = || {
        let foreign = foreign(arguments, context)?;
        let streams = match (asked.tty, foreign.input_is_terminal) {
            (true, input) if !input || !foreign.output_is_terminal => {
                return Err(EnvironmentError::TerminalRequired.into());
            }
            (true, _) => Streams::Terminal,
            // Nobody asked for a program that somebody talks to, so it finds the end of its input
            // instead of a person.
            (false, true) => Streams::Output,
            (false, false) => Streams::InputAndOutput,
        };
        start(
            &asked.target,
            &asked.command,
            streams,
            settings,
            context,
            foreign,
        )
    };
    start().map_err(|cause| Error::new(cause, Some(Operation::Exec)))
}

/// Opens a shell for `scud env enter`.
pub fn enter(
    target: &TargetArguments,
    settings: &EffectiveSettings,
    arguments: &Arguments,
    context: &Context,
) -> std::result::Result<Ended, Error> {
    let start = || {
        let foreign = foreign(arguments, context)?;
        if !foreign.input_is_terminal || !foreign.output_is_terminal {
            return Err(EnvironmentError::TerminalRequired.into());
        }
        let shell = ["/bin/bash", "--login"].map(str::to_owned);
        start(
            target,
            &shell,
            Streams::Terminal,
            settings,
            context,
            foreign,
        )
    };
    start().map_err(|cause| Error::new(cause, Some(Operation::EnvironmentEnter)))
}

fn start(
    target: &TargetArguments,
    command: &[String],
    streams: Streams,
    settings: &EffectiveSettings,
    context: &Context,
    foreign: &Foreign,
) -> Result<Ended> {
    let owner = Owner::User { uid: foreign.uid };
    let registry = EnvironmentRegistry::new(&foreign.user_records, owner, VERSION);
    let finder = Finder {
        foreign,
        registry: &registry,
        scope: scope(settings),
    };
    let view = finder.own(target)?;
    let environments = Environments {
        registry: &registry,
        runtime: foreign.runtime,
        images: foreign.images,
        now: &|| Timestamp::from((context.now)()),
    };
    let is_terminal = streams == Streams::Terminal;
    let job = Job {
        arguments: command.to_owned(),
        streams,
        terminal_type: foreign.terminal_type.clone().filter(|_| is_terminal),
        directory: foreign.directory.clone(),
        display: None,
    };
    Ok(environments.exec(&view.identity(), &job)?)
}

/// The source policy covers what an environment consists of, not only single packages.
pub fn permitted(settings: &EffectiveSettings, distribution: &SourceId) -> Result<()> {
    match settings.exclusion(distribution) {
        Some(origin) => Err(Cause::SourceRefused {
            refused: distribution.clone(),
            excluded_by: origin.clone(),
        }),
        None => Ok(()),
    }
}

pub fn request_id(given: Option<&str>) -> Result<RequestId> {
    if let Some(given) = given {
        return Ok(given.parse()?);
    }
    let mut bytes = [0; 16];
    getrandom(&mut bytes, GetRandomFlags::empty())
        .map_err(|error| EnvironmentError::Record(error.to_string()))?;
    let digits: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    Ok(digits.parse()?)
}

/// The text for people.
pub fn lines(payload: &EnvironmentPayload) -> Vec<String> {
    match payload {
        EnvironmentPayload::Runtime { runtime } => runtime_lines(runtime),
        EnvironmentPayload::List {
            environments,
            observed,
            ..
        } => {
            // The record keeps every environment. People care about those that still are something.
            let mut lines: Vec<_> = environments
                .iter()
                .filter(|view| view.name.is_some() || !view.environment.data_volumes.is_empty())
                .map(|view| {
                    let id = &view.environment.environment_id;
                    let root = observed.iter().find(|root| root.environment_id == *id);
                    summary(view)
                        + &checkpoint_sum(&view.environment.checkpoints)
                        + &root.map_or_else(String::new, |root| format!("  {}", now(root)))
                })
                .collect();
            if lines.is_empty() {
                lines.push("No environments.".to_owned());
            }
            lines
        }
        EnvironmentPayload::AccessPreview {
            name,
            distribution,
            release,
            shares,
            access,
        } => {
            let mut lines = vec![format!(
                "{name}  {distribution} {release}  would have access to:"
            )];
            lines.extend(access_lines(access));
            lines.push(NO_MACHINE.to_owned());
            let shares: Vec<_> = shares.iter().map(share_option).collect();
            lines.push(format!(
                "Nothing was created. To create it with exactly this access: scud env create {name} \
                 --distro {distribution} --release {release} {} --yes",
                shares.join(" ")
            ));
            lines
        }
        EnvironmentPayload::Inspect {
            environment,
            access,
            observed,
        } => {
            let mut lines = vec![summary(environment)];
            if !access.is_empty() {
                lines.push("  access to:".to_owned());
                lines.extend(access_lines(access));
            }
            for volume in &environment.environment.data_volumes {
                lines.push(format!("  persistent data: {volume}"));
            }
            lines.extend(
                environment
                    .environment
                    .checkpoints
                    .iter()
                    .map(checkpoint_line),
            );
            for root in &environment.environment.generations {
                lines.extend(root_lines(root));
                let seen = observed
                    .iter()
                    .find(|one| one.generation == root.generation);
                lines.extend(seen.map(|seen| format!("    right now: {}", now(seen))));
            }
            lines
        }
        EnvironmentPayload::Preview {
            environment,
            retirement,
        } => {
            let mut lines = vec![summary(environment)];
            lines.extend(retirement_lines("would be removed", retirement));
            // The ID, because the name may lead to another environment by then.
            lines.push(format!(
                "Nothing was changed. To remove exactly this: scud env remove {}{} --yes",
                environment.environment.environment_id,
                environment
                    .environment
                    .current
                    .map(|current| format!(" --generation {}", current.0))
                    .unwrap_or_default()
            ));
            lines
        }
        EnvironmentPayload::CheckpointTaken {
            environment,
            checkpoint,
            excluded,
            ..
        } => {
            let taken = environment.environment.checkpoint(checkpoint);
            let mut lines = vec![summary(environment)];
            lines.extend(taken.map(checkpoint_line));
            lines.push(format!("  not in it: {}", excluded.join(", ")));
            lines.push(format!("To go back to it: scud rollback {checkpoint}"));
            lines
        }
        EnvironmentPayload::RollbackPreview { .. } => rollback::lines(payload),
        EnvironmentPayload::Changed {
            environment,
            transitions,
            removed,
        } => {
            let mut lines = vec![summary(environment)];
            if transitions.is_empty() {
                lines.push("An earlier command had already done this.".to_owned());
            }
            if let Some(removed) = removed {
                lines.extend(retirement_lines("was removed", removed));
            }
            lines
        }
    }
}

/// The boundary of every environment, however little it can reach.
const NO_MACHINE: &str = "It is no virtual machine: its programs run on the kernel of this one.";

fn access_lines(rows: &[Access]) -> Vec<String> {
    let line = |row: &Access| {
        let mark = if row.added { "+" } else { " " };
        format!("  {mark} {}: {}", row.resource, row.effective)
    };
    rows.iter().map(line).collect()
}

/// The option that asks for the same again, for a shell.
fn share_option(share: &Share) -> String {
    let kind = if share.read_only {
        "project:ro"
    } else {
        "project"
    };
    format!("--share '{kind}={}'", share.source.replace('\'', r"'\''"))
}

fn checkpoint_line(checkpoint: &Checkpoint) -> String {
    let Checkpoint { id, taken_at, .. } = checkpoint;
    let state = match &checkpoint.stored {
        Some(stored) => format!("{} MiB", mib(stored.bytes)),
        None => "not finished, so it cannot be used".to_owned(),
    };
    let reason = match checkpoint.requested_by {
        CheckpointRequester::Update => ", before an update",
        CheckpointRequester::User => "",
    };
    format!(
        "  checkpoint {id}: generation {} at {taken_at}{reason}, {} packages, {state}",
        checkpoint.generation.0,
        checkpoint.inventory.len()
    )
}

/// What the checkpoints of one environment take together.
fn checkpoint_sum(checkpoints: &[Checkpoint]) -> String {
    let stored = checkpoints.iter().filter_map(|one| one.stored.as_ref());
    match checkpoints.len() {
        0 => String::new(),
        count => format!(
            "  checkpoints: {count}, {} MiB",
            mib(stored.map(|stored| stored.bytes).sum())
        ),
    }
}

pub fn summary(view: &EnvironmentView) -> String {
    let environment = &view.environment;
    let root = environment.root();
    format!(
        "{}  {}  {} {} {}  generation {}  {} scope  {}",
        view.name
            .as_ref()
            .map_or("(no name)", EnvironmentName::as_str),
        view.state,
        root.distribution,
        root.release,
        root.arch,
        root.generation.0,
        environment.owner.scope(),
        environment.environment_id
    )
}

fn now(root: &ObservedRoot) -> String {
    let state = format!("root {}", root.state);
    match root.processes.as_deref() {
        None | Some([]) => state,
        Some(programs) => format!("{state} ({})", programs.join(", ")),
    }
}

fn root_lines(root: &RootGeneration) -> Vec<String> {
    let mut lines = vec![
        format!(
            "  generation {}: {}, since {}",
            root.generation.0, root.state, root.created_at
        ),
        format!("    image: {}:{}", root.image.origin, root.image.tag),
        format!("    digest: {}", root.image.manifest_digest),
        format!(
            "    root: {} in {} {}",
            root.root, root.backend, root.backend_version
        ),
    ];
    if let Some(checkpoint) = &root.restored_from {
        lines.push(format!("    made from the checkpoint {checkpoint}"));
    }
    if let Some(guest) = &root.guest {
        let tools: Vec<_> = guest
            .tools
            .iter()
            .map(|(name, version)| format!(", {name} {version}"))
            .collect();
        lines.push(format!(
            "    found inside: {} {} {}{}",
            guest.distribution,
            guest.release,
            guest.package_arch,
            tools.concat()
        ));
        lines.extend(guest.repositories.iter().map(|repository| {
            format!(
                "    repository: {} {}",
                repository.uri,
                repository.suites.join(" ")
            )
        }));
    }
    if let Some(packages) = &root.starting_inventory {
        lines.push(format!("    started with {} packages", packages.len()));
    }
    if let Some(failure) = &root.failure {
        lines.push(format!("    failed: {failure}"));
    }
    lines
}

fn retirement_lines(what: &str, retirement: &Retirement) -> Vec<String> {
    let mut lines = Vec::new();
    lines.extend(
        retirement
            .roots
            .iter()
            .map(|root| format!("  {what}: {root}")),
    );
    let checkpoints = retirement.checkpoints.iter();
    lines.extend(checkpoints.map(|image| format!("  {what}: checkpoint {image}")));
    let kept = retirement.kept_volumes.iter();
    lines.extend(kept.map(|volume| format!("  persistent data, kept: {volume}")));
    let unused = retirement.unused_images.iter();
    lines.extend(
        unused.map(|image| format!("  image that no environment uses then, kept: {image}")),
    );
    lines
}

fn runtime_lines(runtime: &RuntimeReport) -> Vec<String> {
    let host = &runtime.host;
    let kind = match (host.kind, &host.technology) {
        (HostKind::Physical, _) => "a physical machine".to_owned(),
        (HostKind::VirtualMachine, Some(name)) => format!("a virtual machine ({name})"),
        (HostKind::Container, Some(name)) => format!("a container ({name})"),
        _ => "an unknown kind of machine".to_owned(),
    };
    let mut lines = vec![
        match runtime.is_ready() {
            true => "Ready to hold environments.".to_owned(),
            false => "Not ready to hold environments.".to_owned(),
        },
        format!(
            "  host: {}, Linux {} on {}, {kind}",
            host.distribution.as_deref().unwrap_or("unknown"),
            host.kernel,
            host.arch
        ),
        format!(
            "  runtime: {} {}, {}",
            runtime.backend,
            runtime.version.as_deref().unwrap_or("of unknown version"),
            runtime.oci_runtime.as_deref().unwrap_or("unknown")
        ),
    ];
    if let Some(mapping) = runtime.mapping {
        lines.push(format!(
            "  user namespace: {} user and {} group IDs",
            mapping.uids, mapping.gids
        ));
    }
    if let Some(storage) = &runtime.storage {
        let inodes = match storage.available_inodes {
            Some(inodes) => format!("room for {inodes} files"),
            None => "no limit on files".to_owned(),
        };
        lines.push(format!(
            "  storage: {} ({} on {}), {} MiB free, {inodes}",
            storage.path,
            storage.driver,
            storage.filesystem,
            storage.available_bytes >> 20
        ));
    }
    lines.push(match &runtime.cycle {
        Some(cycle) => format!(
            "  container test: {} {} was {}",
            cycle.distribution,
            cycle.release,
            cycle.states.join(", ")
        ),
        None => "  container test: not run, so nothing here says that a container works".to_owned(),
    });
    lines
}
