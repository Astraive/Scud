//! `scud export` and what belongs to it: commands and desktop entries of the host that start a
//! program of an environment.

use std::{ffi::OsString, path::Path};

use scud_core::{
    Cause, ChangeRequest, Diagnostic, Domain, EffectiveSettings, EntryPoints, Envelope,
    EnvironmentError, EnvironmentRecord, Error, Export, ExportChange, ExportEffect, ExportError,
    ExportKind, ExportState, Finding, FindingCode, HandlerChange, HandlerChoice, InspectedExport,
    InstalledPackage, Operation, OutcomeState, Owner, PackageSelector, Payload, Provider, Receipt,
    Resource, Retry, Router, Severity, ShareRequest, Status, TargetIdentity, Timestamp,
};
use scud_exports::{DesktopFile, Draft, Exports, Icon, command_name, desktop_name};
use scud_runtime::{Display, Ended, Environments, Job, Streams};
use scud_store::EnvironmentRegistry;

use crate::{Context, VERSION, intents};

type Progress<'p> = &'p mut dyn FnMut(&str);

/// The most bytes of a desktop file that Scud reads.
const DESKTOP_LIMIT: u32 = 1 << 16;

#[derive(clap::Args)]
pub struct ExportArguments {
    /// An installed package, as in `scud install`. `--env` names its environment.
    pub package: String,
    /// Make a desktop entry instead of a command.
    #[arg(long)]
    pub desktop: bool,
    /// Which of the package's commands or desktop files. It can be left out if there is one.
    #[arg(long, value_name = "NAME")]
    pub entry: Option<String>,
    /// The name on the host. By itself it says where the program is from.
    #[arg(long = "as", value_name = "NAME")]
    pub name: Option<String>,
    /// Let the name win over a command that your shell finds now.
    #[arg(long = "override")]
    pub overrides: bool,
    /// Let the program show windows on your screen while it runs. `display` is the only word here.
    #[arg(long, value_name = "WHAT")]
    pub share: Option<String>,
    /// Only show what would be made.
    #[arg(long)]
    pub dry_run: bool,
}

#[derive(clap::Args)]
pub struct ExportsArguments {
    /// The name or ID of one export.
    pub name: Option<String>,
    /// Write its missing files again. Files that somebody changed stay as they are.
    #[arg(long, requires = "name", conflicts_with = "default_for")]
    pub repair: bool,
    /// Open files of this type with this desktop entry from now on, such as `text/plain`.
    #[arg(long, value_name = "TYPE", requires = "name")]
    pub default_for: Option<String>,
    /// Do that without asking.
    #[arg(long, requires = "default_for")]
    pub yes: bool,
}

fn exports<'a>(context: &'a Context) -> Result<Exports<'a>, Cause> {
    let places = context.places.as_ref().ok_or(ExportError::NoPlace)?;
    let owner = Owner::User {
        uid: context.actor_uid,
    };
    Ok(Exports::new(places, owner, VERSION))
}

/// Every export of the user. There are none without a home directory.
pub fn all(context: &Context) -> Result<Vec<Export>, Cause> {
    match exports(context) {
        Ok(exports) => Ok(exports.all()?),
        Err(_) => Ok(Vec::new()),
    }
}

/// What `scud install --export` asks for after the installation.
pub struct Wish<'a> {
    pub name: Option<&'a str>,
}

/// The name of a command or desktop entry that somebody chose.
fn checked(name: &str) -> Result<String, ExportError> {
    let plain = |c: char| c.is_ascii_alphanumeric() || "._+-".contains(c);
    // Every command takes a name or an ID, so no name may look like one.
    let is_id = name.strip_prefix("exp-").is_some_and(|digits| {
        digits.len() == 32 && digits.bytes().all(|digit| digit.is_ascii_hexdigit())
    });
    let is_name = !is_id
        && !name.is_empty()
        && name.len() <= 100
        && !name.starts_with(['-', '.'])
        && name.chars().all(plain);
    if is_name {
        Ok(name.to_owned())
    } else {
        Err(ExportError::InvalidName(name.to_owned()))
    }
}

