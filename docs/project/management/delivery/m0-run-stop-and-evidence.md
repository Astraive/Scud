# M0 run stops and evidence

This is the planned stop-and-retain procedure for [SCUD-FEAS-001](https://github.com/Astraive/Scud/issues/6), not a target approval or run receipt. Both runs are **Not run** here. The [M0 gate](acceptance-gates.md#m0-separate-inventories-and-transparent-launch) and reviewed target and permissions govern execution.

| Planned run | Stop the run and record why | Retain for review |
| --- | --- | --- |
| [Qualified CLI launch](https://github.com/Astraive/Scud/issues/7) | The alias resolves to the wrong or an unidentified provider, the native command changes, or a before-cleanup host inventory comparison is missing or differs from baseline. | Sanitized alias resolution, provider and guest release, guest `jq` package record and host-shell result, and the native inventory and command comparisons. |
| [Visible GUI launch](https://github.com/Astraive/Scud/issues/8) | The display session or permissions differ from the approved scope, the provider is unverified, a test export would replace an unmanaged launcher, the expected window or close cannot be observed, or the before-cleanup host inventory comparison is missing or differs. | Sanitized display protocol and permission scope, selected launcher and provider, independent window and close observations, and the host inventory and launcher comparisons. |

The CLI run is scripted. The workflow **M0 CLI proof** runs the [harness](../../../../tests/proof/run_proof.py) in a disposable virtual machine and stops at the first condition above that is not met. It is a rehearsal unless it is started with the owner's [approval](../../../decisions/scud-lab-001-approval.md). [What a run may share](../../../decisions/scud-lab-002.md) and [how a run is identified](../../../decisions/scud-lab-004.md) are recorded separately. There is no script for the graphical run.

For each run, keep the prepared baseline, the comparison immediately after the foreign operation and **before cleanup**, and the final comparison after any permitted cleanup. Stop before removing anything whose ownership is uncertain. Record the stop point, what stayed unchanged, any retained resources and what must be retested. Mark observations not reached as **Not run**. Retain only sanitized evidence; do not include credentials, personal paths or unrelated desktop content.
