# SCUD-LAB-001: approval text for the CLI run

**Approved on 2026-12-24 for one CLI run, and used by that run on 2026-12-25.** [Issue #10](https://github.com/Astraive/Scud/issues/10) needed the repository owner to approve one exact pair and to name the accountable baseline owner. This page has the text that was agreed to and says what it covers. It covers nothing else.

| Approval | Value |
| --- | --- |
| Comment | [8023564681](https://github.com/Astraive/Scud/issues/10#issuecomment-8023564681) on issue #10, unedited; GitHub names no app for it. Its text is the one below with `@NeerajCodz` in the last line, SHA-256 `f0ecfeb4f279e4ab9ab755fa6c70ca9c178a458ac4c29c2b2b71d6ffb9767929`. |
| Account and time | `NeerajCodz`, an administrator of this repository, `2026-12-24T06:30:41Z` |
| Baseline owner | `@NeerajCodz` |
| Run | [cli-51797511505-1](https://github.com/Astraive/Scud/actions/runs/51797511505) at `d9dc314563159df699d9582ad1e65aa83b54ecc6`: the [receipt](../../tests/receipts/scud-proof-001.md) and the [record](../../tests/receipts/m0-cli-approved.json) |

The approval is used up. Another approved run needs a new comment. Without one, the [harness](../../tests/proof/run_proof.py) runs as a rehearsal. An [earlier comment](https://github.com/Astraive/Scud/issues/10#issuecomment-8023493933) with nearly the same text was edited after it was posted, so it approves nothing.

## What the owner would post

Post this as a comment on issue #10, from your own account, with the GitHub login of the accountable person in the last line:

```text
I approve one disposable CLI proof run of this exact target for SCUD-LAB-001.

Target ID: ab5d5db47a3d5b869e40ad6523baa19bfe99a8e8b3c640715f7bd53e6bf4da3e
Scope: CLI run only
Baseline owner: @<login>
```

Then start the workflow **M0 CLI proof** on `main` with that comment's ID (the number after `#issuecomment-` in its link) as `approval-comment`. The harness refuses a comment that is on another issue, comes from outside the organization, was posted by an app, was edited, names another target or scope, or names no `@login` as baseline owner. If the text needs a correction, post a new comment. The run record keeps the comment's link, author, date and the SHA-256 of its text.

Two things the harness cannot check:

- **Who wrote it.** GitHub shows which account posted the comment, not who typed it, and the harness accepts any organization member. The reviewer confirms that it is the owner's.
- **Single use.** One comment covers one run. A [test](../../tests/proof/test_evidence.py) refuses a second committed record with the same comment. It cannot see a run whose record is not in the repository, so the reviewer also looks at the runs of the workflow.

## A choice that the owner has not confirmed

The target sheet said that selection does not permit setup or guest execution. The rehearsals did both, before this pair was approved, in machines that were thrown away. They test the harness and do not count as results of #10 to #14 or of either experiment. If the owner wants no rehearsals either, remove the workflow's `pull_request` trigger. The approval says nothing about this, so the trigger is still there.

## What the target ID covers

The ID is the SHA-256 of [target.json](../../tests/proof/target.json). Any change to that file gives a new ID and needs a new approval.

| Part | Value |
| --- | --- |
| Host image | Arch Boxes `20261215.640028` cloud image, x86_64, SHA-256 `3de1de012f79d1a1f7b06be245563f37074f02502361016419e3dcb35e64cb29`, signed under primary key `1B9A16984A4E8CB448712D2AE0B78BF4326C6F8F` |
| Host packages | Arch Linux Archive snapshot 2026-12-15: pacman `7.1.0.r9.g54d9411-4`, Podman `6.2.1-1`, Distrobox `1.8.2.6-1`, native jq `1.8.2-1` as the control |
| Prepared baseline | 209 packages, [inventory](../../tests/proof/host-inventory.txt) SHA-256 `3cefea282931b1b18d3c616d29baa5dbf894e8ab03db447555867fab488ab4be` |
| Guest image | `docker.io/library/ubuntu@sha256:2cdbdced2e493da98397988c0b9d4da21e8d4e4294a9bda51ee17d2df95e246a`: Ubuntu 24.04, linux/amd64, from index `sha256:b70dd3c4c01054b2d52f59986b17a9b070612a0a8eee1bc8a8dde885bd120e18` |
| Guest packages | Ubuntu snapshot `20261215T000000Z`: noble, noble-updates and noble-security, checked by APT against the image's own archive keyring |

- **Tool-preparation cutoff:** each run measures and records its own, after the tools are installed and before the guest exists.
- **Reset reference:** each run builds, hashes and seals its own prepared disk from the inputs above. It stops if the inventory is not the pinned one. The disk's hash differs between runs, because the disk holds times and host keys. No disk is kept.

## Scope

**Included:** one virtual machine on a GitHub-hosted runner; the preparation above; one rootless Ubuntu guest; `jq` and its APT-selected dependencies in that guest; one launcher named `ubuntu-jq`; removal of what the run created. The [CLI allocation](scud-lab-002.md) lists what is shared.

**Excluded:** the graphical run ([SCUD-FEAS-003](https://github.com/Astraive/Scud/issues/8)), any display session, any physical or personal machine, other architectures and distributions, any Scud command, isolation claims, release approval, and the [M0 gate](https://github.com/Astraive/Scud/issues/9), which keeps its own independent reviewer.
