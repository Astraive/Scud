//! The roots of other distributions: which images they may start from, how they are built,
//! checked, made visible and removed.
//!
//! A [`Runtime`] holds the roots. [`Environments`] decides, in this order: the image has to be
//! approved, the machine has to be able to hold a root, the root is recorded, built, looked at
//! from inside, and only then becomes the one that its name stands for.

mod checkpoint;
mod display;
mod entries;
mod environments;
mod exec;
mod guest;
mod image;
mod roots;
mod session;
mod share;

use environments::random_digits;

pub use checkpoint::{Checkpoints, Taken};
pub use display::Display;
pub use environments::{Built, Environments, Leftover, Order, Removed, mapped_ids, prove};
pub use exec::{Ended, Job};
pub use guest::{PackageManager, dnf};
pub use image::{ApprovedImage, ApprovedImages};

pub use roots::{Changed, Progress, Root, Roots, malformed, unknown};
pub use session::Session;
pub use share::Sharing;

use std::{os::fd::OwnedFd, process::Child};

use scud_core::{BackendId, BaseImage, EnvironmentError, ImageDigest, RuntimeReport, Share};

type Result<T> = std::result::Result<T, EnvironmentError>;

/// One container that Scud is about to create.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Container<'a> {
    pub name: &'a str,
    /// What Scud writes on it, so that it later removes only its own.
    pub owner: &'a str,
    pub image: RootImage<'a>,
    /// The volume that holds `/home`.
    pub home: Option<&'a str>,
    /// The directories of the user that the root sees. There is nothing else from outside.
    pub shares: &'a [Share],
}

/// What a container starts from. It is always one exact content and never a name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RootImage<'a> {
    Approved(&'a BaseImage),
    /// What [`Runtime::store`] returned for the same owner.
    Checkpoint(&'a ImageDigest),
}

/// What storing the writable part of a container would take.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cost {
    pub bytes: u64,
    /// What there is too little of, for people.
    pub problems: Vec<String>,
}

/// A program inside a started root. It runs as root there, which is the user outside.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program<'a> {
    pub arguments: Vec<&'a str>,
    pub directory: &'a str,
    /// What it gets besides the image's own variables. Nothing of the caller's environment is
    /// passed on by itself.
    pub variables: Vec<(&'a str, &'a str)>,
}

impl<'a> Program<'a> {
    /// A program whose answer Scud reads.
    pub fn new(arguments: impl IntoIterator<Item = &'a str>) -> Self {
        Self {
            arguments: arguments.into_iter().collect(),
            directory: "/",
            variables: vec![("LC_ALL", "C")],
        }
    }

    pub fn with(mut self, name: &'a str, value: &'a str) -> Self {
        self.variables.push((name, value));
        self
    }
}

/// How a program ended, and what it printed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finished {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

/// Which of the caller's streams a program gets. It always has the output and error streams.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Streams {
    /// It reads nothing.
    Output,
    InputAndOutput,
    /// The runtime allocates a terminal inside and connects it to the caller's.
    Terminal,
}

/// What holds roots. It never asks for more privileges than the user has.
pub trait Runtime: Sync {
    fn backend(&self) -> BackendId;

    /// What this user can do on this machine right now. It creates no image, container or volume.
    fn probe(&self) -> RuntimeReport;

    /// Gets the image by its digest and makes sure that it is that one. It starts nothing.
    fn acquire(&self, image: &BaseImage, progress: &mut dyn FnMut(&str)) -> Result<()>;

    /// Creates a stopped container and returns its ID. It has to be exactly what was asked for:
    /// unprivileged, with nothing of the host in it.
    fn create(&self, container: &Container) -> Result<String>;

    /// What [`store`](Self::store) would take, and whether there is room for it.
    fn measure(&self, name: &str) -> Result<Cost>;

    /// Stores a stopped container as an image with this name and owner, without its volumes and
    /// the directories of the user. All of it is on the disk when this returns.
    fn store(&self, name: &str, owner: &str, image: &str) -> Result<ImageDigest>;

    /// Whether an image of this owner with exactly this content is here.
    fn holds(&self, image: &ImageDigest, owner: &str) -> Result<bool>;

    /// Removes a stored image if it exists and has this owner.
    fn remove_image(&self, image: &str, owner: &str) -> Result<()>;

    /// Starts it, and stops it again if anything of the host can be reached from inside but these
    /// shares. Each of them has to be the directory at its source, with no symbolic link on the
    /// way to it, because a program can have put one there since the last start.
    fn start(&self, name: &str, shares: &[Share]) -> Result<()>;

    fn stop(&self, name: &str) -> Result<()>;

    /// Runs a program inside a started container to its end. An error means that the runtime
    /// could not start it.
    fn execute(&self, name: &str, program: &Program) -> Result<Finished>;

    /// Like [`execute`](Self::execute), for a question that has to succeed. Returns what the
    /// program printed.
    fn run(&self, name: &str, command: &[&str]) -> Result<String> {
        let finished = self.execute(name, &Program::new(command.iter().copied()))?;
        if finished.code == 0 {
            return Ok(finished.stdout);
        }
        let last = finished
            .stderr
            .lines()
            .rfind(|line| !line.trim().is_empty());
        Err(EnvironmentError::Runtime(format!(
            "`{}` ended with {}: {}",
            command.join(" "),
            finished.code,
            last.unwrap_or("it gave no reason")
        )))
    }

    /// Starts a program inside a started container and connects it to the streams of this process.
    /// The returned process ends with the program's own exit code.
    fn attach(&self, name: &str, program: &Program, streams: Streams) -> Result<Child>;

    /// The directory in a started container where X11 programs look for the socket of a screen. It
    /// is made if it is missing, and no link of the container leads out of it.
    fn sockets(&self, name: &str) -> Result<OwnedFd>;

    /// The names of the programs that run in a started container, without the one that only keeps
    /// it alive. Programs that ended and that nobody waited for do not count.
    fn processes(&self, name: &str) -> Result<Vec<String>>;

    /// The number that every process in a started container has on this machine, and whether it was
    /// started with this variable, as in `NAME=value`. No program of the container answers this.
    fn find(&self, name: &str, variable: &str) -> Result<Vec<(u32, bool)>>;

    /// The runtime's own word for the container's state, or `absent`. It waits while the container
    /// is being stored.
    fn state(&self, name: &str) -> Result<String>;

    /// Removes a container if it exists and has this owner. The runtime itself refuses one that
    /// has processes, so that nobody can start it between a look at it and its removal.
    fn remove(&self, name: &str, owner: &str) -> Result<()>;

    /// Like [`remove`](Self::remove), but also ends its processes. Only for a root that never was
    /// finished.
    fn discard(&self, name: &str, owner: &str) -> Result<()>;

    /// The containers with this owner that are older than any command could still need them.
    fn abandoned(&self, owner: &str) -> Result<Vec<String>>;

    /// Removes a volume if it exists and has this owner.
    fn remove_volume(&self, name: &str, owner: &str) -> Result<()>;
}
