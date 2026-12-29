//! Holds roots as rootless containers, through Podman's command line.
//!
//! Podman runs with the user's own rights and never through another program that would add some.
//! It gets a short list of environment variables, so that neither `CONTAINER_HOST` nor another
//! setting of the shell sends it to a different machine or storage. Where Podman can answer in
//! JSON, Scud reads that, and an answer without an expected field is an error.
//!
//! The user's `containers.conf` can give every container devices, capabilities or the user's own
//! environment. So Scud's containers do not see that file, and each one is checked from outside
//! when it is created, and what its first process really has when it is started.

mod command;
mod exposure;
mod probe;
mod sources;
mod storage;

use std::{
    env,
    ffi::OsString,
    os::fd::OwnedFd,
    path::PathBuf,
    process::{Child, Stdio},
};

use scud_core::{BackendId, BaseImage, EnvironmentError, ImageDigest, RuntimeReport, Share};
use scud_runtime::{Container, Cost, Finished, Program, RootImage, Runtime, Streams};
use serde::{Deserialize, de::IgnoredAny};

use command::{json, not_started};
pub use storage::room_problems;

type Result<T> = std::result::Result<T, EnvironmentError>;

/// The label with which Scud marks what it creates. Without it, Scud removes nothing.
const OWNER_LABEL: &str = "io.github.astraive.scud.owner";

/// The variables that Podman may see. The proxy variables are for its own downloads; containers
/// do not get them.
const PASSED_VARIABLES: [&str; 14] = [
    "HOME",
    "USER",
    "LOGNAME",
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
    "XDG_CACHE_HOME",
    "XDG_RUNTIME_DIR",
    "DBUS_SESSION_BUS_ADDRESS",
    "HTTPS_PROXY",
    "HTTP_PROXY",
    "NO_PROXY",
    "https_proxy",
    "http_proxy",
    "no_proxy",
];

pub struct Podman {
    program: PathBuf,
    environment: Vec<(OsString, OsString)>,
}

