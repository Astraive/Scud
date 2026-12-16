# SCUD-LAB-001: disposable Arch host and Ubuntu guest

**Decision proposed, not approved.** [Issue #10](https://github.com/Astraive/Scud/issues/10) is the target-selection part of [SCUD-FEAS-001](https://github.com/Astraive/Scud/issues/6). Keep both experiments blocked until the reviewer records approval for the exact pair and the prepared host. This is an [existing-tool proof](../architecture/environment-architecture.md#16-proof-of-concept), not an implementation of Scud.

## Candidate inputs

Use a fresh, disposable x86-64 Arch VM as the **host** of a rootless Ubuntu container. The machine running the VM is not the host whose package inventory we compare. A differently configured Linux machine cannot substitute for this target.

| Identity | Pinned candidate | What it establishes |
| --- | --- | --- |
| Host image | [Arch Boxes build v20261215.640028](https://geo.mirror.pkgbuild.com/images/v20261215.640028/), `Arch-Linux-x86_64-cloudimg-20261215.640028.qcow2` | Arch Linux, x86_64; pacman owns the native inventory. |
| Host SHA-256 | `3de1de012f79d1a1f7b06be245563f37074f02502361016419e3dcb35e64cb29` | Digest of the immutable QCOW2 file, not its writable overlay. Before use, independently confirm this candidate Arch Boxes primary key and verify the detached signature: `1B9A16984A4E8CB448712D2AE0B78BF4326C6F8F`. |
| Guest source | [Official Ubuntu image](https://hub.docker.com/_/ubuntu), `docker.io/library/ubuntu:24.04` | Discovery only. The tag can change. |
| Guest OCI index | `sha256:b70dd3c4c01054b2d52f59986b17a9b070612a0a8eee1bc8a8dde885bd120e18` | The index must identify the exact Linux amd64 manifest below. |
| Guest runtime reference | `docker.io/library/ubuntu@sha256:2cdbdced2e493da98397988c0b9d4da21e8d4e4294a9bda51ee17d2df95e246a` | Ubuntu 24.04, linux/amd64. APT and dpkg operate only inside this guest. |

These are **candidate Arch package versions**, not measurements from a running VM: [pacman](https://archlinux.org/packages/core/x86_64/pacman/) `7.1.0.r9.g54d9411-4`, [Podman](https://archlinux.org/packages/extra/x86_64/podman/) `6.2.1-1`, [Distrobox](https://archlinux.org/packages/extra/any/distrobox/) `1.8.2.6-1`. Arch rolls forward. If a coherent setup resolves different versions, record the new set and repeat review. Do not force these versions individually.

## Conditions for a run

1. **Reset reference:** Keep the verified Arch file read-only. Start from a new run-owned overlay with no personal home, credentials or production storage. Record its ID and backing digest. Never reuse a previous experiment's overlay as a baseline.
2. **Tool-preparation cutoff:** Finish all native setup, including GUI tools if applicable. Verify rootless Podman and record the actual package and runtime versions, kernel, repository snapshot, session scope and UTC cutoff. The capture must precede the first guest operation. A later host change invalidates the comparison.
3. **Baseline owner:** The named lab operator captures `LC_ALL=C pacman -Q | LC_ALL=C sort`. Verify both commands succeeded. Keep the raw inventory, its SHA-256 and the native `jq` resolution (including absence) with the test receipt. Freeze a clean post-tool reset point, record its ID and verify this inventory after each restore.
4. **Run boundary:** CLI and GUI need separate run IDs and test-owned exports. Neither may inherit a personal session. The GUI also needs an approved display session. Distrobox desktop and home integration share resources; they are not isolation guarantees. Record guest release and dpkg inventory before and after APT. Compare the host inventory and native command again after the operation and after removing only run-owned resources. See the [M0 criteria](../project/management/delivery/acceptance-gates.md#m0-separate-inventories-and-transparent-launch).
5. **Review:** Record the approved host and guest digests, actual tools, named operator, cutoff, reset point, sharing policy, reviewer, date and authorization scope before running. A tag alone, platform mismatch, unavailable artifact, digest mismatch or unreviewed target blocks **both** experiments. Retain an earlier decision if a later review supersedes it.

The pair and baseline owner are **pending approval**: no authorization for the operator, test window or image pair is recorded here. A measured cutoff, inventory and post-tool reset ID are **not available** because the proposed VM has not been prepared for these tests. The [identity receipt](../../tests/receipts/scud-lab-001.md) proves only what was resolved. Selection does not permit setup, guest execution or gate closure.
