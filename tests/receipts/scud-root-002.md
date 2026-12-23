# SCUD-ROOT-002: receipt for the rootless runtime

[Decision](../../docs/decisions/scud-runtime-001.md) · Issues [#79](https://github.com/Astraive/Scud/issues/79), [#120](https://github.com/Astraive/Scud/issues/120), [#121](https://github.com/Astraive/Scud/issues/121), [#122](https://github.com/Astraive/Scud/issues/122), [#123](https://github.com/Astraive/Scud/issues/123) · **2026-12-23 UTC**

## Inputs

| Field | Value |
| --- | --- |
| Revision under test | `b066837fb2c09838927ca3ee18170c782c65cb1f` |
| Runner | [Podman 4.9.3](https://github.com/Astraive/Scud/actions/runs/51272856952/job/158381592860) with crun 1.14.1, overlay on ext4, on GitHub's `ubuntu-24.04` machine, itself a Microsoft virtual machine |
| Arch VM | [Podman 6.2.1](https://github.com/Astraive/Scud/actions/runs/51272856952/job/158381592520) with crun 1.31, overlay on Btrfs, Linux 7.3.8.arch1-1, in a **KVM guest** on such a runner, from the image and package snapshot of [target.json](../proof/target.json), SHA-256 `ab5d5db47a3d5b869e40ad6523baa19bfe99a8e8b3c640715f7bd53e6bf4da3e` |
| Image | `docker.io/library/ubuntu@sha256:2cdbdced2e493da98397988c0b9d4da21e8d4e4294a9bda51ee17d2df95e246a`, linux/amd64. The container only runs `sleep` and `cat`. |
| Reviewer | Self-check by the author, Claude. Independent review happens on the pull request. |

Repeat with [run_host.py](../foreign-root/run_host.py) and [run_vm.py](../foreign-root/run_vm.py), as [foreign-roots.yml](../../.github/workflows/foreign-roots.yml) does. **Nothing here is evidence for a physical machine.** [SCUD-QA-M0](https://github.com/Astraive/Scud/issues/9) is still open; it is a decision of its own and nothing here anticipates it.

## Observations

| Ticket | Expected | Observed |
| --- | --- | --- |
| ROOT-002 | The probe names version, rootless mode, namespaces and storage. | All of them equal what `podman info`, `podman unshare` and `stat` say, on both machines: [lifecycle.py](../foreign-root/lifecycle.py), `doctor` |
| ROOT-002 | An unsupported host gets structured reasons. | One code for each of nine missing prerequisites, and one each for bytes and files: [replies.rs](../../runtimes/oci-podman/tests/replies.rs), `every_missing_prerequisite_has_its_own_code` and `few_inodes_block_a_store_with_many_bytes` |
| ROOT-002 | A guest of the QEMU emulator is labelled as one. | The Arch VM reports `virtual-machine` with `kvm`. Booted again without KVM it reports `virtual-machine` with `qemu`. |
| RUNTIME-001 | The interface has version and feature bounds. | Podman 4.9 and 6.2. The command line and an API service started for two questions gave the same version, rootless mode and storage, and the same ID, digests and platform for the approved image. The API's socket did not listen by itself on either machine. |
| RUNTIME-001 | An unknown revision is unqualified. | 5.8.0, 6.3.0, 6.2.0-rc1 and others: [replies.rs](../../runtimes/oci-podman/tests/replies.rs) and `only_tested_releases_are_qualified` in [probe.rs](../../runtimes/oci-podman/src/probe.rs) |
| RUNTIME-002 | Only demonstrated mappings are reported. | 65,537 user and group IDs, read in the namespace, and the same from inside a container |
| RUNTIME-002 | Without the prerequisite: unavailable, without elevated retry. | A user without subordinate IDs got `id-mapping-too-small` and the one ID that there is. `strace` saw every program that started; none was `sudo`, `su`, `pkexec`, `newuidmap` or similar. The kernel's settings were unchanged. |
| RUNTIME-003 | The store and its budget are named. | 92.9 GB and 18.4 million files on the runner; 19.6 GB without a limit on files in the VM; 2 GiB and 50,000 files are needed |
| RUNTIME-003 | Few inodes block a root although there are enough bytes. | `storage-inodes-low` on an ext4 disk with 8.0 GB and 4,068 files left. No record, image or container was made. |
| RUNTIME-004 | One cycle has a receipt for its exact runtime. | `created`, `running`, `exited`, `absent`, with the container's ID, the image digest and the mapping, on both |
| RUNTIME-004 | A booted VM alone is no evidence. | Without `--cycle` the report has `"cycle": null` and the text says that nothing shows a working container: [lifecycle.py](../foreign-root/lifecycle.py), and [environments.rs](../../crates/scud-cli/tests/environments.rs), `a_booted_machine_is_no_proof_that_a_container_works` |

## Review record

| Field | Runner | Arch VM |
| --- | --- | --- |
| Compatibility | Podman 4.9.3, qualified | Podman 6.2.1, qualified |
| OCI runtime | crun 1.14.1 | crun 1.31 |
| Mapping | 65,537 / 65,537 | 65,537 / 65,537 |
| Storage | overlay on `extfs` | overlay on `btrfs` |
| Unfulfilled prerequisites | none; `id-mapping-too-small` and `storage-inodes-low` for the two restricted users | none |

## Cleanup

Every container was removed and the runtime confirmed it. The runner and the VM's disk are thrown away; the VM's base image had the same digest afterwards.

## Not run

- **A physical machine:** not run. Retest with `scud env doctor --cycle` there.
- **XFS, network file systems, aarch64, other Podman releases:** not run, so they are reported as unqualified.
- **`runtime-as-root` and `architecture-unqualified`:** no automatic test. Both compare one value of the process itself.
- **A kernel that forbids user namespaces:** not run with a real Podman, because that means changing the machine's security settings. A stand-in plays its answer back.