/// The one entry that is meant, by its path or its last part.
fn choose(
    package: &str,
    kind: ExportKind,
    found: &[String],
    asked: Option<&str>,
) -> Result<String, ExportError> {
    let short = |path: &String| {
        let own = path.rsplit('/').next().unwrap_or(path);
        own.trim_end_matches(".desktop").to_owned()
    };
    let package = package.to_owned();
    if found.is_empty() {
        return Err(ExportError::NoEntryPoint { package, kind });
    }
    let names = || found.iter().map(short).collect();
    match (asked, found) {
        (None, [only]) => Ok(only.clone()),
        (None, _) => {
            // A command with the name of its package is the one that people mean.
            let own = found.iter().find(|path| short(path) == package);
            own.cloned().ok_or_else(|| ExportError::ChooseEntryPoint {
                package,
                found: names(),
            })
        }
        (Some(asked), _) => {
            let asked_short = asked.trim_end_matches(".desktop");
            let own = found
                .iter()
                .find(|path| *path == asked || short(path) == asked_short);
            own.cloned().ok_or_else(|| ExportError::OtherEntryPoint {
                package,
                entry: asked.to_owned(),
                found: names(),
            })
        }
    }
}

/// Whether the program of an export shall have the user's screen.
fn wants_display(asked: &ExportArguments) -> Result<bool, EnvironmentError> {
    let Some(word) = &asked.share else {
        return Ok(false);
    };
    let request: ShareRequest = word.parse()?;
    match request.resource {
        Resource::Display => Ok(true),
        other => Err(EnvironmentError::ShareRefused(vec![format!(
            "an export can only have the display, and not {other}"
        )])),
    }
}

/// An installed package in the environment that a request is about.
struct Installed {
    target: TargetIdentity,
    record: EnvironmentRecord,
    package: InstalledPackage,
    entries: EntryPoints,
}

impl Installed {
    fn provider(&self, executable: String) -> Provider {
        Provider {
            environment_id: self.target.environment_id.clone(),
            generation: self.target.generation,
            source_id: self
                .record
                .sources
                .first()
                .expect("an environment has a source")
                .clone(),
            package: self.package.name.clone(),
            arch: self.package.arch.clone(),
            version_raw: self.package.version_raw.clone(),
            executable,
        }
    }
}

fn record_of(router: &Router, target: &TargetIdentity) -> Option<EnvironmentRecord> {
    let mut known = router.environments().into_iter();
    known.find(|record| record.environment_id == target.environment_id)
}

/// Reads a desktop file of the package, with its icon and the program that it starts.
fn desktop_file(
    path: &str,
    installed: &Installed,
    display: bool,
    router: &Router,
    progress: Progress,
) -> Result<(DesktopFile, String), Error> {
    let operation = Operation::Export;
    let mut read =
        |path: &str, limit| router.read_entry(&installed.target, path, limit, operation, progress);
    let bytes = read(path, DESKTOP_LIMIT)?;
    let refused = |error: ExportError| Error::new(error, Some(operation));
    let entry = DesktopFile::read(path, &String::from_utf8_lossy(&bytes), display);
    let entry = entry.map_err(refused)?;
    let commands = &installed.entries.commands;
    let is_program = |command: &&String| {
        **command == entry.program || command.rsplit('/').next() == Some(&entry.program)
    };
    let executable = commands.iter().find(is_program).cloned().ok_or_else(|| {
        refused(ExportError::Unsupported {
            file: path.to_owned(),
            reason: format!(
                "it starts `{}`, which is no command of the package",
                entry.program
            ),
        })
    })?;
    let picture = match entry.choose_icon(&installed.entries.icons) {
        // One that cannot be read is like none.
        Some(icon) => read(icon, Icon::LIMIT).ok().and_then(Icon::new),
        None => None,
    };
    let entry = entry
        .with(picture)
        .labeled(installed.record.userland.as_ref(), &installed.target.name);
    Ok((entry, executable))
}

