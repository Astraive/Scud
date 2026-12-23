//! Whether a container has the directories that were meant.
//!
//! A path is only a name. A program that may write above a shared directory can put a symbolic
//! link in its place, and Podman follows it at the next start. So the directory is opened before
//! the start, and what the container has must be that same one.

use std::{io, os::fd::OwnedFd};

use rustix::fs::{CWD, Mode, OFlags, ResolveFlags, fstat, openat2};
use scud_core::{EnvironmentError, Share};

use crate::{Result, exposure::open_inside};

/// The open directories. As long as they are open, nothing else gets their numbers.
pub struct Sources<'s>(Vec<(&'s Share, OwnedFd)>);

impl<'s> Sources<'s> {
    /// Fails if a source is gone, or if a symbolic link is on the way to it by now.
    pub fn open(shares: &'s [Share]) -> Result<Self> {
        let flags = OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC;
        let (mut found, mut problems) = (Vec::new(), Vec::new());
        for share in shares {
            let direct = ResolveFlags::NO_SYMLINKS;
            match openat2(CWD, &share.source, flags, Mode::empty(), direct) {
                Ok(directory) => found.push((share, directory)),
                Err(error) => problems.push(format!(
                    "{} is not the directory that was shared any more: {}",
                    share.source,
                    io::Error::from(error)
                )),
            }
        }
        match problems.is_empty() {
            true => Ok(Self(found)),
            false => Err(EnvironmentError::ShareRefused(problems)),
        }
    }

    /// Fails unless the container with this first process has just these directories.
    pub fn compare(&self, pid: u32) -> Result<()> {
        let mut problems = Vec::new();
        for (share, directory) in &self.0 {
            let is_same = || -> io::Result<bool> {
                let inside = open_inside(pid, &share.target, OFlags::PATH | OFlags::DIRECTORY)?;
                let (meant, given) = (fstat(directory)?, fstat(inside)?);
                Ok((meant.st_dev, meant.st_ino) == (given.st_dev, given.st_ino))
            };
            if !is_same().unwrap_or_default() {
                problems.push(format!(
                    "{} was exchanged while the root started",
                    share.source
                ));
            }
        }
        match problems.is_empty() {
            true => Ok(()),
            false => Err(EnvironmentError::ShareRefused(problems)),
        }
    }
}
