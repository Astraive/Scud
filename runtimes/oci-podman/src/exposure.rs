//! What a container has of the host although nobody asked for it.

use scud_core::EnvironmentError;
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

/// Prints four things about the first process, with a separator between them.
const LOOK: &str = r"set -e
cat /proc/1/status; printf '\036'; ls /dev; printf '\036'
cat /proc/1/environ; printf '\036'; cat /proc/1/mountinfo";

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

pub fn is_project(mount: &Mount) -> bool {
    mount.r#type == "bind" && mount.destination.starts_with("/projects/")
}

/// What its first process really has. Podman does not report everything that it adds, such as a
/// device, a variable or a mount from `mounts.conf`.
pub fn from_inside(
    shared: &[&str],
    run: impl Fn(&[&str]) -> Result<String>,
) -> Result<Vec<String>> {
    // These are programs of the image, which was approved by its digest.
    let text = run(&["/usr/bin/sh", "-c", LOOK])?;
    let [status, devices, environ, mountinfo] = text.split('\u{1e}').collect::<Vec<_>>()[..] else {
        return Err(EnvironmentError::Runtime(
            "the container does not say what it has".to_owned(),
        ));
    };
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
    let mounts: String = mountinfo
        .lines()
        .filter_map(|line| line.split(' ').nth(4))
        .filter(|path| {
            let own = |place: &&str| {
                let below = path.strip_prefix(*place);
                below.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
            };
            !OWN_MOUNTS.iter().any(&own)
        })
        .map(|path| path.to_owned() + "\n")
        .collect();
    unexpected(&mounts, &[&MOUNTS[..], shared].concat(), "mounts at");
    Ok(exposed)
}
