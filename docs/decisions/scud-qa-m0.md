# SCUD-QA-M0: feasibility with existing tools

**Decision: Pass, for the scope below.** An independent AI agent reviewed both approved runs and decided this. It is not the review of a person and not a word of the repository owner. [Issue #9](https://github.com/Astraive/Scud/issues/9) and the [gate page](../project/management/delivery/acceptance-gates.md#m0-separate-inventories-and-transparent-launch) ask for a named independent reviewer, and no sentence there asks for a person or for the owner. The owner can still decide otherwise. That would be a new record beside this one.

| Field | Value |
| --- | --- |
| Reviewer | Claude, run as a separate agent. It wrote none of the harnesses, records or receipts. |
| Date | 2026-12-28 UTC |
| Command-line run | [cli-51797511505-1](https://github.com/Astraive/Scud/actions/runs/51797511505) of 2026-12-25 at `d9dc3145` ([now `51bbf49d`](../../tests/receipts/README.md#revisions-with-a-new-id)): [receipt](../../tests/receipts/scud-proof-001.md), [record](../../tests/receipts/m0-cli-approved.json) |
| Graphical run | [gui-52139534296-1](https://github.com/Astraive/Scud/actions/runs/52139534296) of 2026-12-27 at `c442c661`: [receipt](../../tests/receipts/scud-feas-003.md), [record](../../tests/receipts/m0-display-approved.json) |
| Supported scope | Distrobox 1.8.2.6 with rootless Podman 6.2.1 on one x86_64 Arch host in a virtual machine starts a command and a window of an Ubuntu 24.04 guest, and the native inventory stays the same |

## Results

| Required observation | Expected | Observed | Result |
| --- | --- | --- | --- |
| Prepared baseline and guest identity | Pinned host and guest, tool versions, approved resources and a cleanup plan. The baseline comes after the tools and before the guest. | Both runs used the pair `ab5d5db4…`: Arch image `3de1de01…` and guest `ubuntu@sha256:2cdbdced…`. Each run had [its](scud-lab-001-approval.md) [own approval](scud-display-001.md) and [declared resources](scud-lab-002.md). The baselines are the pinned 209 and 292 packages. | Pass |
| Independent inventories | The host's rows are equal before, during and after. The guest has its own release and records. | pacman gave the same inventory at four points of each run: `3cefea28…` and `5e7b0d89…`. The guest's dpkg gained `jq` with two dependencies, and `galculator` with one, as APT had planned. | Pass |
| Qualified CLI launch and native control | `ubuntu-jq` runs the guest's `jq` from an ordinary host shell, and `jq` is still the native one. | `ubuntu-jq` leads to the guest and read the root `ubuntu 24.04`. `jq` is `/usr/bin/jq` of the native package and read `arch`. A decoy with the right output but the native provider was refused. | Pass |
| Visible GUI launch and exit | A named graphical session shows and closes a harmless guest program through the approved launch path. | In the X11 session `scud-lab-display`, a key opened the exported entry. One window came, and its process runs `/usr/bin/galculator` in the guest's container. It closed on request with exit code 0. The same entry without its program was refused. | Pass |
| Scoped cleanup and final comparison | Only the run's own resources are gone, and the host is as before. | Both ended `complete`, with nothing owned left and no other change. A launcher that was left gave `incomplete`, and a foreign file gave `review` and was kept. pacman's transaction log did not change. | Pass |

## The two targets

They share the host image, the package snapshot, the guest image, the tool versions, the baseline owner and the 13 host paths that the guest reached. The guest had the same packages before both installations.

| Difference | Command line | Graphical | Why |
| --- | --- | --- | --- |
| Approved ID | `ab5d5db4…` (`target.json`) | `14d1cbf2…` (`display.json`, which names the first) | Each run needs its own approval. |
| Host packages | 209 | The same 209 and 83 more | Xorg, Openbox, a font and the tools that look at windows |
| Session | A login without a display | X11 on `seat0` of the virtual machine | Only the second run needs a screen. |
| Application | `jq`, exported as `ubuntu-jq` | `galculator`, exported as a desktop entry | One for each way to start a program |

## What the reviewer did

- Downloaded both job logs again on 2026-12-28. Each committed record is in its log byte for byte. The printed inventories and the screenshot have the recorded hashes.
- Read both approvals on GitHub. They are unedited, no app is named, and their text has the recorded hash. Each workflow has been started by hand only once, so neither approval was used twice.
- Read the harness of the graphical run. It stops at the first check that fails, so the later lines of a log cannot hide an earlier failure.
- Changed the graphical record in five places that a rule judges. The offline tests failed each time.

## Not part of this decision

- **Any Scud command, release or support claim.** No Scud program took part.
- Physical computers, screens and graphics cards. The screen was QEMU's emulated one.
- Sound, GPU acceleration, Wayland, a desktop environment's menu, other applications, distributions and architectures: all **Not run**.
- Isolation. The guest reached the synthetic home, `/tmp` and the session on purpose.

## Accepted limits and risks

None of them blocks M0. The open P0 issues of this milestone are the ones that these runs answer, and this gate.

- There is one approved run of each kind. Rehearsals agree with them, but do not count.
- "The host stays the same" rests on pacman's records and log, and on the content of the test account's files. A file of root that changed without pacman would not be seen.
- The approved ID covers the pinned inputs, not the harness. The launch path is on the [page](scud-display-001.md#the-session) that the approval belongs to, and each record names the revision of its harness.
- GitHub shows which account approved a run, not who typed the comment.
- The author of the harnesses and this reviewer are both AI agents of the same kind. They can share a blind spot.
- The full logs will be deleted by GitHub after a time. The records and the quoted lines stay.

## When this no longer holds

Other tool versions, another pair or a physical computer need an approved run of their own. A finding against one of the five rows makes this **No-go** until that row was run again. This page then stays, with a link to the later decision. [#9](https://github.com/Astraive/Scud/issues/9) can close once [#8](https://github.com/Astraive/Scud/issues/8) is closed.