fn make(
    installed: &Installed,
    asked: &ExportArguments,
    may_wait: bool,
    router: &Router,
    context: &Context,
    progress: Progress,
) -> Result<ExportChange, Error> {
    let refused = |cause: Cause| Error::new(cause, Some(Operation::Export));
    let exports = exports(context).map_err(refused)?;
    let display = wants_display(asked).map_err(|error| refused(error.into()))?;
    let (kind, found) = match asked.desktop {
        true => (ExportKind::DesktopEntry, &installed.entries.desktop_files),
        false => (ExportKind::Command, &installed.entries.commands),
    };
    let package = &installed.package.name;
    let chosen = choose(package, kind, found, asked.entry.as_deref());
    let chosen = chosen.map_err(|error| refused(error.into()))?;
    let (desktop, executable) = match kind {
        ExportKind::Command => (None, chosen),
        ExportKind::DesktopEntry => {
            let (entry, executable) = desktop_file(&chosen, installed, display, router, progress)?;
            (Some(entry), executable)
        }
    };
    let provider = installed.provider(executable);
    let name = match (&asked.name, &desktop) {
        (Some(name), _) => name.clone(),
        (None, Some(entry)) => desktop_name(&entry.stem, &provider),
        (None, None) => command_name(&provider.executable, installed.record.userland.as_ref()),
    };
    let draft = Draft {
        kind,
        name: checked(&name).map_err(|error| refused(error.into()))?,
        provider,
        now: Timestamp::from((context.now)()),
        overrides: asked.overrides,
        may_wait,
        display,
        desktop: desktop.as_ref(),
    };
    let made = match asked.dry_run {
        true => exports.propose(&draft),
        false => exports.create(&draft),
    };
    made.map_err(|problem| refused(problem.into()))
}

fn find_installed(
    selector: &PackageSelector,
    router: &Router,
    progress: Progress,
) -> Result<Installed, Error> {
    let operation = Operation::Export;
    let answer = router.installed(selector, operation, progress)?;
    let target = answer.target;
    let Some(package) = answer.value else {
        return Err(intents::missing(selector, target, operation));
    };
    let entries = router.entry_points(&target, &package, operation, progress)?;
    let record = record_of(router, &target).ok_or_else(|| {
        let id = target.environment_id.clone();
        Error::new(Cause::UnknownEnvironment(id), Some(operation))
    })?;
    Ok(Installed {
        target,
        record,
        package,
        entries,
    })
}

pub fn export(
    selector: &PackageSelector,
    asked: &ExportArguments,
    router: &Router,
    context: &Context,
    progress: Progress,
) -> Result<Envelope, Error> {
    let installed = find_installed(selector, router, progress)?;
    let failed = |error: Error| Error {
        target: Some(Box::new(installed.target.clone())),
        ..error
    };
    let change = make(&installed, asked, false, router, context, progress).map_err(failed)?;
    let mut envelope = envelope(Operation::Export, change);
    envelope.target = Some(installed.target.clone());
    envelope.diagnostics.extend(not_on_path(asked, context));
    envelope.diagnostics.extend(shares_display(&envelope));
    Ok(envelope)
}

fn envelope(operation: Operation, change: ExportChange) -> Envelope {
    let status = match change.effect {
        ExportEffect::Unchanged => Status::Unchanged,
        _ => Status::Success,
    };
    let change = Box::new(change);
    Envelope {
        status,
        ..Envelope::success(operation, None, Payload::Export { change })
    }
}

fn not_on_path(asked: &ExportArguments, context: &Context) -> Option<Diagnostic> {
    let places = context.places.as_ref()?;
    let is_found = asked.desktop || places.search.contains(&places.commands);
    (!is_found).then(|| Diagnostic {
        severity: Severity::Warning,
        code: "export-not-on-path".to_owned(),
        domain: Domain::Target,
        retry: Retry::Never,
        message: format!(
            "your shell does not look for commands in {}; add it to PATH",
            places.commands.display()
        ),
    })
}

/// What giving the screen to a program means, for the moment when somebody decides about it.
fn shares_display(envelope: &Envelope) -> Option<Diagnostic> {
    let Some(Payload::Export { change }) = &envelope.payload else {
        return None;
    };
    let provider = &change.export.provider;
    change.export.display.then(|| Diagnostic {
        severity: Severity::Warning,
        code: "display-shared".to_owned(),
        domain: Domain::Target,
        retry: Retry::Never,
        message: format!(
            "while {} runs, every program in {} can show windows on your screen. Under X11 it can \
             also see the other windows and each key that you press, and type and click in them, \
             so it can do whatever you can do on this machine",
            provider.executable, provider.environment_id
        ),
    })
}

