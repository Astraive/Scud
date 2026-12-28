# SCUD-LAB-001: disposable Arch host and Ubuntu guest

**Approved on 2026-12-24 for one CLI run, which was made on 2026-12-25.** The [approved sheet](#2026-12-25-utc-approved-sheet) is at the end; the sections before it are kept as they were written. The graphical run on the same pair has [an approval of its own](scud-display-001.md). [Issue #10](https://github.com/Astraive/Scud/issues/10) is the target-selection part of [SCUD-FEAS-001](https://github.com/Astraive/Scud/issues/6). An experiment stays blocked until the owner approves the exact pair for it. This is an [existing-tool proof](../architecture/environment-architecture.md#16-proof-of-concept), not an implementation of Scud.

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

On 2026-12-16 UTC, the pair and baseline owner were **pending approval**: no authorization for the operator, test window or image pair was recorded. A measured cutoff, inventory and post-tool reset ID were **not available** at that point. The [identity receipt](../../tests/receipts/scud-lab-001.md) proves only what was resolved. Selection does not permit setup, guest execution or gate closure.

## 2026-12-17 UTC: preparation checkpoint, not run approval

The Arch image signature was verified against the independently obtained [Arch Boxes release key](https://gitlab.archlinux.org/archlinux/arch-boxes), and the named Ubuntu amd64 index, child manifest, configuration and layer matched the official registry digests. The OCI image was not executed and no publisher signature is claimed for it; signed Ubuntu APT metadata is a separate trust check.

| Prepared Arch baseline | Measured value |
| --- | --- |
| Baseline owner | Scud disposable lab setup operator (Sol 6.2 High); the operator and independent reviewer for either M0 run are not yet assigned here. |
| Native inventory | 185 pre-tool packages + 83 signature-verified additions from the 2026-12-15 Arch Linux Archive = 268; no upgrades or removals. |
| Tool and kernel versions | pacman `7.1.0.r9.g54d9411-4`, Podman `6.2.1-1`, Distrobox `1.8.2.6-1`, crun `1.31-1`, Linux `7.3.8.arch1-1`, Xorg `21.1.26-1`. These are package measurements, not rootless runtime checks. |
| Tool-preparation cutoff and inventory | `2026-12-17T07:21:21Z`; sorted post-tool inventory SHA-256 `f66e870f5687fd93d046f7371d922320f194eada533277c521c7249992edaccb`. |
| Reset reference | Read-only post-tool QCOW2 SHA-256 `96c712376d54ea42adced4082a13154e172b8460307cc52206a365a8e157f37e`, distinct from the vendor image and both diagnostic children. Verify the backing chain and reproduce the inventory on a fresh child before use. |

This baseline is **provisional**. Condition 2 is not met, because rootless Podman has not been verified in a normal session. Capture the cutoff, inventory and reset point again after any host change. The accountable baseline owner is also unconfirmed until the repository owner names one.

A synthetic non-root account mapped a real **native** X11 window in a direct-shell diagnostic. The subsequent unmasked stock-init VGA-only diagnostic did not reach a managed login or X11 session. A working display path is not rootless Podman, a Distrobox GUI application, or an M0 pass.

Signed offline Ubuntu APT media is a **candidate** only. Normal Distrobox bootstrap uses APT; first review file-only sources and reproduce dependency selection with Ubuntu APT `2.8.4ubuntu0.1` in the exact guest. Capture the guest baseline (G0) after normal bootstrap and before either app. The [preparation receipt](../../tests/receipts/scud-lab-001.md#2026-12-17-utc-preparation-observations) separates measured checkpoints, diagnostic observations and checks still blocked. A supported normal session, rootless checks and independently approved CLI and GUI windows are still required. The pinning and tag-only refusal rules above are unchanged.

## 2026-12-22 UTC: scripted rehearsals, still not approved

A [harness](../../tests/proof/run_proof.py) now prepares this host and rehearses the CLI run in a disposable VM on a GitHub-hosted runner. A rehearsal tests the harness. It is not either experiment, cannot count as a result of any issue that needs the approved pair, and says `rehearsal` in its record. Running rehearsals before approval relaxes the rule above that selection does not permit setup or guest execution; the owner has yet to [confirm that](scud-lab-001-approval.md#a-choice-that-the-owner-has-not-confirmed). The conditions above still block both experiments. The [proposed approval text](scud-lab-001-approval.md) names the exact values.

What changed from the 2026-12-17 candidate:

- **Rootless Podman** worked in a normal login, which closes the check that condition 2 was missing for this host. The [receipt](../../tests/receipts/scud-proof-cli-rehearsal.md) has the observation.
- **The baseline** is 209 packages without Xorg, because the CLI run needs no display. Each run builds and seals its own reset from pinned inputs, so the earlier private disk is no longer needed for the CLI run. A graphical run needs its own baseline.
- **Guest packages** come from the same signed Ubuntu snapshot of 2026-12-15, fetched online. The offline media, whose window lapsed, is not used.

The accountable baseline owner was still unnamed on that date.

## 2026-12-25 UTC: approved sheet

The sheet is [target.json](../../tests/proof/target.json). Its SHA-256 is the target ID `ab5d5db47a3d5b869e40ad6523baa19bfe99a8e8b3c640715f7bd53e6bf4da3e`, which [the approval](scud-lab-001-approval.md) names. Host and guest are separate entries, and each resolves without the other:

| Entry | Resolved by | Seen in [the approved run](https://github.com/Astraive/Scud/actions/runs/51797511505) |
| --- | --- | --- |
| Host | SHA-256 and signature of the image, then the hash of the prepared inventory | Good signature under the pinned primary key; the same SHA-256; 209 packages with the pinned inventory hash; pacman, Podman and Distrobox in the pinned versions |
| Guest | Digest of the linux/amd64 manifest. No tag is used. | Pulled by that digest; `/etc/os-release` says Ubuntu 24.04 |

**A tag alone still blocks both experiments.** Both harnesses check the sheet first. A guest given as `ubuntu:24.04` stops them with `the guest image is not pinned by digest`, while the host entry stays valid.

The cutoff, reset reference and baseline owner of the run are in the [review record](../../tests/receipts/scud-lab-001.md#review-record).

### Why this target

Written on 2026-12-25. The selection itself is older.

| Disposable target | Decision |
| --- | --- |
| Arch VM on a hosted runner, with the Ubuntu container inside it | **Selected.** The host uses pacman and the guest uses dpkg, so each package record shows which side it belongs to. The image and both package archives are dated and signed. Anyone with this repository can repeat the preparation, and the machine is gone after the job. |
| The hosted Ubuntu runner itself as the host | Rejected. dpkg would be the authority on both sides, and the runner's packages change with GitHub's image, which this repository cannot pin. |
| An Arch container on the runner as the host | Rejected. It has no kernel and no boot of its own, and Podman would run inside another container. That is not an ordinary host shell. |
| The private VM of 2026-12-17 | Not used. It never reached a managed login, and its disk is private, so nobody else could repeat a run. |
| A personal or other physical machine | Not considered. A personal machine is out of scope of [SCUD-FEAS-001](https://github.com/Astraive/Scud/issues/6), and no other one was proposed. |

Not available on the selected target: a physical screen and a real graphics card. The CLI run needs neither. The graphical run uses [a session inside the virtual machine](scud-display-001.md) instead.
