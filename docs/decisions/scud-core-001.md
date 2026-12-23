# SCUD-CORE-001: crate layout and command contract

**Decided with the first Rust workspace**, for [SCUD-NAT-002](https://github.com/Astraive/Scud/issues/24) and its child tickets. It does not choose how Scud talks to pacman; [SCUD-NAT-001](scud-nat-001.md) does.

## Where the documents disagree

| Topic | Sources | Choice |
| --- | --- | --- |
| Crates | The [package architecture](../architecture/package-management-architecture.md#20-rust-implementation-and-project-structure) lists 13 crates and the [environment architecture](../architecture/environment-architecture.md#15-implementation-structure) lists 8. Both say to split only when it helps. | Four crates: `crates/scud-core`, `crates/scud-cli`, `crates/scud-store`, which keeps Scud's own records, and `crates/scud-catalog`, which [reads other distributions' package lists](scud-cat-001.md) and alone needs to unpack and parse them. There is no `scud-api`, because the core types are the contract and have one frontend. Add a crate from the lists when code needs its own dependencies, privileges or build. |
| Adapters | `adapters/<tool>/` in the package architecture, one `scud-backends` crate in the earlier naming examples. | `adapters/<tool>/`, one crate each, named `scud-adapter-<tool>`. An adapter's native libraries then stay out of every other build. |
| Runtimes | `runtimes/<name>/` and a `scud-runtime` crate in the environment architecture. | Both. `crates/scud-runtime` decides which images are allowed and in which order a root is built, checked and published. `runtimes/oci-podman` only does what Podman can do. The order can then be tested with failures that Podman does not produce on demand. |
| Installed packages | `scud list --installed` in the architecture, `scud list-installed` in the naming examples. | `scud list`. It has nothing else to list, so a required flag would add nothing. |
| Errors | `Conflict` has its own exit code in the architecture. SCUD-CORE-009 names six outcomes without it. | A conflict exits as `rejected` and has its own diagnostic code. A backend failure gets a seventh status, `failed`. |

## Contract

- **One path for every frontend.** `Router` applies source policy, binds the target and checks the capability before it calls an adapter. A frontend cannot skip a step, and an adapter never sees a refused request.
- **The backend is the authority for environments.** It reports ID, owner, generation and sources. Settings only choose among them, so a settings file cannot invent a target. `Target` has no public constructor.
- **Adapters return typed failures.** Anything an adapter does not recognize is `Unknown`, which ends as `failed`. Only an explicit statement from the backend counts as unchanged. A native state is shown only if it looks like a plain code, so log lines and paths do not leak.
- **`apply` takes only an authorized plan.** The type needs a current plan, an approval of its ID and evidence for every file, and nothing else can make one. See [SCUD-NAT-005](scud-nat-005.md).
- **Contract version.** JSON results use schema version 1 and settings files use schema 1, independently. Both may still change without a migration until a release.

## Synthetic adapter

`adapters/synthetic` answers from a JSON fixture and records every call. Its `scud-synthetic` binary runs the same command line as `scud` for tests that need a process. The `scud` binary does not link it, so test data can never appear as real packages. It says nothing about any real package manager.

## Build inputs

- Rust 1.97.0, pinned in `rust-toolchain.toml`. `Cargo.lock` is committed and every check uses `--locked`.
- Runtime libraries: `clap`, `flate2` (package lists), `httpdate` (dates in them), `roxmltree` (RPM's lists), `rustix` (the terminal's width and the user), `serde`, `serde_json`, `sha2`, `tempfile` (private directories for pacman), `thiserror` and `toml`, with unused default features off. Tests also use `jsonschema`.
- `scud --version` names the Git revision. Any other build, such as an archive unpacked inside a packaging repository, reads `SCUD_REVISION` or says `unknown`.