impl Default for Podman {
    fn default() -> Self {
        Self::new("/usr/bin/podman")
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Image {
    id: String,
    repo_digests: Vec<String>,
    architecture: String,
    os: String,
    config: Labelled,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Sized {
    /// What the container has beside its image.
    size_rw: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Inspected {
    id: String,
    /// The ID of its image.
    image: String,
    config: Labelled,
    state: State,
    mounts: Vec<Mount>,
    bounding_caps: Vec<String>,
    host_config: HostConfig,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Labelled {
    labels: Option<std::collections::BTreeMap<String, String>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct State {
    status: String,
    /// The number that its first process has on this machine, or 0.
    pid: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Mount {
    r#type: String,
    name: Option<String>,
    source: String,
    destination: String,
    #[serde(rename = "RW")]
    writable: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct HostConfig {
    privileged: bool,
    devices: Vec<IgnoredAny>,
    network_mode: String,
    pid_mode: String,
    ipc_mode: String,
    #[serde(rename = "UTSMode")]
    uts_mode: String,
}

impl Labelled {
    fn owner(&self) -> Option<&str> {
        let labels = self.labels.as_ref()?;
        labels.get(OWNER_LABEL).map(String::as_str)
    }
}

impl Podman {
    pub fn new(program: impl Into<PathBuf>) -> Self {
        let variables = PASSED_VARIABLES.into_iter();
        Self {
            program: program.into(),
            environment: variables
                .filter_map(|name| Some((name.into(), env::var_os(name)?)))
                .collect(),
        }
    }

    /// Sets a variable for Podman, for tests that need another storage.
    pub fn with_variable(mut self, name: &str, value: impl Into<OsString>) -> Self {
        self.environment.retain(|(known, _)| known != name);
        self.environment.push((name.into(), value.into()));
        self
    }

    fn image(&self, reference: &str) -> Result<Option<Image>> {
        if !self.exists("image", reference)? {
            return Ok(None);
        }
        let text = self.podman(["image", "inspect", reference])?.success()?;
        let [image] = json::<[Image; 1]>(&text)?;
        Ok(Some(image))
    }

    /// The approved image in Podman's storage.
    fn approved_image(&self, approved: &BaseImage) -> Result<Image> {
        let reference = format!("{}@{}", approved.origin, approved.index_digest);
        let found = self
            .image(&reference)?
            .ok_or_else(|| EnvironmentError::Runtime(format!("{reference} is not here")))?;
        check_image(&found, approved)?;
        Ok(found)
    }

    /// The ID of the image with exactly this content, if this owner has it.
    fn checkpoint(&self, digest: &ImageDigest, owner: &str) -> Result<Option<String>> {
        match self.image(digest.as_str())? {
            Some(found) if found.config.owner() != Some(owner) => Err(not_ours(digest.as_str())),
            found => Ok(found.map(|found| found.id)),
        }
    }

    fn container(&self, name: &str) -> Result<Option<Inspected>> {
        if !self.exists("container", name)? {
            return Ok(None);
        }
        let text = self.podman(["container", "inspect", name])?.success()?;
        let [container] = json::<[Inspected; 1]>(&text)?;
        Ok(Some(container))
    }

    /// The owner of a volume, if the volume exists.
    fn volume_owner(&self, name: &str) -> Result<Option<Option<String>>> {
        if !self.exists("volume", name)? {
            return Ok(None);
        }
        let text = self.podman(["volume", "inspect", name])?.success()?;
        let [volume] = json::<[Labelled; 1]>(&text)?;
        Ok(Some(volume.owner().map(str::to_owned)))
    }

    fn remove_with(&self, name: &str, owner: &str, options: &[&str]) -> Result<()> {
        match self.container(name)? {
            None => Ok(()),
            Some(found) if found.config.owner() == Some(owner) => self
                .podman(["rm"].iter().chain(options).chain([&name]))?
                .success()
                .map(drop),
            Some(_) => Err(not_ours(name)),
        }
    }

    /// Whether Podman would put the files of the next image into a volume that is empty by then.
    /// 4.9 fills a volume once. It also hands `nocopy` on to the OCI runtime, and `runc` refuses it.
    fn fills_again(&self) -> Result<bool> {
        Ok(!self.version()?.starts_with("4."))
    }

    fn exists(&self, kind: &str, name: &str) -> Result<bool> {
        self.podman([kind, "exists", name])?.yes_or_no()
    }
}

fn exec_arguments(name: &str, program: &Program, options: &[&str]) -> Vec<String> {
    let mut arguments = vec!["exec".to_owned(), "--user=0:0".to_owned()];
    arguments.extend(options.iter().map(|&option| option.to_owned()));
    arguments.push(format!("--workdir={}", program.directory));
    let variables = program.variables.iter();
    arguments.extend(variables.map(|(name, value)| format!("--env={name}={value}")));
    arguments.push(name.to_owned());
    arguments.extend(
        program
            .arguments
            .iter()
            .map(|&argument| argument.to_owned()),
    );
    arguments
}

/// One directory, with nothing that is mounted below it later on either side.
fn mount(share: &Share) -> String {
    let Share {
        source,
        target,
        read_only,
    } = share;
    format!(
        "--mount=type=bind,source={source},target={target},bind-propagation=private,ro={read_only}"
    )
}

fn not_ours(name: &str) -> EnvironmentError {
    EnvironmentError::Runtime(format!("{name} exists, but Scud did not make it for this"))
}

/// The name that image lists use for the architecture of this build.
fn image_arch() -> &'static str {
    match env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        other => other,
    }
}

/// Podman names both the list and the entry that it took from it, after checking the content of
/// each against its digest.
fn check_image(found: &Image, approved: &BaseImage) -> Result<()> {
    let BaseImage { origin, .. } = approved;
    for digest in [&approved.index_digest, &approved.manifest_digest] {
        let expected = format!("{origin}@{digest}");
        if !found.repo_digests.contains(&expected) {
            return Err(EnvironmentError::ImageMismatch(format!(
                "{expected} is not among {}",
                found.repo_digests.join(", ")
            )));
        }
    }
    let expected = ("linux", image_arch());
    if (found.os.as_str(), found.architecture.as_str()) != expected {
        return Err(EnvironmentError::ImageMismatch(format!(
            "it is for {} on {} instead of {} on {}",
            found.os, found.architecture, expected.0, expected.1
        )));
    }
    Ok(())
}

impl Runtime for Podman {
    fn backend(&self) -> BackendId {
        "podman".parse().expect("a valid ID")
    }

    fn probe(&self) -> RuntimeReport {
        self.report()
    }

    fn acquire(&self, image: &BaseImage, progress: &mut dyn FnMut(&str)) -> Result<()> {
        // Podman checks the list against this digest and the entry against the list.
        let reference = format!("{}@{}", image.origin, image.index_digest);
        if self.image(&reference)?.is_none() {
            progress(&format!("Getting {reference}"));
            self.podman(["pull", "--quiet", &reference])?.success()?;
        } else {
            progress("The approved image is already here.");
        }
        self.approved_image(image).map(drop)
    }

    fn create(&self, container: &Container) -> Result<String> {
        let image = match container.image {
            RootImage::Approved(image) => self.approved_image(image)?.id,
            RootImage::Checkpoint(digest) => {
                let found = self.checkpoint(digest, container.owner)?;
                found.ok_or_else(|| EnvironmentError::Runtime(format!("{digest} is not here")))?
            }
        };
        let label = format!("{OWNER_LABEL}={}", container.owner);
        let mut options = "";
        if let Some(home) = container.home {
            match self.volume_owner(home)? {
                None => {
                    self.podman(["volume", "create", "--label", &label, home])?
                        .success()?;
                }
                Some(owner) if owner.as_deref() == Some(container.owner) => {
                    if self.fills_again()? {
                        options = ":nocopy";
                    }
                }
                Some(_) => return Err(not_ours(home)),
            }
        }
        let volume = container.home.map(|home| format!("{home}:/home{options}"));
        let mut arguments = vec![
            "create",
            "--pull=never",
            "--name",
            container.name,
            "--label",
            &label,
            "--security-opt=no-new-privileges",
            "--image-volume=ignore",
            // Podman would copy the proxy settings of the shell, which can hold a password.
            "--http-proxy=false",
            // Nothing that the image wants to start is started.
            "--entrypoint=/usr/bin/sleep",
            "--user=0:0",
            "--workdir=/",
        ];
        arguments.extend(volume.iter().flat_map(|volume| ["--volume", volume]));
        let shares: Vec<_> = container.shares.iter().map(mount).collect();
        arguments.extend(shares.iter().map(String::as_str));
        arguments.extend([image.as_str(), "infinity"]);
        self.podman(arguments)?.success()?;

        let found = self.container(container.name)?.ok_or_else(|| {
            EnvironmentError::Runtime(format!("{} is missing after its creation", container.name))
        })?;
        if found.image != image {
            return Err(EnvironmentError::ImageMismatch(format!(
                "the container uses {} instead of {image}",
                found.image
            )));
        }
        exposure::refuse(exposure::from_outside(&found, container))?;
        Ok(found.id)
    }

    fn measure(&self, name: &str) -> Result<Cost> {
        let text = self.podman(["container", "inspect", "--size", name])?;
        let [Sized { size_rw: bytes }] = json::<[Sized; 1]>(&text.success()?)?;
        let room = self.store()?;
        let problems = match storage::examine_for_checkpoint(&room, bytes) {
            Ok(room) => room_problems(&room),
            Err(problem) => vec![problem],
        };
        let problems = problems.into_iter().map(|problem| problem.message);
        Ok(Cost {
            bytes,
            problems: problems.collect(),
        })
    }

    fn store(&self, name: &str, owner: &str, image: &str) -> Result<ImageDigest> {
        // Volumes are left out unless Podman is told otherwise, and mounts always.
        let label = format!("--change=LABEL {OWNER_LABEL}={owner}");
        let id = self.podman(["commit", "--quiet", "--pause=false", &label, name, image])?;
        let id = id.success()?;
        storage::synchronize(&self.store()?).map_err(|error| {
            EnvironmentError::Runtime(format!("its storage cannot be written out: {error}"))
        })?;
        // Podman's own list of images has the last word about what is there and whose it is.
        let digest: ImageDigest = format!("sha256:{}", id.trim())
            .parse()
            .map_err(EnvironmentError::Runtime)?;
        match self.checkpoint(&digest, owner)? {
            Some(_) => Ok(digest),
            None => Err(EnvironmentError::Runtime(format!(
                "{image} is missing after it was stored"
            ))),
        }
    }

    fn holds(&self, image: &ImageDigest, owner: &str) -> Result<bool> {
        Ok(self.checkpoint(image, owner)?.is_some())
    }

    fn remove_image(&self, image: &str, owner: &str) -> Result<()> {
        match self.image(image)? {
            None => Ok(()),
            Some(found) if found.config.owner() == Some(owner) => {
                self.podman(["image", "rm", image])?.success().map(drop)
            }
            Some(_) => Err(not_ours(image)),
        }
    }

    fn start(&self, name: &str, shares: &[Share]) -> Result<()> {
        // Podman follows symbolic links again at every start.
        let sources = sources::Sources::open(shares)?;
        self.podman(["start", name])?.success()?;
        let checked = self.container(name).and_then(|found| {
            let pid = found.map(|found| found.state.pid);
            let pid = pid.filter(|pid| *pid != 0).ok_or_else(|| {
                EnvironmentError::Runtime(format!("{name} stopped right after its start"))
            })?;
            exposure::refuse(exposure::of_process(pid, shares)?)?;
            sources.compare(pid)
        });
        if checked.is_err() {
            // What was found matters more than a stop that fails.
            let _ = self.stop(name);
        }
        checked
    }

    fn stop(&self, name: &str) -> Result<()> {
        self.podman(["stop", "--time=0", name])?.success().map(drop)
    }

    fn execute(&self, name: &str, program: &Program) -> Result<Finished> {
        // An interruption of Scud from the terminal must not reach a package manager's connection
        // in the middle of a change. The program in the container goes on in any case.
        self.podman_apart(exec_arguments(name, program, &[]))?
            .finished()
    }

    fn attach(&self, name: &str, program: &Program, streams: Streams) -> Result<Child> {
        let (options, input): (&[&str], _) = match streams {
            Streams::Output => (&[], Stdio::null()),
            Streams::InputAndOutput => (&["--interactive"], Stdio::inherit()),
            Streams::Terminal => (&["--interactive", "--tty"], Stdio::inherit()),
        };
        self.command(true)
            .args(exec_arguments(name, program, options))
            .stdin(input)
            .spawn()
            .map_err(|error| not_started(&error))
    }

    fn sockets(&self, name: &str) -> Result<OwnedFd> {
        let pid = self.container(name)?.map(|found| found.state.pid);
        let pid = pid.filter(|pid| *pid != 0);
        let pid = pid.ok_or_else(|| EnvironmentError::Runtime(format!("{name} does not run")))?;
        exposure::sockets(pid).map_err(|error| {
            EnvironmentError::DisplayUnavailable(format!("its root has no place for it: {error}"))
        })
    }

    fn processes(&self, name: &str) -> Result<Vec<String>> {
        // Podman reads this from outside, so it adds no process.
        let text = self.podman(["top", name, "pid", "state", "comm"])?;
        text.success()?
            .lines()
            .skip(1)
            .filter_map(|line| {
                let mut words = line.split_whitespace();
                match (words.next(), words.next(), words.next()) {
                    (Some("1"), _, _) | (_, Some("Z"), _) => None,
                    (Some(_), Some(_), Some(program)) => Some(Ok(program.to_owned())),
                    _ => Some(Err(EnvironmentError::Runtime(format!(
                        "its list of processes is not understood: {line}"
                    )))),
                }
            })
            .collect()
    }

    fn find(&self, name: &str, variable: &str) -> Result<Vec<(u32, bool)>> {
        let text = self.podman(["top", name, "hpid", "state"])?.success()?;
        let numbers = text.lines().skip(1).filter_map(|line| {
            let mut words = line.split_whitespace();
            match (words.next(), words.next()) {
                // Podman has no number for one that ended and that nobody waited for.
                (Some("?"), Some("Z")) => None,
                (number, _) => Some(number.unwrap_or_default().parse()),
            }
        });
        let numbers: Vec<u32> = numbers
            .collect::<std::result::Result<_, _>>()
            .map_err(|_| {
                EnvironmentError::Runtime("its list of processes is not understood".to_owned())
            })?;
        // The variables of another user of the root can only be read in the root's user namespace.
        // This `grep` is the one of the machine.
        let file = |number: &u32| format!("/proc/{number}/environ");
        let fixed = "unshare /usr/bin/grep --files-with-matches --no-messages --null-data";
        let fixed = fixed
            .split(' ')
            .chain(["--line-regexp", "--fixed-strings", "--", variable]);
        let files = numbers.iter().map(file);
        let found = self
            .podman(fixed.map(str::to_owned).chain(files))?
            .finished()?;
        if found.code > 2 {
            return Err(EnvironmentError::Runtime(found.stderr));
        }
        Ok(numbers
            .iter()
            .map(|number| {
                (
                    *number,
                    found.stdout.lines().any(|line| line == file(number)),
                )
            })
            .collect())
    }

    fn state(&self, name: &str) -> Result<String> {
        let found = self.container(name)?;
        Ok(found.map_or_else(|| "absent".to_owned(), |found| found.state.status))
    }

    fn remove(&self, name: &str, owner: &str) -> Result<()> {
        self.remove_with(name, owner, &[])
    }

    fn discard(&self, name: &str, owner: &str) -> Result<()> {
        self.remove_with(name, owner, &["--force", "--time=0"])
    }

    fn abandoned(&self, owner: &str) -> Result<Vec<String>> {
        let label = format!("label={OWNER_LABEL}={owner}");
        let names = self.podman([
            "ps",
            "--all",
            "--filter",
            &label,
            // Longer than Scud uses a container that is not a root.
            "--filter=until=10m",
            "--format={{.Names}}",
        ])?;
        Ok(names.success()?.lines().map(str::to_owned).collect())
    }

    fn remove_volume(&self, name: &str, owner: &str) -> Result<()> {
        match self.volume_owner(name)? {
            None => Ok(()),
            Some(found) if found.as_deref() == Some(owner) => {
                self.podman(["volume", "rm", name])?.success().map(drop)
            }
            Some(_) => Err(not_ours(name)),
        }
    }
}
