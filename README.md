# Scud — Universal package engine

> Planning baseline. Proposed components, workflows, and command examples are not statements of delivered functionality.

**Status:** Name and role agreed; standalone operation outside Ferox is a proposed design direction. CLI: `scud`.

## Product vision

A unified package orchestration layer across Linux ecosystems. Preserve native tools, repository trust, dependency metadata, and environment-specific libraries. Provide coherent search, install, update, removal and rollback workflows.

## Target ecosystem adapters

| Ecosystem | Native mechanism |
| --- | --- |
| Arch / BlackArch | pacman / libalpm, AUR build workflows |
| Debian / Ubuntu / Kali | apt / dpkg |
| Fedora | DNF / RPM, COPR |
| openSUSE | zypper / RPM, OBS |
| Alpine | apk |
| Gentoo | Portage |
| Void | xbps |
| Nix | Nix store and Nixpkgs |
| Flatpak | Flatpak / Flathub |
| AppImage | Portable application integration |
| Source | Reproducible source builds |

## Responsibilities

Package discovery and normalized metadata; source selection; dependency resolution delegated to ecosystem-native solvers; package provenance and signatures; isolated execution environments; application export; per-environment locks, receipts and rollback; shared cache management; profile package requests; a consistent CLI/API. Never let competing managers overwrite the same host root. Separate native host packages from foreign environments.

## Example CLI (proposed)

```bash
scud install rust
scud install aur:hyprland
scud install debian:nginx
scud install fedora:blender
scud search --all
scud update --all
```

## Integration boundary

Ferox calls Scud for profile package transactions and coordinates system snapshots. Scud should not own Ferox-specific kernel policy, installer, fleet orchestration or desktop customization. Other distributions should be able to opt into Scud without replacing their native package manager. Rust is the proposed implementation language.

## Engineering specifications

[Environment architecture](docs/architecture/environment-architecture.md) — Environment and execution architecture: 20 sections, 6,333 words, 7 Mermaid diagrams.

[Package management architecture](docs/architecture/package-management-architecture.md) — Universal package management architecture: 24 sections, 9,083 words, 9 Mermaid diagrams.

Both specifications are proposed implementation designs. The central invariant is one native package authority per root, with foreign applications retaining their own compatible userlands.

## Repository Guide

- [Documentation index](docs/README.md)
- [Project management](docs/project/management/README.md)
- [Contributing](CONTRIBUTING.md)
- [Support](SUPPORT.md)
- [Security policy](SECURITY.md)
- [License](LICENSE)
