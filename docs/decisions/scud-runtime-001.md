# SCUD-RUNTIME-001: Podman's command line, without root

**Decision: environments run in rootless Podman through its command line, on Podman 4.9 and 6.2 only.** Any other release is reported as unqualified and Scud creates nothing on it. This record also covers SCUD-ROOT-002 and SCUD-RUNTIME-002 to SCUD-RUNTIME-004. The [receipt](../../tests/receipts/scud-root-002.md) has the measurements. It was written by Claude; the review by a maintainer is still open.

## What was compared

| | Command line with JSON | Local API (`libpod` over a socket), from its documentation |
| --- | --- | --- |
| Needs | The `podman` program | A service that listens on a socket. It did not on either machine. Starting it changes the user's session. |
| Machine-readable | `info`, `image inspect`, `container inspect` and `volume inspect` print JSON. `exists` answers with exit codes 0 and 1. | Every answer |
| Create, start, run, stop, remove | All of them, with an exit code and a message | All of them. Running a program needs an upgraded connection. |
| Version | `podman --version` | A versioned path, `/v4.9.3/libpod` |
| Library | None | An HTTP client over Unix sockets, or a binding for each major version |
| Identity checks on images | Podman's own, before it stores an image | The same |

Both gave the same version, rootless mode and storage, and the same ID, digests and platform for the approved image, on both machines. The other rows of the API column were not run. The command line needs nothing that has to be switched on first, so a machine is not changed to be examined. Scud never uses its text output, except the version, and the answers of programs inside a root.

| Release | Where it was measured |
| --- | --- |
| 4.9.3 | Ubuntu 24.04, a GitHub `ubuntu-24.04` runner |
| 6.2.1 | Arch Linux of 2026-12-15, a KVM guest on such a runner |

On both, the adapter's tests build, store and replace a root with `crun` and with `runc`. Podman takes `crun` where it finds both, and a machine with Docker's packages can have only `runc`.

Patch releases of 4.9 and 6.2 count as the same interface. An answer without an expected field is an error, so a difference stops Scud instead of misleading it.

## What a machine needs

`scud env doctor` measures each of these and has one code for each that is missing. It changes no setting and creates no container; the first time that a user runs Podman, Podman itself creates its empty directories. Podman is started with the user's own rights, never through `sudo` or anything like it.

| Code | Measured |
| --- | --- |
| `runtime-as-root` | The user is root. Its containers would have root's rights, so Podman is not even asked. |
| `architecture-unqualified` | Something other than x86_64 |
| `runtime-missing`, `runtime-unusable` | `podman` cannot be started or gives no understandable answer |
| `runtime-version-unqualified` | Neither 4.9 nor 6.2 |
| `runtime-not-rootless` | Podman would work as root or on another machine |
| `user-namespace-unavailable` | Podman cannot enter a user namespace |
| `id-mapping-too-small` | Fewer than 65,536 user or group IDs in `/proc/self/uid_map` and `gid_map`, read **inside** the namespace, not from `/etc/subuid` |
| `cgroups-unqualified` | Anything but cgroups v2 |
| `oci-runtime-unqualified` | Podman starts containers with something other than `crun` or `runc` |
| `storage-driver-unqualified` | Something other than `overlay` on a file system that names file types |
| `storage-filesystem-unqualified` | Something other than ext4 or Btrfs under Podman's storage |
| `storage-bytes-low`, `storage-inodes-low` | Less than 2 GiB or room for less than 50,000 more files. Files run out on their own, also with much space left. Btrfs has no such limit. |

The report also says what kind of machine it is about: physical, virtual or a container, and with which technology. **A result from a virtual machine is evidence for that virtual machine only.** That a machine is ready is not yet proof that a container works there; only `scud env doctor --cycle` creates one, looks at it and removes it. If it is killed, the container stays until the next `--cycle`, at least ten minutes later.

## Not supported

Docker, a remote Podman, a rootful Podman, network file systems, XFS and other architectures. XFS and aarch64 may well work, but nobody has tried them with Scud.
