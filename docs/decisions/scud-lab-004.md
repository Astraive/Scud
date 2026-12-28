# SCUD-LAB-004: evidence identity of a run

**Contract for the harness.** The approved [CLI run](../../tests/receipts/m0-cli-approved.json), the approved [graphical run](../../tests/receipts/m0-display-approved.json) and all rehearsals have this identity. [Issue #12](https://github.com/Astraive/Scud/issues/12). Every run has a record, and every record has these fields:

| Field | Meaning | In the identity |
| --- | --- | --- |
| `runId` | `<kind>-<workflow run ID>-<attempt>`. A repeated attempt is a new run. | Yes |
| `targetId` | SHA-256 of the pinned [target.json](../../tests/proof/target.json): which pair was tested | Yes |
| `harnessRevision` | Commit of this repository that ran | Yes |
| `resetSha256` | Hash of the sealed post-tool disk that the run started from | Yes |
| `overlayId` | Device and inode of the run's own writable disk | Yes |
| `nickname` | For people. Runs share it, so it identifies nothing. | No |
| `status`, `baselineOwner` | `rehearsal`, or `approved` with the approval's link, author and date | No |
| `tools` | Measured pacman, Podman, Distrobox, crun, jq and kernel versions | No |
| `preparationCutoff`, `startedAt`, `installedAt`, `tornDownAt` | UTC observation times | No |

Two runs of one pinned pair have the same `targetId`, because they test the same thing. The machine each one ran on is told apart by `resetSha256` and `overlayId`. Runs of different pairs differ in `targetId` too.

The container and the run directory carry the run ID in their names. The launcher keeps the readable name `ubuntu-jq`; its text names the container. The record lists the full container, image and volume IDs before teardown.

The graphical run has the same fields. Its `targetId` is the SHA-256 of [display.json](../../tests/display/display.json), which names the pair, and `baseTargetId` repeats that one. `baseResetSha256` is the sealed disk below its own.

## Discharge rule

A teardown receipt repeats the whole identity and a verdict. It settles a run only if **every** identity field is present and equal and the verdict is `complete`. A shared nickname, or a copied run ID, is not enough. A run without its own receipt keeps its cleanup open.

`discharge_problems` in [evidence.py](../../tests/proof/evidence.py) applies this rule at the end of each harness run. The [receipt](../../tests/receipts/scud-lab-004.md) has the observations. This is separate from [reset_lineage.py](../../tests/reset_lineage.py), which checks synthetic disk chains.
