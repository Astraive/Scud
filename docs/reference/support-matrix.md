# Support matrix

What Scud was tested with, and where. **Nothing has been released**, and "tested" means that every check of the named jobs passed on `main` at `c442c661`, not a promise. All jobs of [Arch root](https://github.com/Astraive/Scud/actions/runs/52298704728) and [Foreign roots](https://github.com/Astraive/Scud/actions/runs/52298704729) passed again at `33924f9d`. The cells of Debian and Kali about failures are from [Foreign roots](https://github.com/Astraive/Scud/actions/runs/52359283943) at `9a5804c0`, which has the same files as `main` at `cab5884d`, and those about a window of its own from [Export session](https://github.com/Astraive/Scud/actions/runs/52329406769/job/161844262984) at `d38924f5`. These are commits of [#248](https://github.com/Astraive/Scud/pull/248) and [#247](https://github.com/Astraive/Scud/pull/247), and the runs on `main` after their merges still have to be named here. The [gate reviews](../project/management/delivery/acceptance-gates.md#reviews) have the details and what is still open.

- **Tested**: the real package manager did it, and its own tools confirmed the result.
- **Limited**: tested with the limit that is named.
- **Not run**: the code may do it. Nobody has seen it.
- **No**: Scud refuses it or has no code for it.

Nothing was tested on a physical computer. Every virtual machine used KVM on a GitHub runner.

## Machines

| Machine | Native packages | Environments | Where |
| --- | --- | --- | --- |
| Arch Linux, x86_64, pacman 7.1, packages of 15 to 20 December 2026 | Tested | Tested with rootless Podman 6.2.1, crun 1.31, Btrfs | [Arch root](https://github.com/Astraive/Scud/actions/runs/52125357243/job/161185408103), [Arch VM](https://github.com/Astraive/Scud/actions/runs/52125357243/job/161185408312), [Podman in the VM](https://github.com/Astraive/Scud/actions/runs/52125357305/job/161204722667) |
| Ubuntu 24.04, x86_64 | No. Scud has no native backend there. | Tested with rootless Podman 4.9.3, crun 1.14.1, ext4. The way back also with runc 1.5.3. | [Runner](https://github.com/Astraive/Scud/actions/runs/52125357305/job/161204722651), [recovery](https://github.com/Astraive/Scud/actions/runs/52125357305/job/161204722690) |
| Another Arch-based distribution | Not run | Not run | |
| Another Linux on x86_64 with Podman 4.9 or 6.2 | No | Not run. [`scud env doctor`](../decisions/scud-runtime-001.md#what-a-machine-needs) says what is missing. | |
| aarch64 | Not run | No: `architecture-unqualified` | |
| Another Podman, rootful Podman, Docker | | No: `runtime-version-unqualified`, `runtime-not-rootless` or `runtime-missing` | |
| Podman's storage on XFS or a network file system | | No: `storage-filesystem-unqualified` | |
| SELinux | | Not run | |

## Packages

| Operation | Arch host | Ubuntu 24.04 | Debian 13 | Fedora 45 | Kali 2026.4 |
| --- | --- | --- | --- | --- | --- |
| Information and list | Tested | Tested | Tested | Tested | Tested |
| Search in its own lists | Tested | Not run | Not run | Not run | Not run |
| Install and remove | Tested | Tested | Tested | Tested | Tested |
| Update | Tested, always the whole system | Tested | Tested | Tested | Tested |
| `/home` kept after removal and rebuild | | Tested | Tested | Tested | Tested |
| Killed or interrupted change | Tested | Tested | Limited: the whole root stopped | Tested | Limited: the whole root stopped |
| Full disk, lost network | Tested | Limited: Podman's disk, not dpkg's | Not run | Limited: Podman's disk, not RPM's | Not run |
| Power cut during an update | Tested. After a kernel update the machine may need a rescue system first. | Tested | Tested | Tested | Tested |
| `scud repair` | Tested | Tested | Tested | Tested, [since then](../decisions/scud-qa-m5.md#after-the-review) also for a removal that was stopped in its last script | Tested |
| Checkpoint and `scud rollback` | No: the host has none | Tested | Tested | Tested | Tested |
| `scud update --all` | Tested with two environments | Tested | Limited: success beside a root without an approval | Tested | Limited: the same |
| Command on the host | No need | Tested | Not run | Tested | Not run |
| Menu entry on the host | No need | Limited: programs in a terminal, and with `--share display` those with a window of their own on X11. One of each was seen in an X11 session. | Not run | Limited: programs in a terminal. Started by a script, not seen in a session. | Not run |

Environments of any other distribution or release: No, `image-not-approved`. Kali ends with its next release, expected in March 2027, until somebody approves that one.

## Sources of other distributions

| Source | Search | Install |
| --- | --- | --- |
| Ubuntu 24.04 | Tested | Tested, into an environment with Ubuntu 24.04 |
| Debian, Kali | Not run | Not run |
| openSUSE Leap 15.6 | Tested | No |
| Fedora | No: its lists are not signed | No. A Fedora environment installs from its own repositories. |
| AUR, COPR, Flatpak, Nix, AppImage | No | No |

## Programs

| Kind | State |
| --- | --- |
| Commands, pipes, exit codes, interruptions | Tested |
| Programs in a terminal | Tested |
| Programs with a window of their own, on X11 | Limited: only with `--share display`. One GTK program of Ubuntu 24.04 was seen. [Every program in its environment](../decisions/scud-exp-001.md#programs-with-windows) can then do whatever you can do on the machine. |
| Wayland, sound, graphics acceleration | No |
| Services | No |
| Kernels, drivers, firmware, boot loaders in an environment | No, they belong to the host |

## Keeping this page true

Change a cell only with a green job of [Arch root](../../.github/workflows/arch-root.yml), [Foreign roots](../../.github/workflows/foreign-roots.yml) or [Export session](../../.github/workflows/export-session.yml) on `main`, and name its commit above. A new version of pacman, Podman or a distribution starts as Not run.
