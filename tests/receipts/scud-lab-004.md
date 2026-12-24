# SCUD-LAB-004: evidence identity receipt

[Contract](../../docs/decisions/scud-lab-004.md) · [Issue #12](https://github.com/Astraive/Scud/issues/12) · **2026-12-22 UTC**

**Issue still open.** Its third criterion is not met: the target pair is not approved and no baseline owner is named. Both wait on [#10](https://github.com/Astraive/Scud/issues/10).

The inputs are the records of two real rehearsals in disposable Arch VMs, kept in [m0-cli-rehearsals.json](m0-cli-rehearsals.json). Both have the nickname `m0-cli`: A [cli-51063157788-1](https://github.com/Astraive/Scud/actions/runs/51063157788) and B [cli-51064655851-1](https://github.com/Astraive/Scud/actions/runs/51064655851).

| Check | Expected | Observed |
| --- | --- | --- |
| Compare two runs with one nickname | Their immutable target and run IDs stay distinct. | Same nickname. Run ID, harness revision, reset hash and overlay ID all differ. Both name the same target ID, because they tested the same pinned pair; the reset hash and overlay ID tell the two machines apart. |
| Two pairs under one nickname, everything else equal (synthetic) | The target IDs differ, and the first run's teardown receipt cannot settle the second run. | Refused: only the target ID differs. |
| Reconcile B with A's teardown receipt | A teardown receipt from one run cannot discharge the other. | Refused: those four fields differ. Neither record changed. |
| The same, with B's run ID copied into A's receipt (synthetic) | Still refused. | Refused: the overlay ID differs. |
| Reconcile each run with its own receipt | Discharged. | No problems. The harness made the same check at the end of each run. |

Repeat with `python3 -B -m unittest discover -s tests/proof -v` (classes `Identity` and `Rehearsals`).

## 2026-12-24 UTC: runs of another kind

The [graphical rehearsals](m0-display-rehearsals.json) have the same identity fields. The issue stays open for the same reason.

| Check | Expected | Observed |
| --- | --- | --- |
| Compare the two graphical runs, which share the nickname `m0-gui` | Their immutable target and run IDs stay distinct. | Run ID, reset hash and overlay ID differ. The target ID is the same, because they tested the same display. |
| Reconcile a graphical run with the teardown receipt of the other, or of a CLI run | A teardown receipt from one run cannot discharge the other. | Refused. For the CLI run the target ID differs too. |

Repeat with `python3 -B -m unittest discover -s tests/display -v` (class `Rehearsals`).

## Review record

| Field | Value |
| --- | --- |
| Approved image digest | **Missing: none is approved.** The [proposed](../../docs/decisions/scud-lab-001-approval.md) guest digest `sha256:2cdbdced2e493da98397988c0b9d4da21e8d4e4294a9bda51ee17d2df95e246a` was used. Approval is [#10](https://github.com/Astraive/Scud/issues/10). |
| Tool-preparation cutoff | A `2026-12-22T12:59:20Z`; B `2026-12-22T13:07:00Z` |
| Baseline owner | **Missing: none is named.** Only the repository owner can name one. The workflow prepared the baseline. |
| Reset reference | Sealed prepared disk, SHA-256 A `c8bbda99fdbbdb5858eae7ffffbc96007fdd4596cc62ca15899ca3256a53a57b`; B `6f52caf062976b96db8cbed37afbd3c4e06d20acffead7bca3a74469f610a15b` |
| Reviewer | Self-check by the author. Independent review happens on the pull request. |