/// Exports the command of a package that was just installed. The installation stays as it is,
/// whatever becomes of that: an export whose name is not free waits for another name.
pub fn after_install(
    envelope: &mut Envelope,
    selector: &PackageSelector,
    wish: &Wish,
    settings: &EffectiveSettings,
    context: &Context,
    progress: Progress,
) {
    let Some(target) = envelope.target.clone() else {
        return;
    };
    let Some(Payload::Receipt { exports, .. }) = &mut envelope.payload else {
        return;
    };
    if ![Status::Success, Status::Unchanged].contains(&envelope.status) {
        return;
    }
    let settings = settings.clone().within(target.environment_id);
    let router = Router::new(context.backends, &settings);
    let asked = ExportArguments {
        package: selector.name.to_string(),
        desktop: false,
        entry: None,
        name: wish.name.map(str::to_owned),
        overrides: false,
        share: None,
        dry_run: false,
    };
    let selector = PackageSelector {
        source: None,
        repository: None,
        name: selector.name.clone(),
        version: None,
    };
    let made = find_installed(&selector, &router, progress)
        .and_then(|installed| make(&installed, &asked, true, &router, context, progress));
    match made {
        Ok(change) => {
            let waits = change.effect == ExportEffect::Pending;
            let reason = change.export.reason.clone().unwrap_or_default();
            exports.push(change);
            if waits {
                waits_for(envelope, reason);
            }
        }
        Err(error) => {
            waits_for(envelope, error.to_string());
        }
    }
    envelope.diagnostics.extend(not_on_path(&asked, context));
}

/// The package is there and its export is not.
fn waits_for(envelope: &mut Envelope, reason: String) {
    let cause = ExportError::Pending(reason).into();
    let diagnostic = Diagnostic::new(Severity::Error, &cause);
    envelope.status = Status::Partial;
    envelope.diagnostics.push(diagnostic);
}

/// Brings the exports of an environment up to date after a change of its packages: those of a
/// package that was removed are retired, and all others are looked at again. A problem with one
/// does not keep the others from that.
pub fn settle(
    receipt: &Receipt,
    installed: &[InstalledPackage],
    router: &Router,
    context: &Context,
    progress: Progress,
) -> (Vec<ExportChange>, Vec<Cause>) {
    let state = receipt.outcome.as_ref().map(|outcome| outcome.state);
    let target = &receipt.plan.target;
    if state != Some(OutcomeState::Succeeded) {
        return (Vec::new(), Vec::new());
    }
    let known = match all(context) {
        Ok(known) => known.into_iter(),
        Err(cause) => return (Vec::new(), vec![cause]),
    };
    let own = known.filter(|export| {
        export.provider.environment_id == target.environment_id
            && export.state != ExportState::Pending
    });
    let mut settle_one = |export: &Export| -> Result<Option<ExportChange>, Cause> {
        let package = &export.provider.package;
        let is_installed = installed.iter().any(|one| one.name == *package);
        // One that was lost another way, such as with an old root, is not what somebody removed.
        let mut actions = receipt.plan.proposal.actions.iter();
        let was_removed = receipt.plan.change == ChangeRequest::Remove
            && actions.any(|action| action.name == *package);
        let exports = exports(context)?;
        if was_removed && !is_installed {
            return Ok(Some(exports.retire(export.id.as_str())?));
        }
        let provider = provider_now(export, target, installed, router, progress);
        let provider = provider.map_err(|error| *error.cause)?;
        let now = Timestamp::from((context.now)());
        let rebound = exports.rebind(&export.id, provider, now)?;
        Ok(rebound.filter(|change| change.effect != ExportEffect::Unchanged))
    };
    let (mut changes, mut problems) = (Vec::new(), Vec::new());
    for export in own {
        match settle_one(&export) {
            Ok(change) => changes.extend(change),
            Err(cause) => problems.push(cause),
        }
    }
    (changes, problems)
}

/// What the provider of an export is now, or why it is not there. Only the same program of the
/// same package in the same environment counts.
fn provider_now(
    export: &Export,
    target: &TargetIdentity,
    installed: &[InstalledPackage],
    router: &Router,
    progress: Progress,
) -> Result<Result<Provider, String>, Error> {
    let known = &export.provider;
    let mut own = installed.iter();
    let own = own.find(|one| (&one.name, &one.arch) == (&known.package, &known.arch));
    let Some(package) = own.filter(|package| package.incomplete.is_none()) else {
        return Ok(Err(format!(
            "{} is not installed in {} any more",
            known.package, known.environment_id
        )));
    };
    let entries = router.entry_points(target, package, Operation::Launch, progress)?;
    if !entries.commands.contains(&known.executable) {
        return Ok(Err(format!(
            "{} {} has no {}",
            package.name, package.version_raw, known.executable
        )));
    }
    Ok(Ok(Provider {
        generation: target.generation,
        version_raw: package.version_raw.clone(),
        ..known.clone()
    }))
}

