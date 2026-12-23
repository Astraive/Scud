//! Packages that are about the machine and not about a root.

use std::fmt;

use serde::{Deserialize, Serialize};

/// The part of the host that a package changes. A root shares the host's kernel and never boots,
/// so such a package is useless there, and misleading at best.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HostPart {
    Kernel,
    Driver,
    Firmware,
    BootLoader,
}

impl fmt::Display for HostPart {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Kernel => "kernel",
            Self::Driver => "drivers",
            Self::Firmware => "firmware",
            Self::BootLoader => "boot loader",
        })
    }
}

/// The names that Debian, Ubuntu, Fedora and openSUSE give to such packages. `*` stands for any
/// text. A tool that only works with images or devices, such as `grub-common`, is none of them.
const NAMES: [(HostPart, &[&str]); 4] = [
    (
        HostPart::Kernel,
        &[
            "linux-image-*",
            "linux-headers-*",
            "linux-modules-*",
            "linux-generic*",
            "linux-virtual*",
            "linux-lowlatency*",
            "kernel",
            "kernel-core",
            "kernel-default*",
            "kernel-devel*",
            "kernel-modules*",
            "kernel-preempt*",
            "kernel-rt*",
        ],
    ),
    (
        HostPart::Driver,
        &[
            "dkms",
            "*-dkms",
            "nvidia-dkms-*",
            "nvidia-driver-*",
            "nvidia-kernel-*",
            "akmod-*",
            "kmod-*",
            "*-kmp-*",
        ],
    ),
    (
        HostPart::Firmware,
        &[
            "linux-firmware*",
            "firmware-*",
            "kernel-firmware*",
            "*-microcode",
            "microcode_ctl",
            "ucode-*",
        ],
    ),
    (
        HostPart::BootLoader,
        &[
            "grub-pc",
            "grub-efi*",
            "grub2",
            "grub2-*-efi*",
            "grub2-pc",
            "grub2-i386-pc",
            "shim",
            "shim-signed",
            "shim-x64",
            "systemd-boot*",
            "refind",
            "syslinux-efi",
            "extlinux",
        ],
    ),
];

/// Which part of the host a package changes. `None` for everything that runs in a root, and for
/// a package that has none of the known names.
pub fn host_part(package: &str) -> Option<HostPart> {
    let fits = |pattern: &&str| {
        let mut parts = pattern.split('*');
        let first = parts.next().unwrap_or_default();
        let Some(mut rest) = package.strip_prefix(first) else {
            return false;
        };
        let more: Vec<_> = parts.collect();
        let Some((last, middle)) = more.split_last() else {
            return rest.is_empty();
        };
        for part in middle {
            let Some((_, after)) = rest.split_once(part) else {
                return false;
            };
            rest = after;
        }
        rest.ends_with(last)
    };
    NAMES
        .iter()
        .find(|(_, patterns)| patterns.iter().any(fits))
        .map(|(part, _)| *part)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_is_told_from_a_part_of_the_machine() {
        for (name, part) in [
            ("linux-image-6.8.0-31-generic", HostPart::Kernel),
            ("linux-generic-hwe-24.04", HostPart::Kernel),
            ("kernel-default", HostPart::Kernel),
            ("virtualbox-dkms", HostPart::Driver),
            ("nvidia-gfxG06-kmp-default", HostPart::Driver),
            ("intel-microcode", HostPart::Firmware),
            ("kernel-firmware-iwlwifi", HostPart::Firmware),
            ("grub-efi-amd64-signed", HostPart::BootLoader),
            ("grub2-x86_64-efi", HostPart::BootLoader),
        ] {
            assert_eq!(host_part(name), Some(part), "{name}");
        }
        for name in [
            "jq",
            "linux-libc-dev",
            "linux-tools-common",
            "grub-common",
            "kernel-wedge",
            "kmod",
            "util-linux",
            "firmwared",
            "shimmer-themes",
        ] {
            assert_eq!(host_part(name), None, "{name}");
        }
    }
}
