# SCUD-LAB-004: evidence identity receipt

[Contract](../../docs/decisions/scud-lab-004.md) · [Issue #12](https://github.com/Astraive/Scud/issues/12) · **2026-12-22 UTC**

The [approved run](#2026-12-25-utc-the-approved-run-beside-the-rehearsals) is compared with the rehearsals at the end.

The first inputs are the records of two real rehearsals in disposable Arch VMs, kept in [m0-cli-rehearsals.json](m0-cli-rehearsals.json). Both have the nickname `m0-cli`: A [cli-51063157788-1](https://github.com/Astraive/Scud/actions/runs/51063157788) and B [cli-51064655851-1](https://github.com/Astraive/Scud/actions/runs/51064655851).

| Check | Expected | Observed |
| --- | --- | --- |
| Compare two runs with one nickname | Their immutable target and run IDs stay distinct. | Same nickname. Run ID, harness revision, reset hash and overlay ID all differ. Both name the same target ID, because they tested the same pinned pair; the reset hash and overlay ID tell the two machines apart. |
| Two pairs under one nickname, everything else equal (synthetic) | The target IDs differ, and the first run's teardown receipt cannot settle the second run. | Refused: only the target ID differs. |
| Reconcile B with A's teardown receipt | A teardown receipt from one run cannot discharge the other. | Refused: those four fields differ. Neither record changed. |
| The same, with B's run ID copied into A's receipt (synthetic) | Still refused. | Refused: the overlay ID differs. |
| Reconcile each run with its own receipt | Discharged. | No problems. The harness made the same check at the end of each run. |

Repeat with `python3 -B -m unittest discover -s tests/proof -v` (classes `Identity` and `Rehearsals`).

## 2026-12-24 UTC: runs of another kind

The [graphical rehearsals](m0-display-rehearsals.json) have the same identity fields.

| Check | Expected | Observed |
| --- | --- | --- |
| Compare the two graphical runs, which share the nickname `m0-gui` | Their immutable target and run IDs stay distinct. | Run ID, reset hash and overlay ID differ. The target ID is the same, because they tested the same display. |
| Reconcile a graphical run with the teardown receipt of the other, or of a CLI run | A teardown receipt from one run cannot discharge the other. | Refused. For the CLI run the target ID differs too. |

Repeat with `python3 -B -m unittest discover -s tests/display -v` (class `Rehearsals`).

## 2026-12-25 UTC: the approved run beside the rehearsals

[Approved run cli-51797511505-1](https://github.com/Astraive/Scud/actions/runs/51797511505) at `d9dc314563159df699d9582ad1e65aa83b54ecc6`, in a disposable Arch VM under KVM. [Record](m0-cli-approved.json), [receipt](scud-proof-001.md). Its nickname is `m0-cli` too.

| Check | Expected | Observed |
| --- | --- | --- |
| Compare it with A and with B | Their immutable target and run IDs stay distinct. | Run ID, harness revision, reset hash and overlay ID differ from both. The target ID is the same, because the approved pair is the rehearsed one. |
| Reconcile A and B with its teardown receipt, and it with theirs | A teardown receipt from one run cannot discharge the other. | Refused all four times, naming those four fields. No record changed. |
| Reconcile it with its own receipt | Discharged. | No problems, here and at the end of the run. |
| Count the records that name its approval | One. | One. A test refuses a second record with the same comment. The workflow has had one run with an approval up to this date. |

Repeat with `python3 -B -m unittest discover -s tests/proof -v` (class `Approved`).

## Review record

The values of the [approved run](https://github.com/Astraive/Scud/actions/runs/51797511505). Those of the rehearsals follow where they differ.

| Field | Value |
| --- | --- |
| Approved image digest | Guest `sha256:2cdbdced2e493da98397988c0b9d4da21e8d4e4294a9bda51ee17d2df95e246a`, host image SHA-256 `3de1de012f79d1a1f7b06be245563f37074f02502361016419e3dcb35e64cb29`. Both are in the target that [the owner approved](../../docs/decisions/scud-lab-001-approval.md) on 2026-12-24, for the CLI run only. |
| Tool-preparation cutoff | `2026-12-25T14:13:18Z`. Rehearsals: A `2026-12-22T12:59:20Z`; B `2026-12-22T13:07:00Z`. |
| Baseline owner | `@NeerajCodz`, named in the approval. The rehearsals had none. |
| Reset reference | Sealed prepared disk, SHA-256 `69a794f25b80c9bdc8445e1ec61cf180df86d0dac5377347eeeb16720a567015`. Rehearsals: A `c8bbda99fdbbdb5858eae7ffffbc96007fdd4596cc62ca15899ca3256a53a57b`; B `6f52caf062976b96db8cbed37afbd3c4e06d20acffead7bca3a74469f610a15b`. |
| Reviewer | Self-check by the author. Independent review happens on the pull request. |
