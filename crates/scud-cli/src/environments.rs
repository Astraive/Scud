//! `scud env`: the environments of other distributions.

use std::{env, path::PathBuf};

use clap::Subcommand;
use rustix::rand::{GetRandomFlags, getrandom};
use scud_core::{
    Cause, Diagnostic, Domain, EffectiveSettings, Envelope, EnvironmentError, EnvironmentName,
    EnvironmentPayload, EnvironmentView, Error, Generation, HostKind, Layer, Operation, Owner,
    Payload, RequestId, Retirement, Retry, RootGeneration, RuntimeReport, Scope, Severity,
    SourceId, Status, TargetIdentity, Timestamp, Transition,
};
use scud_runtime::{ApprovedImages, Environments, Leftover, Order, Runtime, prove};
use scud_store::{EnvironmentRegistry, Place, Snapshot, resolve};

use crate::{Arguments, Context, VERSION};

/// Where the environments of other distributions live and what may be in them.
#[derive(Clone)]
pub struct Foreign<'a> {
    pub runtime: &'a dyn Runtime,
    pub images: &'a ApprovedImages,
    /// The user who owns what Scud creates here.
    pub uid: u32,
    pub user_records: PathBuf,
    /// Only read.
    pub system_records: PathBuf,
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
    /// Create an environment from an approved image.
    Create {
        name: String,
        /// Such as `ubuntu`.
        #[arg(long, value_name = "DISTRIBUTION")]
        distro: String,
        /// Such as `24.04`.
        #[arg(long)]
        release: String,
        /// Repeating a command with the same ID creates nothing new.
        #[arg(long, value_name = "ID")]
        request: Option<String>,
    },
    /// Give an environment a new root from the approved image. `/home` stays, and so does the
    /// old root until the environment is removed.
    Rebuild {
        #[command(flatten)]
        target: TargetArguments,
        /// Repeating a command with the same ID creates nothing new.
        #[arg(long, value_name = "ID")]
        request: Option<String>,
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
    reference: String,
    /// Go on only if this is still its current generation.
    #[arg(long, value_name = "NUMBER")]
    generation: Option<u64>,
}

impl Command {
    pub fn operation(&self) -> Operation {
        match self {
            Self::Doctor { .. } => Operation::EnvironmentDoctor,
            Self::List => Operation::EnvironmentList,
            Self::Inspect { .. } => Operation::EnvironmentInspect,
            Self::Create { .. } => Operation::EnvironmentCreate,
            Self::Rebuild { .. } => Operation::EnvironmentRebuild,
            Self::Rename { .. } => Operation::EnvironmentRename,
            Self::Remove { .. } => Operation::EnvironmentRemove,
        }
    }
}

type Result<T> = std::result::Result<T, Cause>;

/// What a command came to, before it is put in an envelope.
struct Done {
    status: Status,
    target: Option<TargetIdentity>,
    payload: EnvironmentPayload,
    leftovers: Vec<Leftover>,
}

impl Done {
    fn new(target: Option<TargetIdentity>, payload: EnvironmentPayload) -> Self {
        Self {
            status: Status::Success,
            target,
            payload,
            leftovers: Vec::new(),
        }
    }

