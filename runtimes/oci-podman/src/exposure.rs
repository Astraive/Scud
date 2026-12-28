//! What a container has of the host although nobody asked for it.

use std::{
    fs, io,
    os::fd::OwnedFd,
    thread,
    time::{Duration, Instant},
};

use rustix::{
    fs::{Dir, Mode, OFlags, ResolveFlags, mkdirat, open, openat, openat2},
    io::Errno,
};
use scud_core::{EnvironmentError, Share};
use scud_runtime::Container;

use crate::{Inspected, Mount, Result};

/// Podman's own default for a container without privileges. Their numbers are those of the
/// kernel, which prints them as a mask.
const CAPABILITIES: [(&str, u32); 11] = [
    ("CAP_CHOWN", 0),
    ("CAP_DAC_OVERRIDE", 1),
    ("CAP_FOWNER", 3),
    ("CAP_FSETID", 4),
    ("CAP_KILL", 5),
    ("CAP_SETGID", 6),
    ("CAP_SETUID", 7),
    ("CAP_SETPCAP", 8),
    ("CAP_NET_BIND_SERVICE", 10),
    ("CAP_SYS_CHROOT", 18),
    ("CAP_SETFCAP", 31),
];

/// What every container has in `/dev`. None of it leads to a device of the machine.
const DEVICES: [&str; 16] = [
    "console", "core", "fd", "full", "mqueue", "null", "ptmx", "pts", "random", "shm", "stderr",
    "stdin", "stdout", "tty", "urandom", "zero",
];

/// The variables that Podman and the approved images set.
const VARIABLES: [&str; 5] = ["PATH", "HOME", "HOSTNAME", "TERM", "container"];

/// Kali's image sets this too. With any other value it would be the user's own.
const LANGUAGE: &str = "LANG=C.UTF-8";

/// Files that Podman writes for the container and mounts into it.
const MOUNTS: [&str; 6] = [
    "/",
    "/home",
    "/etc/hosts",
    "/etc/hostname",
    "/etc/resolv.conf",
    "/run/.containerenv",
];

/// The parts of a container that are the kernel's or its own. `/dev` is looked at on its own.
const OWN_MOUNTS: [&str; 3] = ["/proc", "/sys", "/dev"];

/// What Scud lets every container start. A distribution can hand it to another program, so this is
/// only the end of the command line.
const FIRST: &[u8] = b"/usr/bin/sleep\0infinity\0";

/// How long the runtime may need to replace itself with the first program.
const PATIENCE: Duration = Duration::from_secs(10);

pub fn refuse(exposed: Vec<String>) -> Result<()> {
    match exposed.is_empty() {
        true => Ok(()),
        false => Err(EnvironmentError::Runtime(format!(
            "Podman's settings on this machine give the container {}",
            exposed.join(", ")
        ))),
    }
}

/// What Podman says about a container that was just created.
pub fn from_outside(found: &Inspected, asked: &Container) -> Vec<String> {
    let host = &found.host_config;
    let mut exposed = Vec::new();
    for (is_exposed, what) in [
        (host.privileged, "all privileges"),
        (!host.devices.is_empty(), "devices of the host"),
        (host.network_mode == "host", "the host's network"),
        (host.pid_mode == "host", "the host's processes"),
        (host.ipc_mode == "host", "the host's shared memory"),
        (host.uts_mode == "host", "the host's name"),
    ] {
        if is_exposed {
            exposed.push(what.to_owned());
        }
    }
    let known = |name: &str| CAPABILITIES.iter().any(|(known, _)| *known == name);
    let additional = found.bounding_caps.iter().filter(|name| !known(name));
    exposed.extend(additional.map(|name| format!("the capability {name}")));
    let unexpected = found.mounts.iter().filter(|mount| {
        let is_home = mount.r#type == "volume"
            && mount.destination == "/home"
            && mount.name.as_deref() == asked.home;
        let is_shared = is_project(mount)
            && asked.shares.iter().any(|share| {
                share.source == mount.source
                    && share.target == mount.destination
                    && share.read_only != mount.writable
            });
        !is_home && !is_shared
    });
    exposed.extend(unexpected.map(|mount| format!("a mount at {}", mount.destination)));
    exposed
}

fn is_project(mount: &Mount) -> bool {
    mount.r#type == "bind" && mount.destination.starts_with("/projects/")
}

