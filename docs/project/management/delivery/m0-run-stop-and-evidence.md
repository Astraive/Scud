# M0 run stops and evidence

This is the evidence protocol for [SCUD-FEAS-001](https://github.com/Astraive/Scud/issues/6), not a target approval or run receipt. The [M0 gate](acceptance-gates.md#m0-separate-inventories-and-transparent-launch) and reviewed target and permissions govern execution.

| Input or permission on 2026-12-28 | State |
| --- | --- |
| Target pair | [Approved](../../../decisions/scud-lab-001-approval.md) on 2026-12-24 for one CLI run, and as part of the [display target](../../../decisions/scud-display-001.md) on 2026-12-27 for one graphical run |
| CLI run | [Made](../../../../tests/receipts/scud-proof-001.md) on 2026-12-25. Another one needs a new approval. |
| Graphical run | [Made](../../../../tests/receipts/scud-feas-003.md) on 2026-12-27. Another one needs a new approval. |
| [M0 gate](https://github.com/Astraive/Scud/issues/9) | [Pass](../../../decisions/scud-qa-m0.md) for the scope of both runs, decided on 2026-12-28 by an independent AI agent |

## What is compared

This is the CLI run. The graphical run compares the host, the guest and the cleanup in the same way, and has [its own rules](../../../decisions/scud-display-001.md#what-counts) for the session, the window and the desktop entry.

The baseline is taken after the tools are installed, on a disk that was sealed and started again, and before the first guest operation.

| Comparison | Taken from | Moments | Rule |
| --- | --- | --- | --- |
| Host inventory | `pacman -Qi`: name, architecture, version and install reason of every package | Baseline, right after the guest installation, before cleanup, after cleanup | Every row is equal every time. A row that differs names its package and stops attribution, whichever package it is. |
| Guest package records | `dpkg-query` in the guest's container, addressed by ID, with the guest's release from the same shell | Before and after the guest installation | The new rows are exactly the packages that APT planned, and no other row changed. |
| Launcher resolution | A fresh login shell: path, real path, the pacman package that owns it, the guest that the wrapper names, and the root that the program itself reads | Native command: before the guest, after the export, and its path and owner after cleanup. Alias: before the guest, after the export, and whether it still resolves in the middle of cleanup and after it | The alias comes from the guest and the native command from pacman. The native one is the same every time. Correct output alone proves nothing. |
| Cleanup | Files of the test account with their content, containers, images, volumes, both commands, and pacman's transaction log | Baseline, before cleanup, in the middle of it, after it | An owned resource that is left makes cleanup `incomplete`. Any other difference asks for `review`, and nothing unowned is removed. |

**A native change and a guest change cannot be confused,** because they are read from two databases by two programs. The expected change appears in the guest's dpkg records only. Any change in pacman's records or its transaction log is a host change, also one that was undone before the end.

The host session and home are shared with the guest. They are [declared access](../../../decisions/scud-lab-002.md), not an isolation boundary.

## When to stop and what to keep

| Planned run | Stop the run and record why | Retain for review |
| --- | --- | --- |
| [Qualified CLI launch](https://github.com/Astraive/Scud/issues/7) | The alias resolves to the wrong or an unidentified provider, the native command changes, or a before-cleanup host inventory comparison is missing or differs from baseline. | Sanitized alias resolution, provider and guest release, guest `jq` package record and host-shell result, and the native inventory and command comparisons. |
| [Visible GUI launch](https://github.com/Astraive/Scud/issues/8) | The display session or permissions differ from the approved scope, the provider is unverified, a test export would replace an unmanaged launcher, the expected window or close cannot be observed, or the before-cleanup host inventory comparison is missing or differs. | Sanitized display protocol and permission scope, selected launcher and provider, independent window and close observations, and the host inventory and launcher comparisons. |

The CLI run is scripted. The workflow **M0 CLI proof** runs the [harness](../../../../tests/proof/run_proof.py) in a disposable virtual machine and stops at the first condition above that is not met. It is a rehearsal unless it is started with the owner's [approval](../../../decisions/scud-lab-001-approval.md). [What a run may share](../../../decisions/scud-lab-002.md) and [how a run is identified](../../../decisions/scud-lab-004.md) are recorded separately. The workflow **M0 display proof** does the same for the graphical run with [its own harness](../../../../tests/display/run_display.py), [session and approval](../../../decisions/scud-display-001.md).

For each run, keep the prepared baseline, the comparison immediately after the foreign operation and **before cleanup**, and the final comparison after any permitted cleanup. Stop before removing anything whose ownership is uncertain. Record the stop point, what stayed unchanged, any retained resources and what must be retested. Mark observations not reached as **Not run**. Retain only sanitized evidence; do not include credentials, personal paths or unrelated desktop content.