/// Shows the exports with everything that is not as Scud recorded it. It starts nothing.
pub fn inspect(
    asked: &ExportsArguments,
    router: &Router,
    json: bool,
    context: &Context,
) -> Result<Envelope, Error> {
    let operation = Operation::Exports;
    let refused = |cause: Cause| Error::new(cause, Some(operation));
    let exports = exports(context).map_err(refused)?;
    let failed = |problem: scud_exports::Problem| refused(problem.into());
    if let (Some(name), true) = (&asked.name, asked.repair) {
        return Ok(envelope(operation, exports.repair(name).map_err(failed)?));
    }
    if let (Some(name), Some(mime_type)) = (&asked.name, &asked.default_for) {
        return choose_handler(name, mime_type, asked.yes, json, &exports, context)
            .map_err(refused);
    }
    let mut known = match &asked.name {
        Some(name) => vec![exports.find(name).map_err(failed)?],
        None => exports.all().map_err(failed)?,
    };
    known.sort_by(|one, other| (one.kind, &one.name).cmp(&(other.kind, &other.name)));
    let environments = router.environments();
    let inspected = known.into_iter().map(|export| {
        let mut findings = exports.findings(&export);
        findings.extend(about_provider(&export, &environments));
        InspectedExport { export, findings }
    });
    let payload = Payload::Exports {
        exports: inspected.collect(),
    };
    Ok(Envelope::success(operation, None, payload))
}

/// Compares an export with the record of its environment, which does not have to run for that.
fn about_provider(export: &Export, environments: &[EnvironmentRecord]) -> Option<Finding> {
    let id = &export.provider.environment_id;
    let environment = environments.iter().find(|one| one.environment_id == *id);
    let (code, message, repair) = match environment {
        None => (
            FindingCode::EnvironmentGone,
            format!("its environment {id} does not exist any more"),
            format!("scud unexport {}", export.name),
        ),
        Some(environment) if environment.generation != export.provider.generation => (
            FindingCode::OtherGeneration,
            format!("{id} has another root now; the next start looks for the program there"),
            format!("scud install {} --env {id}", export.provider.package),
        ),
        Some(_) => return None,
    };
    Some(Finding {
        code,
        path: None,
        message,
        repair,
    })
}

fn choose_handler(
    name: &str,
    mime_type: &str,
    yes: bool,
    json: bool,
    exports: &Exports,
    context: &Context,
) -> Result<Envelope, Cause> {
    let operation = Operation::Exports;
    let plain = |c: char| c.is_ascii_alphanumeric() || "/.+-_".contains(c);
    if mime_type.split('/').count() != 2 || !mime_type.chars().all(plain) {
        let message = format!("`{mime_type}` is no file type such as `text/plain`");
        return Err(Cause::Arguments(message));
    }
    let export = exports.find(name)?;
    if export.kind != ExportKind::DesktopEntry || export.state != ExportState::Active {
        return Err(ExportError::Unknown(name.to_owned()).into());
    }
    let current = exports.handler(mime_type)?;
    let proposed = format!("{}.desktop", export.name);
    let is_so = current
        .as_ref()
        .is_some_and(|(entry, _)| *entry == proposed);
    let mut change = Box::new(HandlerChange {
        mime_type: mime_type.to_owned(),
        current: current.map(|(entry, set_in)| HandlerChoice { entry, set_in }),
        proposed,
        applied: false,
    });
    let done = |status, handler| Envelope {
        status,
        ..Envelope::success(operation, None, Payload::Handler { handler })
    };
    if is_so {
        return Ok(done(Status::Unchanged, change));
    }
    if !yes {
        let answer = match context.ask {
            _ if json => return Ok(done(Status::Success, change)),
            Some(ask) => ask(&handler_question(&change)),
            None => false,
        };
        if !answer {
            return Ok(Envelope {
                payload: Some(Payload::Handler { handler: change }),
                ..Envelope::failure(&Error::new(Cause::NotApproved, Some(operation)))
            });
        }
    }
    exports.choose_handler(name, mime_type)?;
    change.applied = true;
    Ok(done(Status::Success, change))
}