/// What its first process really has. Podman does not report everything that it adds, such as a
/// device, a variable or a mount from `mounts.conf`.
///
/// The kernel of the machine answers this and no program of the root, because whoever had been in
/// the root could have replaced that one.
pub fn of_process(pid: u32, shares: &[Share]) -> Result<Vec<String>> {
    let read = |file: &str| {
        let text = fs::read(format!("/proc/{pid}/{file}")).map_err(|error| {
            EnvironmentError::Runtime(format!("its first process cannot be looked at: {error}"))
        })?;
        Ok(String::from_utf8_lossy(&text).into_owned())
    };
    let started = Instant::now();
    while !read("cmdline")?.as_bytes().ends_with(FIRST) {
        if started.elapsed() > PATIENCE {
            return Err(EnvironmentError::Runtime(
                "its first process is not the one that Scud asked for".to_owned(),
            ));
        }
        thread::sleep(Duration::from_millis(10));
    }
    let devices = names(pid, "dev").map_err(|error| {
        EnvironmentError::Runtime(format!("its devices cannot be looked at: {error}"))
    })?;
    found(
        &read("status")?,
        &devices,
        &read("environ")?,
        &read("mountinfo")?,
        shares,
    )
}

/// The names in a directory of a container, one on each line.
fn names(pid: u32, directory: &str) -> io::Result<String> {
    let mut names = String::new();
    let flags = OFlags::RDONLY | OFlags::DIRECTORY;
    for entry in Dir::new(open_inside(pid, directory, flags)?)? {
        let name = entry?.file_name().to_string_lossy().into_owned();
        if ![".", ".."].contains(&name.as_str()) {
            names += &(name + "\n");
        }
    }
    Ok(names)
}

/// Opens something as the first process of a container sees it. No link of the container leads
/// out of it.
pub fn open_inside(pid: u32, path: &str, flags: OFlags) -> io::Result<OwnedFd> {
    let root = open(
        format!("/proc/{pid}/root"),
        OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    let inside = ResolveFlags::IN_ROOT | ResolveFlags::NO_MAGICLINKS;
    let flags = flags | OFlags::CLOEXEC;
    Ok(openat2(root, path, flags, Mode::empty(), inside)?)
}

/// The place of the sockets of X servers, seen as the first process of a container does.
pub fn sockets(pid: u32) -> io::Result<OwnedFd> {
    const NAME: &str = ".X11-unix";
    let flags = OFlags::PATH | OFlags::DIRECTORY;
    let parent = open_inside(pid, "/tmp", flags)?;
    match mkdirat(&parent, NAME, Mode::from_raw_mode(0o755)) {
        Ok(()) | Err(Errno::EXIST) => {}
        Err(error) => return Err(error.into()),
    }
    let flags = flags | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    Ok(openat(&parent, NAME, flags, Mode::empty())?)
}

fn found(
    status: &str,
    devices: &str,
    environ: &str,
    mountinfo: &str,
    shares: &[Share],
) -> Result<Vec<String>> {
    let mut exposed = Vec::new();
    let field = |name: &str| {
        let value = status.lines().find_map(|line| line.strip_prefix(name));
        value.map(str::trim).unwrap_or_default()
    };
    if field("Seccomp:") != "2" {
        exposed.push("system calls without a filter".to_owned());
    }
    if field("NoNewPrivs:") != "1" {
        exposed.push("ways to more privileges".to_owned());
    }
    let allowed = CAPABILITIES
        .iter()
        .fold(0_u64, |mask, (_, bit)| mask | 1 << bit);
    match u64::from_str_radix(field("CapBnd:"), 16) {
        Ok(mask) if mask & !allowed == 0 => {}
        _ => exposed.push(format!("the capabilities {}", field("CapBnd:"))),
    }
    let mut unexpected = |found: &str, known: &[&str], what: &str| {
        let more: Vec<_> = found.lines().filter(|one| !known.contains(one)).collect();
        if !more.is_empty() {
            exposed.push(format!("{what} {}", more.join(" ")));
        }
    };
    unexpected(devices, &DEVICES, "in /dev");
    // Values can be secrets, so only the names get into a message.
    let variables: String = environ
        .split_terminator('\0')
        .filter(|variable| *variable != LANGUAGE)
        .map(|variable| variable.split('=').next().unwrap_or_default().to_owned() + "\n")
        .collect();
    unexpected(&variables, &VARIABLES, "the variables");
    let mounts: Vec<_> = mountinfo
        .lines()
        .filter_map(|line| line.split(' ').nth(4))
        .filter(|path| !OWN_MOUNTS.iter().any(|own| is_in(path, own)))
        .collect();
    let below = |path: &&str| {
        let mut shares = shares.iter();
        shares.any(|share| *path != share.target && is_in(path, &share.target))
    };
    let (below, mounts): (Vec<&str>, Vec<_>) = mounts.into_iter().partition(below);
    if !below.is_empty() {
        return Err(EnvironmentError::ShareRefused(vec![format!(
            "something else is mounted below a shared directory, at {}",
            below.join(" ")
        )]));
    }
    let shared = shares.iter().map(|share| share.target.as_str());
    let known: Vec<_> = MOUNTS.into_iter().chain(shared).collect();
    unexpected(&(mounts.join("\n") + "\n"), &known, "mounts at");
    Ok(exposed)
}

fn is_in(path: &str, place: &str) -> bool {
    let rest = path.strip_prefix(place);
    rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}
