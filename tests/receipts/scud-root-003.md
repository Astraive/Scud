# SCUD-ROOT-003: receipt for building a root

[Decision](../../docs/decisions/scud-root-003.md) · Issues [#80](https://github.com/Astraive/Scud/issues/80), [#81](https://github.com/Astraive/Scud/issues/81), [#82](https://github.com/Astraive/Scud/issues/82), [#83](https://github.com/Astraive/Scud/issues/83), [#84](https://github.com/Astraive/Scud/issues/84), [#85](https://github.com/Astraive/Scud/issues/85) · **2026-12-23 UTC**

## Inputs

| Field | Value |
| --- | --- |
| Revision under test | `b066837fb2c09838927ca3ee18170c782c65cb1f` |
| Runner | [Podman 4.9.3](https://github.com/Astraive/Scud/actions/runs/51272856952/job/158381592860) with crun 1.14.1, overlay on ext4, on GitHub's `ubuntu-24.04` machine, itself a Microsoft virtual machine |
| Arch VM | [Podman 6.2.1](https://github.com/Astraive/Scud/actions/runs/51272856952/job/158381592520) with crun 1.31, overlay on Btrfs, Linux 7.3.8.arch1-1, in a **KVM guest** on such a runner, from the image and package snapshot of [target.json](../proof/target.json), SHA-256 `ab5d5db47a3d5b869e40ad6523baa19bfe99a8e8b3c640715f7bd53e6bf4da3e` |
| Approved images | [images.json](../../crates/scud-runtime/images.json), SHA-256 `39a1f9f90a3e14aa6cb685fbe9a37814ec694e4f09b58783354167257d884ad0` |
| Counterexample | [impostor.json](../../runtimes/oci-podman/tests/fixtures/impostor.json): the real Debian 12 image by digest, presented as Ubuntu 24.04 |
| Reviewer | Self-check by the author, Claude. Independent review happens on the pull request. |

[podman.rs](../../runtimes/oci-podman/tests/podman.rs) runs the adapter against the real Podman on both machines. [environments.rs](../../crates/scud-cli/tests/environments.rs) uses a stand-in that can fail or stop at any step. [lifecycle.py](../foreign-root/lifecycle.py) runs the real `scud`.

## Observations

| Ticket | Expected | Observed |
| --- | --- | --- |
| ROOT-003 | The report names origin, release, architecture, digest and generation. | `docker.io/library/ubuntu`, 24.04, x86_64, both digests and generation 1, in the result of `scud env create` |
| ROOT-003 | A wrong release, a missing digest or an unsuitable machine is refused before anything is prepared. | `image-not-approved`, a list that does not load, and the machine's own codes; no record and no call to build: [environments.rs](../../crates/scud-cli/tests/environments.rs), `only_an_approved_image_reaches_the_runtime` and `a_machine_that_is_not_ready_allocates_nothing` |
| ROOT-003 | Repositories, keys and data stay in the guest. | The only mount is the volume at `/home`. `apt-get update` in the root accepted Ubuntu's signed lists, and refused them with `NO_PUBKEY` without the keyring **in the root**. The host's `/etc/apt`, `/etc/pacman.d`, `/usr/share/keyrings` and package database were unchanged. |
| ROOT-003 | The user's settings give the root nothing of the host. | A `containers.conf` with a device, capabilities, no system call filter, the shell's environment, a mount and four namespaces of the host changed nothing. When Podman was made to follow it, each of these ten settings was refused by name, and so was a `mounts.conf`: [podman.rs](../../runtimes/oci-podman/tests/podman.rs), `the_settings_of_the_user_give_a_container_nothing`, on both machines |
| ROOT-003 | A root with processes is not removed. | Podman refused a running and a paused container without `--force`, on both machines; `scud env remove` said `environment-not-ready`. A start after Scud's own look at it was played with the stand-in: `a_root_that_is_started_at_the_last_moment_is_not_removed` |
| BOOT-001 | Only the requested architecture supplies the digest. | One list, two digests: `each_architecture_has_its_own_digest_and_a_tag_has_no_say`. The registry's list has exactly these entries: run_host.py, `pins` |
| BOOT-001 | A tag that moved does not change the approved digest. | On the day of the run `ubuntu:24.04` led to `sha256:541f4bc68ba6…`, not to the approved `sha256:b70dd3c4c010…`. Both machines still built the root from the approved image. |
| BOOT-002 | Only the matching origin and digest get in. | `image-mismatch` for a digest that the list does not have, and an error for the same digests from another origin: [podman.rs](../../runtimes/oci-podman/tests/podman.rs), `another_digest_or_owner_is_refused` |
| BOOT-002 | A cached image does not replace a decision. | `ubuntu:22.04` was in Podman's storage and was refused with `image-not-approved`; nothing was allocated: [lifecycle.py](../foreign-root/lifecycle.py), `unapproved` |
| BOOT-003 | The same request has one allocation. | Two commands at once: one container, one environment: [podman.rs](../../runtimes/oci-podman/tests/podman.rs), `the_same_request_twice_makes_one_container` |
| BOOT-003 | A failure retires the allocation and publishes nothing. | After a failure at each of five steps, and after `SIGKILL` while Podman already had the container and the volume: state `failed`, nothing left, the other environment untouched: [environments.rs](../../crates/scud-cli/tests/environments.rs) and [lifecycle.py](../foreign-root/lifecycle.py), `killed` |
| BOOT-004 | The identity is observed independently. | Ubuntu 24.04, amd64, APT 2.8.4, dpkg 1.22.6, two repositories, the keyring's SHA-256 and 92 packages, equal to what `podman exec` returned |
| BOOT-004 | APT does not make it Ubuntu. | The real Debian 12 image: `its distribution is debian instead of ubuntu`; the container and volume were removed: [podman.rs](../../runtimes/oci-podman/tests/podman.rs), `debian_with_apt_does_not_pass_for_ubuntu` |
| BOOT-005 | Readers see no root or a complete one. | During one real creation, 1064 reads on the runner and 1209 in the VM: unknown name, `provisioning` without a current generation, or `ready` with guest and packages |
| BOOT-005 | An interrupted promotion leaves no half-readable name. | 12 processes killed while they promoted without pause, with three readers each, and a cut-off temporary file: every read was complete: [environments.rs](../../crates/scud-store/tests/environments.rs), `readers_see_one_complete_generation_whenever_the_writer_dies` |

## Review record

| Field | Value |
| --- | --- |
| Reference | `docker.io/library/ubuntu:24.04`, list `sha256:b70dd3c4c01054b2d52f59986b17a9b070612a0a8eee1bc8a8dde885bd120e18` |
| Platform identity | linux/amd64, `sha256:2cdbdced2e493da98397988c0b9d4da21e8d4e4294a9bda51ee17d2df95e246a` |
| Trust | Approved by digest in the program. No signature of the publisher is claimed. |
| Staging generation | 1: `provisioning`, then `ready` |

## Cleanup

`scud env remove --yes` removed both generations of the environment as its preview had listed them. The volume stayed until `podman volume rm`. No container or volume with Scud's mark was left.

## Not run

- **A root on aarch64:** not run. Its digest and its repositories were read from the registry and the image. The doctor reports the architecture as unqualified.
- **A publisher's signature on the image:** not run. Docker Hub offers none that Podman checks.
- **Installing a package in the root through Scud:** not part of these tickets.
