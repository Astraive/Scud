# SCUD-TXN-003 and SCUD-TXN-004: receipt for checkpoints and the way back

Decision: [checkpoints](../../docs/decisions/scud-txn-003.md) · Issues [#230](https://github.com/Astraive/Scud/issues/230), [#231](https://github.com/Astraive/Scud/issues/231) · **2026-12-25 UTC**

## Inputs

| Field | Value |
| --- | --- |
| Runner | Scud at `94f74d72`, [Podman 4.9.3](https://github.com/Astraive/Scud/actions/runs/51834908453/job/160252148661) on GitHub's `ubuntu-24.04` machine |
| Arch VM | Scud at `94f74d72`, [Podman 6.2.1, crun 1.31](https://github.com/Astraive/Scud/actions/runs/51834908453/job/160252148410) in a **KVM guest** on a GitHub runner, Linux 7.3.8, from the image and package snapshot of [target.json](../proof/target.json) |
| Roots | From the approved images in [images.json](../../crates/scud-runtime/images.json). On the runner Ubuntu 24.04, Debian 13, Kali 2026.4 and Fedora 45, in the VM Ubuntu. Each shares one directory of its user. |
| What was old in them | Packages that the pinned image has in an older version than the archive. In Ubuntu, Debian and Kali also a package `hello` 1.0 that the test makes, and in Fedora one package of the first repository that has an update. |
| Reviewer | Self-check by the author, Claude. Independent review happens on the pull request. |

[recovery.py](../foreign-root/recovery.py) runs the real `scud`. The packages of a root are read with `dpkg-query` or `rpm`, and a checkpoint with `podman image mount`, `podman image inspect` and a container that the test itself makes of it. What is marked **fixture** ran in [the rollback tests](../../crates/scud-cli/tests/rollback/mod.rs) or [the store tests](../../crates/scud-store/tests/environments.rs), with a stand-in for the runtime and the package manager.

## Observations

| Criterion | Observed |
| --- | --- |
| #230, 1 | The preview had `/home` and `/projects/shared-…` as left out, and a size. After the update the receipt named the only checkpoint. A container made from it listed the packages of before, byte for byte as the root had. In all four distributions. |
| #230, 2 | In the mounted checkpoint were `/opt/marker` and `/root/marker`. In `/home` there was no file of the test, only the directory that Ubuntu's image has there, and no file below `/projects`. |
| #230, 3 | `checkpoint-failed` with a `sleep` in the root, with 512 MiB left on the disk, and with a full `/var/tmp` while Podman stored 300 MiB. Each time the packages were the same, the environment `ready`, and neither the record nor Podman had anything of it. |
| #230, 3 | Scud was killed while `podman commit` ran. The record had a checkpoint that was not finished, `scud rollback` refused it with `checkpoint-unfinished`, and `scud reconcile` removed it. Podman had gone on after the kill and also had no image of it. In the VM the same with the power cut. Fixture: a kill at each of five steps. |
| #230, 3 | `--no-checkpoint` updated, and the receipt has `declined`. |
| #230, 4 | VM: `sudo scud install tree` had `native-host` in the preview and in the receipt. The user's record and Podman's images were the same as before. |
| #231, 1 | After the update and `scud rollback`, the package manager listed exactly the packages of before, `cat` ran, the environment was `ready` in generation 2, and `/home` had a file that was written after the update. A file in `/opt` from after the update was only in the old root. In all four distributions. |
| #231, 2 | Scud and the root were killed while dpkg worked: `libc6` was `half-installed` on the runner and `half-configured` in the VM, and the environment `needs-repair`. In the VM the power was cut, and `libdb5.3t64` had lost its install reason. After `podman rm --force` the preview said that nobody can read the packages. Each time the rollback gave the packages of before. |
| #231, 3 | Scud was killed when Podman had the new container. The generation was `provisioning`, the current one was the old one, and the next rollback removed what was left and succeeded. Fixture: a kill at each of four steps, and another inventory, which is `guest-mismatch`. |
| #231, 4 | `rollback-of-host` for the native operation, `no-checkpoint` for an installation in a root, `checkpoint-missing` after `podman image rm`. No generation was added. |
| Exports | `jq` was exported and then missing in the restored root. `scud exports` said that there is another root, and starting the command ended with 125. |
| Data | `/home` was emptied, and the next root did not put the files of its image there. The volume was still there after `env remove`. |
| Older record | Fixture: a file that Scud wrote before this change was read, not changed by looking, written as format 2 with the next change, and kept byte for byte beside it. |
| Host | The packages, repositories and keys of the host were the same after each round trip. |

## Later runs, 2026-12-27

The review of the pull request found that Podman 4.9 with `runc` refused every later root, because Scud mounted `/home` with `nocopy`. It also found that one checkpoint that cannot be removed kept all older ones.

| Statement | Where | Observed |
| --- | --- | --- |
| A machine that has only `runc` | [Runner](https://github.com/Astraive/Scud/actions/runs/52088045827/job/161060016713) at `b34f264a`, Podman 4.9.3, runc 1.5.3. The test takes `crun` away for this part. | `scud env doctor` had no problem. Update, rollback, the checkpoint of the user and the emptied `/home` were as above with `crun`. |
| A second and a third root with each OCI runtime | [Podman 4.9.3](https://github.com/Astraive/Scud/actions/runs/52089507368/job/161064709800) with crun 1.14.1 and runc 1.5.3, and [Podman 6.2.1](https://github.com/Astraive/Scud/actions/runs/52089507368/job/161064709793) in the KVM guest with crun 1.31 and runc 1.6.0, at `1c6490de`, which contains this change | A rebuild and a root from a checkpoint started, and an emptied `/home` stayed empty (`every_qualified_oci_runtime_starts_a_later_root`). |
| A checkpoint of a restored root | The first run above | Made after the way back in Ubuntu, Debian, Kali and Fedora, and removed again. |
| A checkpoint that cannot be removed | Fixture: `a_checkpoint_that_cannot_be_removed_is_reported_and_keeps_no_other` | Three updates later there were that one and the newest. Each result had the warning `cleanup-failed` with its ID. When the checkpoint of an update failed too, the result named that first. |

## Time and room

| Root | Packages updated | Writable layer | Preview and update with checkpoint | Rollback |
| --- | --- | --- | --- | --- |
| Ubuntu, runner | 7 | 55 MiB | 43 s | 4.2 s |
| Ubuntu, VM | 7 | 55 MiB | 35 s | 3.4 s |
| Debian | 1 | 21 MiB | 31 s | 3.8 s |
| Kali | 1 | 34 MiB | 29 s | 3.5 s |
| Fedora | 84 | 985 MiB | 52 s | 2.8 s |

One run each. Fedora's layer has the downloaded packages of the update, because its preview needs them.

Together with [the commands for every root](scud-txn-006.md), at `dfe6c2d9`, the same checks passed again on [the runner](https://github.com/Astraive/Scud/actions/runs/51850201029/job/160301070434) and in [the Arch VM](https://github.com/Astraive/Scud/actions/runs/51850201029/job/160301070413).

## Not run

- A physical computer, aarch64, another file system than those of the two machines, and a disk whose own cache is lost with the power. The end of QEMU stands in for the power cut.
- A disk that fills up while the package manager works, and a lost network. Those belong to SCUD-TXN-002.
- Power cuts with Debian, Kali and Fedora.