pub fn unexport(name: &str, context: &Context) -> Result<Envelope, Error> {
    let operation = Operation::Unexport;
    let retired = exports(context).and_then(|exports| Ok(exports.retire(name)?));
    let change = retired.map_err(|cause| Error::new(cause, Some(operation)))?;
    Ok(envelope(operation, change))
}

/// Retires the exports of an environment that was removed.
pub fn forget(environment: &scud_core::EnvironmentId, context: &Context, progress: Progress) {
    let Ok(exports) = exports(context) else {
        return;
    };
    let known = exports.all().unwrap_or_default().into_iter();
    for export in known.filter(|export| export.provider.environment_id == *environment) {
        match exports.retire(export.id.as_str()) {
            Ok(change) => lines(&change).iter().for_each(|line| progress(line)),
            Err(problem) => progress(&Cause::from(problem).to_string()),
        }
    }
}

/// Starts the program of an export for one of its files, and returns the program's exit code. An
/// error means that nothing was started, and no other program ever is.
pub fn launch(
    reference: &str,
    arguments: &[OsString],
    settings: &EffectiveSettings,
    context: &Context,
) -> Result<Ended, Error> {
    let start = || {
        let foreign = context.foreign.as_ref();
        let foreign = foreign.ok_or(EnvironmentError::Unsupported)?;
        let exports = exports(context)?;
        let export = exports.find(reference)?;
        let missing = |reason: String| ExportError::ProviderMissing {
            name: export.name.clone(),
            reason,
        };
        if export.state == ExportState::Pending {
            return Err(missing(export.reason.clone().unwrap_or_default()).into());
        }
        let now = || Timestamp::from((context.now)());
        let id = &export.provider.environment_id;
        let owner = Owner::User { uid: foreign.uid };
        let registry = EnvironmentRegistry::new(&foreign.user_records, owner, VERSION);
        let views = registry.read()?.views();
        let mut views = views.into_iter();
        let view = views.find(|view| view.environment.environment_id == *id && view.name.is_some());
        let Some(view) = view else {
            let reason = format!("its environment {id} does not exist any more");
            exports.rebind(&export.id, Err(reason.clone()), now())?;
            return Err(missing(reason).into());
        };
        // Before anything is started: a root that needs repair stays as it is.
        if !view.state.is_usable() {
            return Err(EnvironmentError::NotReady {
                environment: id.clone(),
                state: view.state,
            }
            .into());
        }
        let display = export.display.then(|| {
            let name = foreign.display.as_deref();
            Display::find(name, &foreign.displays, foreign.display_grants.as_deref())
        });
        let display = display.transpose()?;
        let router = Router::new(context.backends, settings);
        let target = router
            .identify(id)?
            .ok_or_else(|| Cause::from(missing(format!("no package manager answers for {id}"))))?;
        let look = || {
            let operation = Operation::Launch;
            let installed = router.inventory_of(&target, operation, &mut |_| {})?;
            provider_now(&export, &target, &installed, &router, &mut |_| {})
        };
        let provider = look().map_err(|error| *error.cause)?;
        if provider.as_ref() != Ok(&export.provider) || export.state != ExportState::Active {
            exports.rebind(&export.id, provider.clone(), now())?;
        }
        let provider = provider.map_err(missing)?;

        let words = arguments.iter().map(|word| {
            let text = word.to_str().map(str::to_owned);
            text.ok_or_else(|| {
                let message = "an argument is no UTF-8, and Scud would have to change it";
                Cause::Arguments(message.to_owned())
            })
        });
        let words = std::iter::once(Ok(provider.executable)).chain(words);
        let streams = match (foreign.input_is_terminal, foreign.output_is_terminal) {
            (true, true) => Streams::Terminal,
            // It would wait for somebody who sees no question.
            (true, false) => Streams::Output,
            (false, _) => Streams::InputAndOutput,
        };
        let job = Job {
            arguments: words.collect::<Result<_, _>>()?,
            streams,
            terminal_type: foreign
                .terminal_type
                .clone()
                .filter(|_| streams == Streams::Terminal),
            directory: foreign.directory.clone(),
            display,
        };
        let environments = Environments {
            registry: &registry,
            runtime: foreign.runtime,
            images: foreign.images,
            now: &now,
        };
        Ok(environments.exec(&view.identity(), &job)?)
    };
    start().map_err(|cause: Cause| Error::new(cause, Some(Operation::Launch)))
}

