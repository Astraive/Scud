# SCUD-ROOT-010: receipt for what an environment can reach

[Decision](../../docs/decisions/scud-grant-001.md) · Issues [#109](https://github.com/Astraive/Scud/issues/109), [#110](https://github.com/Astraive/Scud/issues/110), [#111](https://github.com/Astraive/Scud/issues/111), [#112](https://github.com/Astraive/Scud/issues/112) · **2026-12-23 UTC**

## Inputs

| Field | Value |
| --- | --- |
| Revision under test | `afb0a1b725c460cfa6f6de0216613977125b0e78` |
| Runner | [Podman 4.9.3](https://github.com/Astraive/Scud/actions/runs/51382026288/job/158754038832) with crun 1.14.1, overlay on ext4, on GitHub's `ubuntu-24.04` machine, itself a Microsoft virtual machine. Host-only packages: [the job with the other distributions](https://github.com/Astraive/Scud/actions/runs/51382026288/job/158754038876). |
| Arch VM | [Podman 6.2.1](https://github.com/Astraive/Scud/actions/runs/51382026288/job/158754038391) with crun 1.31, overlay on Btrfs, Linux 7.3.8.arch1-1, in a **KVM guest** on such a runner |
| Root | Ubuntu 24.04 for shares; Ubuntu, Debian and Fedora for packages |
| Reviewer | Self-check by the author, Claude. Independent review happens on the pull request. |

`shares` in [lifecycle.py](../foreign-root/lifecycle.py) and `host_only` in [distributions.py](../foreign-root/distributions.py) run the real `scud`.

## Observations

| Ticket | Expected | Observed |
| --- | --- | --- |
| GRANT-001 | Each resource can be named in either mode. | The preview and `scud env inspect` print one row each for home, project, display, sound, network and devices, and say which ones were added. |
| GRANT-001 | Neither mode is called a virtual machine. | Both end with "It is no virtual machine: its programs run on the kernel of this one." |
| GRANT-002 | Only declared additions are in the preview. | `--share project=…/app --share project:ro=…/data`: two rows with a `+`, nothing created. With `--yes` the root had exactly the mounts `/projects/app` (to write), `/projects/data` (to read) and its own `/home`. |
| GRANT-002 | The grant is the effective one. | A program in it read and wrote `app` as the user and could not write `data`. It saw no other file of the user. |
| GRANT-002 | What is missing widens nothing. | A directory that does not exist, the whole home, a link to a hidden directory, `/etc`, `home`, `display` and `devices`: `share-refused`, and no container or volume was created. After `data` was moved away, `scud env rebuild` was refused and the old root stayed. |
| GRANT-003 | A utility goes on. | `kmod` in Debian had a plan without a blocker. |
| GRANT-003 | Parts of the host are refused before anything starts. | `linux-image-generic`, `linux-image-amd64`, `kernel`, `microcode_ctl` and `grub-efi-amd64`: `host-only` with the reason. The time at which Podman had last started the root stayed the same. |
| GRANT-003 | Also as a dependency | `linux-virtual` in Ubuntu: blocked, `host-only` for each kernel and boot package that it needs. |
| ROOT-010 | The documents keep the boundaries apart. | [In plain words](../../docs/decisions/scud-grant-001.md#in-plain-words) and the [test matrix](../../docs/decisions/scud-grant-001.md#test-matrix) |

## Review record

| Requested | Approved | Effective | Otherwise |
| --- | --- | --- | --- |
| A project to write | By `--yes` after the preview | A bind mount at `/projects/app` | |
| A project to read | The same | A read-only bind mount at `/projects/data` | |
| Home | No | Its own volume | Share the project's directory |
| Display, sound, devices | No | None | Install the program on the host |
| The host's network | No | Its own network | Run the service on the host |
| A kernel, driver, firmware or boot loader | No | Not installed | Install it on the host, without `--env` |

## Cleanup

The test removed its environments, volumes and directories, and the shared project was still there with its files after the environment was gone. The runner and the VM's disk are thrown away.

## Not run

- **`--share sound` and `--share network` with the real program:** refused by the same code as `display`, which the unit tests cover.
- **A driver whose name is not in the list:** it would be installed and do nothing.
- **A physical machine with a desktop.**