    fn changed(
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
    let operation = command.operation();
    match execute(command, settings, arguments, context, progress) {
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
    Diagnostic {
        severity: Severity::Warning,
        code: "cleanup-failed".to_owned(),
        domain: Domain::Backend,
        retry: Retry::Safe,
        message: format!(
            "the unfinished root of {} could not be removed yet: {}",
            leftover.environment, leftover.reason
        ),
    }
}

fn execute(
    command: &Command,
    settings: &EffectiveSettings,
    arguments: &Arguments,
    context: &Context,
    progress: &mut dyn FnMut(&str),
) -> Result<Done> {
    if arguments.environment.is_some() {
        let message = "`--env` chooses where package commands act; name the environment itself";
        return Err(Cause::Arguments(message.to_owned()));
    }
    let foreign = context
        .foreign
        .as_ref()
        .ok_or(EnvironmentError::Unsupported)?;
    // A scope in the settings chooses between package backends. Only the flag is about these.
    let chosen = settings.scope.origin.layer == Layer::Invocation;
    let scope = chosen.then_some(settings.scope.value);
    let owner = Owner::User { uid: foreign.uid };
    let registry = EnvironmentRegistry::new(&foreign.user_records, owner, VERSION);
    let now = || Timestamp::from((context.now)());
    let environments = Environments {
        registry: &registry,
        runtime: foreign.runtime,
        images: foreign.images,
        now: &now,
    };
    let snapshots = || -> Result<Vec<Snapshot>> {
        let system = EnvironmentRegistry::new(&foreign.system_records, Owner::System, VERSION);
        Ok(vec![registry.read()?, system.read()?])
    };
    // Finds an environment that Scud may change, and checks the generation that was named.
    let own = |asked: &TargetArguments| -> Result<EnvironmentView> {
        let view = resolve(&snapshots()?, &asked.reference, scope)?;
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
    };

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
            let payload = EnvironmentPayload::List {
                environments: snapshots.iter().flat_map(Snapshot::views).collect(),
                storage: snapshots.iter().flat_map(Snapshot::storage).collect(),
            };
            Ok(Done::new(None, payload))
        }
        Command::Inspect { reference } => {
            let environment = Box::new(resolve(&snapshots()?, reference, scope)?);
            let target = Some(environment.identity());
            Ok(Done::new(
                target,
                EnvironmentPayload::Inspect { environment },
            ))
        }
        Command::Create {
            name,
            distro,
            release,
            request,
        } => {
            if scope == Some(Scope::System) {
                return Err(EnvironmentError::UserScopeOnly.into());
            }
            let order = Order {
                request_id: request_id(request.as_deref())?,
                place: Place::New(name.parse::<EnvironmentName>()?),
                distribution: distro.parse()?,
                release: release.clone(),
                arch: env::consts::ARCH.to_owned(),
            };
            permitted(settings, &order.distribution)?;
            let built = environments.build(&order, progress)?;
            Ok(Done::changed(
                built.environment,
                built.transitions,
                None,
                built.leftovers,
            ))
        }
        Command::Rebuild { target, request } => {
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
            };
            permitted(settings, &order.distribution)?;
            let built = environments.build(&order, progress)?;
            Ok(Done::changed(
                built.environment,
                built.transitions,
                None,
                built.leftovers,
            ))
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
            Ok(Done::changed(
                removed.environment,
                removed.transitions,
                Some(removed.retirement),
                removed.leftovers,
            ))
        }
    }
}

/// The source policy covers what an environment consists of, not only single packages.
fn permitted(settings: &EffectiveSettings, distribution: &SourceId) -> Result<()> {
    match settings.exclusion(distribution) {
        Some(origin) => Err(Cause::SourceRefused {
            refused: distribution.clone(),
            excluded_by: origin.clone(),
        }),
        None => Ok(()),
    }
}

fn request_id(given: Option<&str>) -> Result<RequestId> {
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
        EnvironmentPayload::List { environments, .. } => {
            // The record keeps every environment. People care about those that still are something.
            let mut lines: Vec<_> = environments
                .iter()
                .filter(|view| view.name.is_some() || !view.environment.data_volumes.is_empty())
                .map(summary)
                .collect();
            if lines.is_empty() {
                lines.push("No environments.".to_owned());
            }
            lines
        }
        EnvironmentPayload::Inspect { environment } => {
            let mut lines = vec![summary(environment)];
            for volume in &environment.environment.data_volumes {
                lines.push(format!("  persistent data: {volume}"));
            }
            for root in &environment.environment.generations {
                lines.extend(root_lines(root));
            }
            lines
        }
        EnvironmentPayload::Preview {
            environment,
            retirement,
        } => {
            let mut lines = vec![summary(environment)];
            lines.extend(retirement_lines("would be removed", retirement));
            lines.push(
                "Nothing was changed. Repeat the command with --yes to remove it.".to_owned(),
            );
            lines
        }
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

fn summary(view: &EnvironmentView) -> String {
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
    if let Some(guest) = &root.guest {
        lines.push(format!(
            "    found inside: {} {} {}, apt {}, dpkg {}",
            guest.distribution,
            guest.release,
            guest.package_arch,
            guest.apt_version,
            guest.dpkg_version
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
