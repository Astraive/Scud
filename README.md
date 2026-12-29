# Scud — Universal package engine

One package interface for Linux: the packages of the host through its own package manager, and those of other distributions in environments of their own. Each root keeps exactly one package manager.

> **Pre-release, version 0.0.0.** There is no release and no package, so you build Scud yourself. It was only tested on x86_64 in disposable Arch roots, in virtual machines and on CI runners, never on a physical computer. Commands and formats can change at any time.

## What works today

- **The packages of an Arch host**, through its own pacman 7: search, information, list, installation, removal and an update of the whole system.
- **Environments** with Ubuntu 24.04, Debian 13, Fedora 45 or Kali 2026.4 in rootless Podman 4.9 or 6.2. Each has its own package manager and libraries, and sees none of your files unless you share a directory.
- **Sources of other distributions.** After you approve the keys, Scud searches their signed package lists beside the native ones. A package from an APT source is installed in an environment that fits.
- **Exports.** A program of an environment gets a command or a menu entry on the host. [The reference](docs/reference/command-line.md#commands-and-desktop-entries-of-the-host) says for which environments and programs.
- **Updates of everything.** `scud update --all` goes through your environments and the host, each with its own plan and result. Changing the host takes root. An environment is kept as a checkpoint first, and `scud rollback <operation>` goes back to it. The host has no such way back.
- **Repair.** `scud doctor` says what needs attention, and `scud repair` finishes what an interrupted change left behind, after showing its plan.
- **Records.** You see the exact plan before anything changes. Afterwards Scud checks the result, keeps a history and says who asked for a package.

[Try it](docs/try-scud.md) step by step, or read the [command line reference](docs/reference/command-line.md) with everything that `main` does.

```sh
cargo build --locked --bin scud
```

| Example | What it needs first |
| --- | --- |
| `scud search jq` | pacman 7, or an approved source |
| `scud install jq --dry-run` | pacman 7. It only shows the plan. |
| `scud install jq` | The same, and root |
| `scud env doctor` | Nothing. It says what is missing for environments. |
| `scud env create play --distro ubuntu --release 24.04` | Podman, as an ordinary user |
| `scud sources refresh --env play` | The environment `play` |
| `scud install jq --env play` | The package lists of `play` |
| `scud update --all` | An ordinary user updates their environments, and root updates the host. |
| `scud doctor` | Nothing |
| `scud install ubuntu-updates:jq` | A configured and approved source with this ID, and an environment that fits |
| `scud export jq --env play` | `jq` installed in `play` |

## Not there yet

- Releases, packages and an installer
- AUR, COPR, Flatpak, Nix, AppImage and source builds
- Environments of openSUSE, Alpine, Gentoo and Void
- Installing from an RPM source, and Fedora as a source. A Fedora environment installs from its own repositories.
- Sound and graphics acceleration. Programs with windows only work on an X11 screen.
- A way back for the packages of the host, and cleaning of caches
- Portable manifests and locks, and package requests from [Ferox](https://github.com/Astraive/Ferox) profiles
- Other architectures than x86_64

The architecture pages describe these as a proposed design: [environments](docs/architecture/environment-architecture.md) and [package management](docs/architecture/package-management-architecture.md). They go much further than the code.

## Boundary

Ferox is to call Scud for the packages of a profile and to coordinate system snapshots. Scud does not own Ferox's kernel policy, installer, fleet orchestration or desktop customization. Other distributions should be able to use Scud without replacing their package manager.

## Repository Guide

- [Documentation index](docs/README.md)
- [Project management](docs/project/management/README.md)
- [Contributing](CONTRIBUTING.md)
- [Support](SUPPORT.md)
- [Security policy](SECURITY.md)
- [License](LICENSE)