/// Where the exports of this user belong. `None` without a home directory. `system` is the value
/// of `XDG_DATA_DIRS`.
pub fn places(
    home: Option<&Path>,
    data: Option<&Path>,
    config: Option<&Path>,
    system: Option<OsString>,
    search: Option<OsString>,
    records: Option<&Path>,
) -> Option<scud_exports::Places> {
    let (data, config) = (data?, config?);
    let search = search.unwrap_or_default();
    let system = system.filter(|value| !value.is_empty());
    let system = system.unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    // As for the other variables of that specification, a relative path does not count.
    let system = std::env::split_paths(&system).filter(|path| path.is_absolute());
    Some(scud_exports::Places {
        commands: home?.join(".local/bin"),
        applications: data.join("applications"),
        system_applications: system.map(|path| path.join("applications")).collect(),
        icons: data.join("icons"),
        handlers: config.join("mimeapps.list"),
        system_handlers: vec![
            "/etc/xdg/mimeapps.list".into(),
            data.join("applications/mimeapps.list"),
            "/usr/share/applications/mimeapps.list".into(),
        ],
        search: std::env::split_paths(&search).collect(),
        launcher: std::env::current_exe().ok()?,
        records: records?.join("exports"),
    })
}

/// The text for people.
pub fn lines(change: &ExportChange) -> Vec<String> {
    let export = &change.export;
    let what = match change.effect {
        ExportEffect::Proposed => "Would make",
        ExportEffect::Created => "Made",
        ExportEffect::Updated => "Updated",
        ExportEffect::Unchanged => "Unchanged:",
        ExportEffect::Pending => "Waiting for a free name:",
        ExportEffect::Disabled => "Starts nothing any more:",
        ExportEffect::Retired => "Removed",
    };
    let mut line = format!(
        "{what} the {} {}, which starts {}",
        export.kind, export.name, export.provider
    );
    if let Some(reason) = &export.reason {
        line += &format!(" ({reason})");
    }
    let shares = export
        .display
        .then(|| "  with your screen while it runs".to_owned());
    let files = export.files.iter();
    let files = files.map(|file| format!("  {}", file.path.display()));
    let kept = change.kept_files.iter();
    let kept = kept.map(|path| format!("  kept, because somebody changed it: {}", path.display()));
    std::iter::once(line)
        .chain(shares)
        .chain(files)
        .chain(kept)
        .collect()
}

pub fn inspected_lines(exports: &[InspectedExport]) -> Vec<String> {
    let mut lines = Vec::new();
    for InspectedExport { export, findings } in exports {
        lines.push(format!(
            "{}  {} for {}, {}",
            export.name,
            export.kind,
            export.provider,
            if findings.is_empty() {
                "as recorded"
            } else {
                "needs attention"
            }
        ));
        for finding in findings {
            lines.push(format!("  {}; {}", finding.message, finding.repair));
        }
        if export.display {
            lines.push("  has your screen while it runs".to_owned());
        }
        for chosen in &export.defaults {
            lines.push(format!("  opens {}", chosen.mime_type));
        }
    }
    if lines.is_empty() {
        lines.push("No exports.".to_owned());
    }
    lines
}

pub fn handler_lines(change: &HandlerChange) -> Vec<String> {
    let current = change.current.as_ref().map_or_else(
        || "nobody chose a program for it".to_owned(),
        |current| format!("{} by {}", current.entry, current.set_in.display()),
    );
    let mut lines = vec![
        format!("{} now: {current}", change.mime_type),
        format!("{} with this choice: {}", change.mime_type, change.proposed),
    ];
    lines.push(if change.applied {
        "The choice was recorded.".to_owned()
    } else {
        "Nothing was changed.".to_owned()
    });
    lines
}

fn handler_question(change: &HandlerChange) -> String {
    let lines = handler_lines(change);
    let lines: String = lines[..2]
        .iter()
        .map(|line| crate::human::plain(line) + "\n")
        .collect();
    lines
        + "It gets the path of a file, but an environment sees no file of this machine.\n\
           Open such files with it from now on? [y/N] "
}
