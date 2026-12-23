//! The roots of other distributions: which images they may start from, how they are built,
//! checked, made visible and removed.
//!
//! A [`Runtime`] holds the roots. [`Environments`] decides, in this order: the image has to be
//! approved, the machine has to be able to hold a root, the root is recorded, built, looked at
//! from inside, and only then becomes the one that its name stands for.

mod environments;
mod guest;
mod image;

pub use environments::{Built, Environments, Leftover, Order, Removed, mapped_ids, prove};
pub use image::{ApprovedImage, ApprovedImages};

use scud_core::{BackendId, BaseImage, EnvironmentError, RuntimeReport};

type Result<T> = std::result::Result<T, EnvironmentError>;

/// One container that Scud is about to create.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Container<'a> {
    pub name: &'a str,
    /// What Scud writes on it, so that it later removes only its own.
    pub owner: &'a str,
    pub image: &'a BaseImage,
    /// The volume that holds `/home`. It is the only thing from outside that the root sees.
    pub home: Option<&'a str>,
}

/// What holds roots. It never asks for more privileges than the user has.
pub trait Runtime {
    fn backend(&self) -> BackendId;

    /// What this user can do on this machine right now. It creates no image, container or volume.
    fn probe(&self) -> RuntimeReport;

    /// Gets the image by its digest and makes sure that it is that one. It starts nothing.
    fn acquire(&self, image: &BaseImage, progress: &mut dyn FnMut(&str)) -> Result<()>;

    /// Creates a stopped container and returns its ID. It has to be exactly what was asked for:
    /// unprivileged, with nothing of the host in it.
    fn create(&self, container: &Container) -> Result<String>;

    /// Starts it, and stops it again if something of the host can be reached from inside.
    fn start(&self, name: &str) -> Result<()>;

    fn stop(&self, name: &str) -> Result<()>;

    /// Runs a program inside a started container and returns what it printed.
    fn run(&self, name: &str, command: &[&str]) -> Result<String>;

    /// The runtime's own word for the container's state, or `absent`.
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
