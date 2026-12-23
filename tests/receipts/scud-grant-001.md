# SCUD-ROOT-010: receipt for what an environment can reach

[Decision](../../docs/decisions/scud-grant-001.md) · Issues [#109](https://github.com/Astraive/Scud/issues/109), [#110](https://github.com/Astraive/Scud/issues/110), [#111](https://github.com/Astraive/Scud/issues/111), [#112](https://github.com/Astraive/Scud/issues/112) · **2026-12-23 UTC**

## Inputs

| Field | Value |
| --- | --- |
| Revision under test | `2a9dd669144eb35a670f2ad1822cfe8903a9f20d` |
| Runner | [Podman 4.9.3](https://github.com/Astraive/Scud/actions/runs/51410128600/job/158852025226) with crun 1.14.1, overlay on ext4, on GitHub's `ubuntu-24.04` machine, itself a Microsoft virtual machine. Host-only packages: [the job with the other distributions](https://github.com/Astraive/Scud/actions/runs/51410128600/job/158852024978). |
| Arch VM | [Podman 6.2.1](https://github.com/Astraive/Scud/actions/runs/51410128600/job/158852025362) with crun 1.31, overlay on Btrfs, Linux 7.3.8.arch1-1, in a **KVM guest** on such a runner |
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
| GRANT-002 | What is missing widens nothing. | A directory that does not exist, the whole home, a link to a hidden directory, `/etc`, `/run/user/<uid>`, `home`, `display` and `devices`: `share-refused`, and no container or volume was created. After `data` was moved away, `scud env rebuild` was refused and the old root stayed. |
| GRANT-002 | The user's home is refused whatever `HOME` says. | With `HOME=/tmp`, a hidden directory of the user's own home: `share-refused`. |
| GRANT-002 | Nothing comes along that is mounted in a project. | `data` mounted at `app/disk`: `share-refused` with that place. |
| GRANT-002 | No program can lead a share somewhere else. | A second environment got neither a directory in `app` nor the one above it. With a link to a hidden directory in the place of `app`, `scud exec` was `share-refused`, and Podman's starting time of the root stayed the same. In a test of the Podman adapter, a stand-in for the `podman` command put the link there after Scud had looked: the root was stopped right after its start. |
| GRANT-002 | What is only to be read stays so. | `/usr/bin/cat` of the root was replaced by a script that mounts `/projects/data` anew to write in it. A job was interrupted: nobody had started the script. Then it was started like any other program: the mount was refused, and `data` stayed empty. |
| GRANT-003 | A utility goes on. | `kmod` in Debian and Fedora and `kmod-devel` in Fedora had a plan without a blocker. |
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
- **A machine with SELinux.**
- **A physical machine with a desktop.**
