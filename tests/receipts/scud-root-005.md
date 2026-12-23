# SCUD-ROOT-005: receipt for packages of an environment

[Decision](../../docs/decisions/scud-root-005.md) · Issues [#92](https://github.com/Astraive/Scud/issues/92), [#93](https://github.com/Astraive/Scud/issues/93), [#94](https://github.com/Astraive/Scud/issues/94), [#95](https://github.com/Astraive/Scud/issues/95), [#96](https://github.com/Astraive/Scud/issues/96), [#97](https://github.com/Astraive/Scud/issues/97), [#98](https://github.com/Astraive/Scud/issues/98) · **2026-12-23 UTC**

## Inputs

| Field | Value |
| --- | --- |
| Revision under test | `ac8181e412bae8d2cd2e68a330dc6ef825cd4671` |
| Runner | [Podman 4.9.3](https://github.com/Astraive/Scud/actions/runs/51330672449/job/158576781720) with crun 1.14.1, overlay on ext4, on GitHub's `ubuntu-24.04` machine, itself a Microsoft virtual machine |
| Arch VM | [Podman 6.2.1](https://github.com/Astraive/Scud/actions/runs/51330672449/job/158576781293) with crun 1.31, overlay on Btrfs, Linux 7.3.8.arch1-1, in a **KVM guest** on such a runner, from the image and package snapshot of [target.json](../proof/target.json) |
| Root | Ubuntu 24.04 x86_64, image `sha256:2cdbdced2e493da98397988c0b9d4da21e8d4e4294a9bda51ee17d2df95e246a` from [images.json](../../crates/scud-runtime/images.json) |
| Reviewer | Self-check by the author, Claude. Independent review happens on the pull request. |
| Package manager | APT 2.8.4 and dpkg 1.22.6 of the root |
| Repositories | Ubuntu's own on the day of the run. They are not pinned, so versions differ on another day. |

[packages.py](../foreign-root/packages.py) runs the real `scud` with real Ubuntu packages on both machines and asks dpkg and APT in the root separately. The adapter's own tests in `adapters/apt/src` and [lifecycle/mod.rs](../../adapters/synthetic/tests/lifecycle/mod.rs) use prepared texts.

## Observations

| Ticket | Expected | Observed |
| --- | --- | --- |
| ROOT-005 | Release, plan and inventories are recorded. | The receipt of `scud install jq` has the plan with its inputs, the approval, the evidence and every change. The guest is Ubuntu 24.04, amd64. dpkg's list before and after differed in exactly the planned packages. |
| ROOT-005 | The host does not change. | SHA-256 over the host's `/etc/apt`, `/etc/pacman.d`, keyrings, package databases and `/etc/containers`: the same before and after all of it |
| ROOT-005 | What fails or is not understood leads nowhere else. | An unknown environment: `target-not-configured`. A root that Podman lost: an error with the reason. The host was not asked in either case. |
| APT-001 | A candidate comes from the signed release. | `jq` from `noble-updates`, whose list has the digest that `InRelease` names, signed by `F6ECB3762474EDA9D21B7022871920D1991BC93C`. The list of another release in its place, and a release with one changed line: `package-lists`, nothing offered. |
| APT-001 | A repository that only calls itself Ubuntu offers nothing. | A repository without a signature, with `Origin: Ubuntu` and `Suite: noble`, reached through `Dir::Etc::sourceparts`, `Dir::Etc::sourcelist` and `APT::Sources::With`. APT itself would have installed its package each time. `scud info` was `verification-failed`, and `scud update` was `unapproved-source`. |
| APT-001 | No signature of a package is claimed. | `signatureRequired: false`, `releaseSigned: true` in the plan and `trusted-release` in the evidence |
| APT-002 | Installed, available and incomplete differ. | `jq` was offered and not in the list. `libonig-dev` after `dpkg --unpack` was in it as `unpacked`. |
| APT-002 | An unpacked package satisfies nothing. | `scud install libjq-dev`, which needs it: `incomplete` |
| APT-003 | The actions are those of the root's solver. | The same names and versions as `apt-get -s install jq` in the root |
| APT-003 | A hold keeps the plan from being applied. | An older `libjq1` on hold: `held`, with the version that `jq` needs. An update left it out and said so. |
| APT-004 | A file is traced to its release. | For each file: its SHA-256, the one in `apt-cache show`, and the suite with its signed release fit together. |
| APT-004 | A changed candidate needs a new plan. | A pin in the root after the preview: `stale-plan`. A file with one other byte and the right size, which APT itself accepts: `verification-failed`. The same change **after** Scud's last look, under dpkg's lock: APT stopped, `stale-plan`, nothing installed. |
| APT-005 | Every planned package is installed and configured. | dpkg: `installed` with the planned version for each. `jq` ran. A `hello` 1.0 for all architectures was replaced by Ubuntu's for amd64. |
| APT-005 | A partial configuration is not a success. | With a broken `ldconfig`: `libc-bin` was `half-configured`, the result `partial` and `needs-repair`, the environment `needs-repair`. It started no program and took no other change until `dpkg --configure -a` and `scud reconcile`. |
| APT-006 | The package goes, its dependency stays. | `jq` was gone. `libjq1`, which `libjq-dev` needs too, was `installed` and not named as unneeded. `scud remove libjq1` was `required-by`. |
| APT-006 | Kept configuration is no installation. | `nano` was `config-files` for dpkg, its changed `/etc/nanorc` was there, `scud list` did not have it, and `scud exec` said `command-not-found`. |

Beyond the tickets: `scud update` of 4 packages, whose Scud was killed with `SIGKILL` while dpkg worked. APT finished alone, a look in between said `backend-busy`, and `scud reconcile` found `succeeded`. When the whole root was killed during `scud install python3`, the outcome was `needs-repair` on both machines, with a half-installed package.

## Review record

`scud install jq` on the runner:

| Field | Value |
| --- | --- |
| Guest | `env-e11e8f645e63e72c25fbc599976e1592`, generation 1 |
| Release and index | `noble-updates`, `InRelease` SHA-256 `9e53b1ed09678b837984182ec140b43eeeb4546bebe09aa121a0bb30f4e383e6` |
| APT's selection | `libjq1` and `jq`, both 1.7.1-3ubuntu0.24.04.4 from `noble-updates` |
| Files | `12ac7f0f3e8b…` and `afa803034086…`, `trusted-release` |
| dpkg | Absent → `installed` for `jq`; `libjq1` 1.7.1-3build1 → 1.7.1-3ubuntu0.24.04.4 |
| Approval | By plan ID, UID 1001 |

## Cleanup

The test removed its environment and its volume. The runner and the VM's disk are thrown away.

## Not run

- **An older snapshot of the same release:** played with the list of another suite, because Ubuntu keeps no old lists at the same address.
- **A package with a changed configuration file in the new version:** only the reading of dpkg's text is tested.
- **aarch64, other distributions and physical machines:** not run.
