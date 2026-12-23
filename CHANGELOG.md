# Scud Changelog

## Unreleased

- Established the repository and published the initial design documentation.
- Added the Rust workspace with a read-only `scud` command line, versioned settings and JSON results.
- Added `scud search`, `scud info` and `scud list` for the native packages of an Arch system, read through pacman 7 without changing anything. `scud list` keeps a dated record and shows what changed outside Scud.
- Added `scud env`, which checks whether a machine can hold environments of other distributions, and creates, rebuilds, renames and removes Ubuntu 24.04 environments in rootless Podman 4.9 or 6.2. Nothing can be started or installed in them through Scud yet.

No software releases have shipped.
