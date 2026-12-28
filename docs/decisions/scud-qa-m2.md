# SCUD-QA-M2: environments of other distributions

**Recommendation: Pass for the four roots below on x86_64, once M0 and M1 are decided.** This is a review by an independent AI agent, not by a person, and not a decision of the owner. The [graphical run](https://github.com/Astraive/Scud/actions/runs/52139534296) of M0, which the owner approved on [#8](https://github.com/Astraive/Scud/issues/8), was made on 27 December and passed ([receipt](../../tests/receipts/scud-feas-003.md)). The gate [#9](https://github.com/Astraive/Scud/issues/9) is not decided yet.

| Field | Value |
| --- | --- |
| Reviewer | Claude, run as a separate agent. It wrote none of the code, tests or receipts that it reviewed. |
| Date | 27 December 2026 |
| Revision | `c442c6619a14845870f02e27bbc191d114f3d838` on `main`. All jobs below ran on it and passed. |
| Gate | [#113](https://github.com/Astraive/Scud/issues/113), milestone M2 |

## Targets

| Short | Job | Target |
| --- | --- | --- |
| VM | [Podman 6.2 in an Arch VM](https://github.com/Astraive/Scud/actions/runs/52125357305/job/161204722667) | Rootless Podman 6.2.1 with crun 1.31 in an Arch KVM guest. All four roots side by side. |
| RUNNER | [Podman 4.9 on the runner](https://github.com/Astraive/Scud/actions/runs/52125357305/job/161204722651) | Rootless Podman 4.9.3 with crun 1.14.1 on GitHub's Ubuntu 24.04 machine. Ubuntu root. |
| RUNNER-4 | [Debian, Fedora and Kali on the runner](https://github.com/Astraive/Scud/actions/runs/52125357305/job/161204722507) | The same machine type. All four roots. |

The images are fixed by digest in [images.json](../../crates/scud-runtime/images.json), SHA-256 `85ba8014…`.

## Results by root

| Root | Image index | Authority | Install, run, remove | VM | RUNNER-4 |
| --- | --- | --- | --- | --- | --- |
| Ubuntu 24.04 | `b70dd3c4…` | APT and dpkg, Ubuntu's archive and keyring | [packages.py](../../tests/foreign-root/packages.py) | Met | Met, in RUNNER |
| Debian 13 | `db311a28…` | APT and dpkg, Debian's archive and keyring | [distributions.py](../../tests/foreign-root/distributions.py) | Met | Met |
| Fedora 45 | `278bbb80…` | DNF 5 and RPM, Fedora's repositories and keys | [fedora.py](../../tests/foreign-root/fedora.py) | Met | Met |
| Kali 2026.4 | `00214818…` | APT and dpkg, one approved snapshot of Kali | [distributions.py](../../tests/foreign-root/distributions.py) | Met | Met, **until Kali's next release** |

For each root, the plan has what the root's own solver selects, every file comes from its own repositories, and dpkg or RPM has the packages afterwards. The program works, and after the removal the native database is the one from before.

## Results by criterion

| Row | Evidence | Observed | Result |
| --- | --- | --- | --- |
| Identity of root, runtime and authority | VM, RUNNER, RUNNER-4 | `/etc/os-release` of each root, the digest of each image, the version of Podman and the suites of each root are in the logs | Met |
| Packages and repositories elsewhere unchanged | `round_trip()` in distributions.py for Debian, Fedora and Kali, `lifecycle()` in packages.py for Ubuntu | Digests of the host's package database, repositories and keyrings are equal before and after the changes of each root. For Debian, Fedora and Kali those of every other root were compared too, after the installation and after the removal. | Met |
| Persistent data kept, Debian 13, Fedora 45 and Kali 2026.4 | VM, RUNNER-4: `round_trip()` and "The data in /home after a rebuild and after the environment" | A file in `/home` has the same contents, owner, mode and time after an installation, a removal and a rebuild. It is still in the volume after the environment is gone. | Met |
| Persistent data kept, Ubuntu 24.04 | VM, RUNNER-4: the same heading. [Exports](../../tests/foreign-root/exports.py) in [another job](https://github.com/Astraive/Scud/actions/runs/52125357305/job/161204722825). [Recovery](../../tests/foreign-root/recovery.py) in [a third one](https://github.com/Astraive/Scud/actions/runs/52125357305/job/161204722690). | The same comparison after a rebuild, and in the volume after the environment is gone. After a removal of a package, and after an update and a rollback, a file in `/home` has the same contents. Owner, mode and time were not compared there, and nothing was compared right after an installation alone. | Met |
| Lifecycle | [lifecycle.py](../../tests/foreign-root/lifecycle.py) | Create, use, rebuild and remove. A build that is killed leaves nothing usable, and the next command cleans it up. A running or paused root is not removed. | Met |
| Access and unsupported cases | `shares()`, `unapproved()`, `host_only()` | A whole home, hidden directories, `/etc`, `/run`, display, sound and devices are refused with the reason. Kernels, firmware and boot loaders are refused before the root is started. | Met |
| Other releases | "Releases and architectures that nobody approved" | Debian 12, `trixie` as a name, `kali-rolling`, Fedora 44 and `rawhide` are refused, and nothing is created | Met |
| Scoped cleanup | The end of each job | No container or volume of Scud is left. The files of the host are the same. | Met |
| No guarantee beyond that | [Support matrix](../reference/support-matrix.md) | aarch64 is `architecture-unqualified`, and any other Podman is `runtime-version-unqualified` | Met |

## Attempts to refute it

- The roots do not only differ by name. `jq` has another address in each, and Ubuntu's archive in a Debian root stops everything.
- A list that its release does not name, a release whose signature does not fit, a source without a keyring and a repository with `pkg_gpgcheck=0` each offer nothing.
- The Kali rows were really run. The test has a branch that says "Not run" once Kali has moved on, and that line is not in these logs.

## Limits

- **Open, not passed:** aarch64 roots, a physical computer, SELinux, XFS, Podman 5 and every other release. Nobody has deferred them, so they stay unsupported.
- The images are fixed. The packages of Ubuntu, Debian and Fedora are those of the day of the run.
- **Kali's result ends** with the next release, expected in March 2027. Scud then refuses every plan until somebody approves the new snapshot.
- The author of the code and this reviewer are both AI agents of the same kind. They can share a blind spot.

## Next retest

RUNNER-4 and VM, as soon as Kali publishes a release or a digest in `images.json` changes.
