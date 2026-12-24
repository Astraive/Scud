//! Which packages only make sense on the host.
//!
//! The root of an environment runs on the host's kernel and is never booted. A kernel, a driver or
//! a boot loader could be installed in it and would do nothing there, or worse, look as if it did.

use std::fmt;

use serde::{Deserialize, Serialize};

/// A part of the machine that one system owns, and that is the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HostComponent {
    Kernel,
    Driver,
    Firmware,
    Boot,
}

impl fmt::Display for HostComponent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Kernel => "a kernel, and environments run on the one of the host",
            Self::Driver => "a driver, which has to be made for the host's kernel",
            Self::Firmware => "firmware, which the host's kernel loads",
            Self::Boot => "a part of the way in which the host starts",
        })
    }
}

/// The names in Arch, Debian, Fedora, Kali, openSUSE and Ubuntu, where `*` stands for any characters. Kernel
/// headers are not among them: they are files for a compiler.
const NAMES: [(HostComponent, &[&str]); 4] = [
    (
        HostComponent::Kernel,
        &[
            "linux",
            "linux-lts",
            "linux-zen",
            "linux-hardened",
            "linux-rt",
            "linux-image-*",
            "linux-modules-*",
            "linux-generic",
            "linux-generic-*",
            "linux-virtual*",
            "linux-lowlatency*",
            "kernel",
            "kernel-core",
            "kernel-default*",
            "kernel-modules*",
            "kernel-preempt*",
            "kernel-rt*",
            "kernel-uki-*",
        ],
    ),
    (
        HostComponent::Driver,
        &[
            "dkms",
            "*-dkms",
            "akmods",
            "akmod-*",
            "kmod-*",
            "*-kmp-*",
            "nvidia-driver*",
            "nvidia-kernel-*",
            "xserver-xorg-video-*",
            "xorg-x11-drv-*",
        ],
    ),
    (
        HostComponent::Firmware,
        &[
            "linux-firmware*",
            "firmware-*",
            "kernel-firmware*",
            "intel-microcode",
            "amd64-microcode",
            "microcode_ctl",
            "intel-ucode",
            "amd-ucode*",
            "ucode-*",
        ],
    ),
    (
        HostComponent::Boot,
        &[
            "grub",
            "grub-*",
            "grub2-*",
            "shim",
            "shim-*",
            "systemd-boot*",
            "efibootmgr",
            "refind",
            "dracut",
            "dracut-*",
            "initramfs-tools*",
            "mkinitcpio*",
            "plymouth*",
        ],
    ),
];

/// Fedora calls the library of the utility `kmod` as it calls drivers.
const LIBRARIES: [&str; 2] = ["kmod-libs", "kmod-devel"];

impl HostComponent {
    /// What a package of this name would be. `None` for everything that an environment can hold.
    pub fn of(package: &str) -> Option<Self> {
        if LIBRARIES.contains(&package) {
            return None;
        }
        let fits = |pattern: &&str| match pattern.split('*').collect::<Vec<_>>()[..] {
            [name] => package == name,
            [start, end] => {
                let rest = package.strip_prefix(start);
                rest.is_some_and(|rest| rest.ends_with(end))
            }
            // Between two stars, as in `*-kmp-*`.
            [_, middle, ..] => package.contains(middle),
            [] => false,
        };
        let mut names = NAMES.iter();
        let (component, _) = names.find(|(_, names)| names.iter().any(fits))?;
        Some(*component)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utilities_stay_and_parts_of_the_machine_do_not() {
        for utility in [
            "jq",
            "kmod",
            "kmod-libs",
            "kmod-devel",
            "linux-headers-amd64",
            "linux-libc-dev",
            "kernel-headers",
            "util-linux",
            "vim-enhanced",
            "libgrubby",
            "firmware",
        ] {
            assert_eq!(HostComponent::of(utility), None, "{utility}");
        }
        for (name, component) in [
            ("linux", HostComponent::Kernel),
            ("linux-image-amd64", HostComponent::Kernel),
            ("kernel-core", HostComponent::Kernel),
            ("v4l2loopback-dkms", HostComponent::Driver),
            ("akmod-nvidia", HostComponent::Driver),
            ("kmod-nvidia", HostComponent::Driver),
            ("nvidia-gfxG06-kmp-default", HostComponent::Driver),
            ("kernel-default", HostComponent::Kernel),
            ("linux-virtual-hwe-24.04", HostComponent::Kernel),
            ("kernel-firmware-iwlwifi", HostComponent::Firmware),
            ("microcode_ctl", HostComponent::Firmware),
            ("grub-efi-amd64", HostComponent::Boot),
            ("initramfs-tools-core", HostComponent::Boot),
        ] {
            assert_eq!(HostComponent::of(name), Some(component), "{name}");
        }
    }
}
