//! Whether there is room for a root where Podman keeps its images and containers.

use std::path::Path;

use rustix::{
    fs::{Mode, OFlags, open, statvfs, syncfs},
    io::Errno,
};
use scud_core::{RuntimeProblem, StorageReport};
use serde::Deserialize;

use crate::probe::problem;

/// An unpacked Ubuntu image is about 80 MB with 3,500 files. This leaves room for APT's package
/// lists and an ordinary set of packages.
const REQUIRED_BYTES: u64 = 2 << 30;
const REQUIRED_INODES: u64 = 50_000;

/// What has to be left beside a checkpoint, for the change of packages that follows.
const REQUIRED_BESIDE_CHECKPOINT: u64 = 1 << 30;

/// The file systems on which a root was really built, as Podman names them.
const QUALIFIED_FILESYSTEMS: [&str; 2] = ["extfs", "btrfs"];

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Store {
    graph_driver_name: String,
    graph_root: String,
    graph_status: GraphStatus,
}

#[derive(Deserialize)]
struct GraphStatus {
    #[serde(rename = "Backing Filesystem")]
    filesystem: Option<String>,
    #[serde(rename = "Supports d_type")]
    names_file_types: Option<String>,
}

/// Measures the place itself. Podman's own numbers do not cover the number of files.
pub fn examine(store: &Store) -> Result<StorageReport, RuntimeProblem> {
    let unusable = |error: Errno| {
        problem(
            "storage-unusable",
            format!("{} cannot be measured: {error}", store.graph_root),
        )
    };
    let room = statvfs(Path::new(&store.graph_root)).map_err(unusable)?;
    Ok(StorageReport {
        path: store.graph_root.clone(),
        driver: store.graph_driver_name.clone(),
        filesystem: store
            .graph_status
            .filesystem
            .clone()
            .unwrap_or_else(|| "unknown".to_owned()),
        available_bytes: room.f_bavail.saturating_mul(room.f_frsize),
        required_bytes: REQUIRED_BYTES,
        // Btrfs makes inodes as it needs them and reports none at all.
        available_inodes: (room.f_files > 0).then_some(room.f_favail),
        required_inodes: REQUIRED_INODES,
    })
}

/// The same place, with what a checkpoint of so many bytes needs. Podman writes the layer into a
/// temporary file first, which is on the same disk on most machines.
pub fn examine_for_checkpoint(store: &Store, bytes: u64) -> Result<StorageReport, RuntimeProblem> {
    Ok(StorageReport {
        required_bytes: bytes
            .saturating_mul(2)
            .saturating_add(REQUIRED_BESIDE_CHECKPOINT),
        ..examine(store)?
    })
}

/// Puts everything on the disk that Podman has written. Podman does not wait for that itself, and
/// after a power failure an image can have files without their contents.
pub fn synchronize(store: &Store) -> Result<(), Errno> {
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC;
    syncfs(open(Path::new(&store.graph_root), flags, Mode::empty())?)
}

pub fn problems(store: &Store, room: &StorageReport) -> Vec<RuntimeProblem> {
    let mut problems = Vec::new();
    if room.driver != "overlay" || store.graph_status.names_file_types.as_deref() != Some("true") {
        problems.push(problem(
            "storage-driver-unqualified",
            format!("Podman stores images with `{}`; only `overlay` on a file system that names file types was tested", room.driver),
        ));
    }
    if !QUALIFIED_FILESYSTEMS.contains(&room.filesystem.as_str()) {
        problems.push(problem(
            "storage-filesystem-unqualified",
            format!(
                "no root was tested on the file system `{}` of {}",
                room.filesystem, room.path
            ),
        ));
    }
    problems.extend(room_problems(room));
    problems
}

/// What there is too little of. Files run out independently of bytes.
pub fn room_problems(room: &StorageReport) -> Vec<RuntimeProblem> {
    let mut problems = Vec::new();
    if room.available_bytes < room.required_bytes {
        problems.push(problem(
            "storage-bytes-low",
            format!(
                "{} has {} bytes left, but {} are needed",
                room.path, room.available_bytes, room.required_bytes
            ),
        ));
    }
    if let Some(inodes) = room
        .available_inodes
        .filter(|left| *left < room.required_inodes)
    {
        problems.push(problem(
            "storage-inodes-low",
            format!(
                "{} has room for {inodes} more files, but {} are needed",
                room.path, room.required_inodes
            ),
        ));
    }
    problems
}
