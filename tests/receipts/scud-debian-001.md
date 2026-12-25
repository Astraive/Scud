# SCUD-ROOT-007: receipt for the Debian root

[Decision](../../docs/decisions/scud-debian-001.md) · Issues [#100](https://github.com/Astraive/Scud/issues/100), [#101](https://github.com/Astraive/Scud/issues/101), [#102](https://github.com/Astraive/Scud/issues/102), [#103](https://github.com/Astraive/Scud/issues/103) · **2026-12-23 UTC**

## Inputs

| Field | Value |
| --- | --- |
| Revision under test | `afb0a1b725c460cfa6f6de0216613977125b0e78` |
| Repeated | At `2a9dd669144eb35a670f2ad1822cfe8903a9f20d`, after the merge with the other sources, every check passed again: [runner](https://github.com/Astraive/Scud/actions/runs/51410128600/job/158852024978), [Arch VM](https://github.com/Astraive/Scud/actions/runs/51410128600/job/158852025362). The values below are those of the first run. |
| Runner | [Podman 4.9.3](https://github.com/Astraive/Scud/actions/runs/51382026288/job/158754038876) with crun 1.14.1, overlay on ext4, on GitHub's `ubuntu-24.04` machine, itself a Microsoft virtual machine. The [comparison with the registry](https://github.com/Astraive/Scud/actions/runs/51382026288/job/158754038832) is a job of its own. |
| Arch VM | [Podman 6.2.1](https://github.com/Astraive/Scud/actions/runs/51382026288/job/158754038391) with crun 1.31, overlay on Btrfs, Linux 7.3.8.arch1-1, in a **KVM guest** on such a runner, from the image and package snapshot of [target.json](../proof/target.json) |
| Root | Debian 13 x86_64, list `sha256:db311a288aef4e4e0a3c2c1de9a948150774c7a16ac449fc117c899faff8902c`, image `sha256:44d3090379a2b9c3035efbb6c4176fcd8f10c4ee8cb929b545126f6dc320b02f` |
| Package manager | APT 3.0.4 and dpkg 1.22.22 of the root |
| Neighbors | An Ubuntu 24.04 root and the two other distributions, at the same time and for the same user |
| Reviewer | Self-check by the author, Claude. Independent review happens on the pull request. |
| Repositories | Debian's own on the day of the run. Except for the point release they change, so versions differ on another day. |
[distributions.py](../foreign-root/distributions.py) runs the real `scud` with the real packages of the distribution, and asks the root's own programs separately. Dates, versions and digests below are those of the runner.

## Observations

| Ticket | Expected | Observed |
| --- | --- | --- |
| DEBIAN-001 | One named tuple | Only `debian` with `13` was built. The registry has the approved list and images, and the tag `trixie-20261218` led to them. |
| DEBIAN-001 | A moving name is not enough. | `--release trixie`: `image-not-approved`, and nothing was created. |
| ROOT-007 | Other releases fail clearly. | `--release 12`: `image-not-approved` |
| ROOT-007 | The root has its own metadata and inventory. | Its guest record: `debian`, `13`, `amd64`, repositories at `deb.debian.org` only, one keyring. No address is shared with Ubuntu or Kali. |
| DEBIAN-002 | The plan uses only Debian's lists. | `jq`, `libjq1` and `libonig5` from `trixie`; the plan names the digests of `trixie`, `trixie-updates` and `trixie-security`. The same names and versions as `apt-get -s install jq` in the root. |
| DEBIAN-002 | The release of another suite stops it. | The lists of `trixie-updates` in the place of `trixie`, signed with the same key: `package-lists`, "the release in the place of `trixie` is `stable-updates`". Nothing changed. |
| DEBIAN-002 | Ubuntu's archive is no source. | Added to the Debian root: `unapproved-source` |
| DEBIAN-003 | Install, run, remove | dpkg had each package with the planned version, `jq` ran, and after the removal dpkg's list was the one from before. `scud exec` then ended with 127. |
| DEBIAN-003 | Ubuntu's result does not count for Debian. | Everything above comes from a root that names itself Debian 13. Ubuntu has [its own receipt](scud-root-005.md) and another `jq`: 1.7.1-3ubuntu0.24.04.4. |
| DEBIAN-003 | The others do not change. | Before and after installing, and again after removing: SHA-256 over the sources, keyrings and package list of each other root, and over the host's package databases, repositories and `/etc/containers`. All the same. |

## Review record

| Field | Value |
| --- | --- |
| Suite and origin | `trixie` of `deb.debian.org/debian`, `InRelease` SHA-256 `bfacad4ca61899ce20d4a0d439f29339f66541561b67506364efb88e27dee870`, signed by `04B54C3CDCA79751B16BC6B5225629DF75B188BD`, `41587F7DB8C774BCCF131416762F67A0B2C39DE4` and `B8B80B5B623EAB6AD8775C45B7C5D7D6350947F8` |
| Native candidate | `jq` 1.7.1-6+deb13u4, SHA-256 `7350392f700e…`, `trusted-release` |
| Ubuntu for comparison | `jq` 1.7.1-3ubuntu0.24.04.4 from `noble-updates` |

## The data in `/home`

Of 2026-12-25, from revision `a3271a983ddf79db6c3db8498c0c6f5bd9b18f1d`, on [the runner](https://github.com/Astraive/Scud/actions/runs/51809323311/job/160170392262) and in [the Arch VM](https://github.com/Astraive/Scud/actions/runs/51809323311/job/160170391952), a **KVM guest**. A file of two lines in `/home/kept`, with the mode 0640 and the name of the distribution in it, was written when the root was new. Its bytes, owner, mode and time were read again without Scud and were the same each time:

- after `scud install jq`, after `jq` and its dependencies were removed, and after `scud env rebuild debian`, in the new root;
- after `scud env remove debian`, in the volume itself. That was all that Podman still had of the environment, and only the test deleted it.

Ubuntu's root had a file of its own in the same run.

## Cleanup

The test removed its environments and volumes; no container or volume of Scud was left. The runner and the VM's disk are thrown away.

## Not run

- **aarch64:** the image was compared with the registry and its source files were read. No such root was started.
- **A physical machine.**
- **A second run with the same packages:** the packages of the archive are not frozen, which is a [choice](../../docs/decisions/scud-debian-001.md#why-not-another-suite).
