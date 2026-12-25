# SCUD-ROOT-009: receipt for the Kali root

[Decision](../../docs/decisions/scud-rolling-001.md) · Issues [#105](https://github.com/Astraive/Scud/issues/105), [#106](https://github.com/Astraive/Scud/issues/106), [#107](https://github.com/Astraive/Scud/issues/107), [#108](https://github.com/Astraive/Scud/issues/108) · **2026-12-23 UTC**

## Inputs

| Field | Value |
| --- | --- |
| Revision under test | `afb0a1b725c460cfa6f6de0216613977125b0e78` |
| Repeated | At `2a9dd669144eb35a670f2ad1822cfe8903a9f20d`, after the merge with the other sources, every check passed again: [runner](https://github.com/Astraive/Scud/actions/runs/51410128600/job/158852024978), [Arch VM](https://github.com/Astraive/Scud/actions/runs/51410128600/job/158852025362). The values below are those of the first run. |
| Runner | [Podman 4.9.3](https://github.com/Astraive/Scud/actions/runs/51382026288/job/158754038876) with crun 1.14.1, overlay on ext4, on GitHub's `ubuntu-24.04` machine, itself a Microsoft virtual machine. The [comparison with the registry](https://github.com/Astraive/Scud/actions/runs/51382026288/job/158754038832) is a job of its own. |
| Arch VM | [Podman 6.2.1](https://github.com/Astraive/Scud/actions/runs/51382026288/job/158754038391) with crun 1.31, overlay on Btrfs, Linux 7.3.8.arch1-1, in a **KVM guest** on such a runner, from the image and package snapshot of [target.json](../proof/target.json) |
| Root | Kali 2026.4 x86_64, list `sha256:0021481892fb74bf218266704ad71a395444845f22d86a67cc4cb0c96d0e25eb`, image `sha256:2cf8b1e7f851a3833ff7a336b78a3e7b889c5f40519309b0b74507c87680066a` |
| Package manager | APT 3.3.6 and dpkg 1.23.12 of the root |
| Neighbors | An Ubuntu 24.04 root and the two other distributions, at the same time and for the same user |
| Reviewer | Self-check by the author, Claude. Independent review happens on the pull request. |
| Repositories | `kali-last-snapshot`, only with the `InRelease` that has the SHA-256 `edfe6a54833034cf1f78944183ca7ea678b60ea1f2e933e2f38385ce193f345f` |
[distributions.py](../foreign-root/distributions.py) runs the real `scud` with the real packages of the distribution, and asks the root's own programs separately. Dates, versions and digests below are those of the runner.

## Observations

| Ticket | Expected | Observed |
| --- | --- | --- |
| ROLLING-001 | Reproducible inputs | The image and the state of the packages are both fixed by digest. The registry and the archive had exactly these. |
| ROLLING-001 | A moving label is not enough. | `--release kali-rolling`: `image-not-approved`, and nothing was created. |
| ROOT-009 | Snapshot, image and key are recorded. | The root's record has all three. The keyring's SHA-256 is `42a247ff5a26…`. |
| ROLLING-002 | Three origins stay apart. | `scud info jq` named `ubuntu`, `noble-updates`, 1.7.1-3ubuntu0.24.04.4; `debian`, `trixie`, 1.7.1-6+deb13u4; `kali`, `kali-last-snapshot`, 1.8.2-1. |
| ROLLING-002 | Kali's source is in no other root. | The sources and keyrings of the other roots and the host had the same digest before and after. No two roots have an address in common. |
| ROLLING-003 | Only this root changes. | `jq`, `libjq1` and `libonig5` installed, run and removed. Before and after installing, and again after removing: SHA-256 over the sources, keyrings and package list of each other root, and over the host's package databases, repositories and `/etc/containers`. All the same. |
| ROLLING-003 | Another snapshot during the run ends it. | The lists were fetched again at the end, and the plan named the same digest as at the start. A validly signed `InRelease` with another digest: `package-lists`, nothing was offered. |
| ROOT-009 | No broader claim | The [decision](../../docs/decisions/scud-rolling-001.md#what-this-is-not) says what this does not show. |

## Review record

| Field | Value |
| --- | --- |
| Snapshot | Published 2026-12-17T04:03:06Z |
| Source | `http.kali.org/kali`, `kali-last-snapshot`, signed by `827C8569F2518CC677FECA1AED65462EC8D5E4C5` |
| Native candidate | `jq` 1.8.2-1, SHA-256 `b973a5d304f6…`, `trusted-release` |
| Neighbors | Ubuntu, Debian, Fedora and the host: unchanged |

## The data in `/home`

Of 2026-12-25, from revision `a3271a983ddf79db6c3db8498c0c6f5bd9b18f1d`, on [the runner](https://github.com/Astraive/Scud/actions/runs/51809323311/job/160170392262) and in [the Arch VM](https://github.com/Astraive/Scud/actions/runs/51809323311/job/160170391952), a **KVM guest**. A file of two lines in `/home/kept`, with the mode 0640 and the name of the distribution in it, was written when the root was new. Its bytes, owner, mode and time were read again without Scud and were the same each time:

- after `scud install jq`, after `jq` and its dependencies were removed, and after `scud env rebuild kali`, in the new root;
- after `scud env remove kali`, in the volume itself. That was all that Podman still had of the environment, and only the test deleted it.

Ubuntu's root had a file of its own in the same run.

## Cleanup

The test removed its environments and volumes; no container or volume of Scud was left. The runner and the VM's disk are thrown away.

## Not run

- **Kali's next release:** played with a comment beside the signature, which changes the digest and not the validity. When it appears, the test checks the refusal and says that the rest was not run.
- **Kali's security tools:** none was installed.
- **aarch64:** the image was compared with the registry and its source files were read. No such root was started.
- **A physical machine.**
