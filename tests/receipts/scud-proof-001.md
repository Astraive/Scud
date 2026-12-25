# M0 CLI proof: receipt of the approved run

[Harness](../proof/run_proof.py) · [Record](m0-cli-approved.json) · [Approval](../../docs/decisions/scud-lab-001-approval.md) · **2026-12-25 UTC**

One receipt for four issues, because one run made all their observations: [SCUD-FEAS-002](https://github.com/Astraive/Scud/issues/7), [SCUD-PROOF-001](https://github.com/Astraive/Scud/issues/16), [SCUD-PROOF-002](https://github.com/Astraive/Scud/issues/18) and [SCUD-PROOF-003](https://github.com/Astraive/Scud/issues/20).

| Identity | Value |
| --- | --- |
| Run | [cli-51797511505-1](https://github.com/Astraive/Scud/actions/runs/51797511505), [job log](https://github.com/Astraive/Scud/actions/runs/51797511505/job/160132845687), workflow **M0 CLI proof** started on `main` |
| Revision | `d9dc314563159df699d9582ad1e65aa83b54ecc6` |
| Status | `approved`, by [comment 8023564681](https://github.com/Astraive/Scud/issues/10#issuecomment-8023564681) of `NeerajCodz`, `2026-12-24T06:30:41Z` |
| Target ID | `ab5d5db47a3d5b869e40ad6523baa19bfe99a8e8b3c640715f7bd53e6bf4da3e` |
| Host | Arch Linux x86_64 in a disposable VM under KVM, on a GitHub-hosted Ubuntu 24.04 runner. pacman `7.1.0.r9.g54d9411-4`, Podman `6.2.1-1` (rootless), Distrobox `1.8.2.6-1`, crun `1.31-1`, kernel `7.3.8-arch1-1`, native jq `1.8.2-1` as the control |
| Guest | Ubuntu 24.04, `docker.io/library/ubuntu@sha256:2cdbdced2e493da98397988c0b9d4da21e8d4e4294a9bda51ee17d2df95e246a` |

The [record](m0-cli-approved.json) is the text that the log printed, unchanged. Statements below that are not in the record come from the log. GitHub deletes logs after a time, so the lines that matter are quoted here.

## Before the guest

The restored host had the pinned inventory: 209 packages, SHA-256 `3cefea282931b1b18d3c616d29baa5dbf894e8ab03db447555867fab488ab4be`. `jq` resolved to `/usr/bin/jq` of the native package, and `PASS the alias is unoccupied` for `ubuntu-jq`.

## SCUD-PROOF-001: whose package is it

| Check | Expected | Observed |
| --- | --- | --- |
| Release and package records, read in one shell in one container by its ID | Both come from the same Distrobox guest. | `ubuntu 24.04` and 348 packages in container `25a1be38c6b8…` before the installation. dpkg gives `/usr/bin/jq` to `jq`. |
| Install `jq` with APT in the guest, then compare every row of both sides, before any cleanup | Only guest records gain jq and its solver-selected dependencies. | Guest: `jq 1.7.1-3ubuntu0.24.04.3`, `libjq1 1.7.1-3ubuntu0.24.04.3` and `libonig5 6.9.9-1build1` were added, as APT had planned, and nothing else changed. Host: the same inventory hash. |
| That guest change paired with an unrelated change of the native `zlib` (**offline fixture**: the host inventory and the three new guest rows are those of this run, the other guest rows are synthetic) | An unrelated native change invalidates this comparison. | Refused: `native inventory changed, attribution stopped: zlib (x86_64)`, with both versions. No package of the host was changed for this. |

## SCUD-PROOF-002: which program ran

Each command was looked up and run in a fresh login shell of the host's test account, on the same JSON file.

| Command | Path | Supplied by | Root that the program read | Version | Value |
| --- | --- | --- | --- | --- | --- |
| `ubuntu-jq` | `/home/scudlab/.local/bin/ubuntu-jq` | guest `scud-lab-cli-51797511505-1`, no native owner | `ubuntu 24.04` | `jq-1.7` | `expected` |
| `jq` | `/usr/bin/jq` | native package `jq` | `arch` | `jq-1.8.2` | `expected` |
| decoy `ubuntu-jq`, first on the path of its shell | a link to `/usr/bin/jq` | native package `jq` | `arch` | `jq-1.8.2` | `expected` |

| Check | Expected | Observed |
| --- | --- | --- |
| Compare the first two | Resolution evidence shows different providers and the expected field value. | Accepted. `jq` resolved exactly as before the guest. |
| Judge the decoy, which was made in this run | An alias that resolves to native jq fails even with correct output. | Refused: `the qualified alias resolves to native:jq` and `the qualified alias ran in root: arch`. |

The guest's program calls itself `jq-1.7`, although its package is 1.7.1. That is one more reason to go by the provider and not by a version string.

## SCUD-PROOF-003: what is left

Before teardown, the record listed what the run owned: the alias path, the container, its image and its two volumes by full ID, and the run's directory.

| Check | Expected | Observed |
| --- | --- | --- |
| Remove the guest and leave its wrapper | An orphaned wrapper leaves cleanup incomplete. | Verdict `incomplete`. A fresh shell still resolved `ubuntu-jq`, and the wrapper's path was named. |
| Remove the rest and open a new shell | The alias is gone and native jq still resolves as before. | Verdict `complete`: nothing owned left, nothing else changed, and `ubuntu-jq` is absent. `jq` is `/usr/bin/jq` of the native package `jq`. |
| Native inventory | Equal at every point. | The same hash before the guest, after the installation, before cleanup and after it. pacman's transaction log did not change either. |

No unexpected host change was found. The machine was thrown away after the job.

## Review record

| Field | Value |
| --- | --- |
| Guest release | Ubuntu 24.04, container `25a1be38c6b85603b156a7971d77ed172de58cd977728dc8fdcf87f938f1b235` |
| dpkg record | `jq` amd64 `1.7.1-3ubuntu0.24.04.3 installed`, owner of `/usr/bin/jq` |
| Shell resolution trace | The table under SCUD-PROOF-002; `resolution` in the record |
| Native package delta | Empty, at all three later points |
| Baseline | Owner `@NeerajCodz`; cutoff `2026-12-25T14:13:18Z`; sealed reset SHA-256 `69a794f25b80c9bdc8445e1ec61cf180df86d0dac5377347eeeb16720a567015` |
| Reviewer | Self-check by the author. Independent review happens on the pull request. |

Nothing is omitted. Repeat the offline checks of this record with `python3 -B -m unittest discover -s tests/proof -v` (class `Approved`).

## Limits

- One run, one pair, one architecture, in a virtual machine. No physical machine.
- The guest reaches the test home and session. That is shared access, not isolation.
- Distrobox installed its own packages in the guest before the guest baseline was taken. They are not part of the comparison.
- Podman's storage directory, `/run` and `/dev/shm` were not compared file by file.
- Only files of the test account and its mapped IDs were compared by content. On the host, files of root and of other accounts that changed without pacman would not have been noticed. pacman's inventory and transaction log were compared.
- GitHub shows which account posted the approval, not who typed it.
- **Not run:** the graphical run, a display session, the [M0 gate](https://github.com/Astraive/Scud/issues/9), other distributions and any Scud command. The approval covers none of them.
