# SCUD-LAB-003: native inventory calibration receipt

[Comparison](../proof/evidence.py) · [Issue #13](https://github.com/Astraive/Scud/issues/13) · **2026-12-22 UTC**

The [approved run](#2026-12-25-utc-the-approved-capture) measured the same inventory, byte for byte. The sections before it are from before the approval.

The capture is [host-inventory.txt](../proof/host-inventory.txt): one sorted row of package, architecture, version and install reason for each of 209 native packages, from `LC_ALL=C pacman -Qi` after tool preparation. The harness took it in a disposable Arch VM under KVM. Preparation added 24 packages to the image's 185 and changed none of them.

Rehearsals: A [cli-51063157788-1](https://github.com/Astraive/Scud/actions/runs/51063157788), B [cli-51064655851-1](https://github.com/Astraive/Scud/actions/runs/51064655851).

| Check | Expected | Observed |
| --- | --- | --- |
| Compare the capture with its rows reordered (offline, on the real capture) | Ordering alone yields an empty delta. | Empty delta. |
| Change one native version in a copy (offline, on the real capture) | The version change names its package and stops attribution. | `jq (x86_64): 1.8.2-1 explicit -> 1.8.2-2 explicit`; the guest-install check then answers "native inventory changed, attribution stopped". The committed capture kept its hash. |
| Empty or contradictory capture (synthetic) | Not a match. | Refused with an error. |
| Prepare the host again from the same inputs (VM) | The same inventory. | A and B, and a restored disk in each, gave SHA-256 `3cefea282931b1b18d3c616d29baa5dbf894e8ab03db447555867fab488ab4be`. |

This replaces the two-column `pacman -Q` capture of the [target sheet](../../docs/decisions/scud-lab-001.md) for harness runs, because that one cannot show a changed architecture or install reason. Repeat the offline checks with `python3 -B -m unittest discover -s tests/proof -v` (class `NativeInventory`).

## 2026-12-24 UTC: a second baseline

The graphical run has a baseline with more packages, and calibrates the comparison on its own capture before it uses it.

| Check | Expected | Observed |
| --- | --- | --- |
| The capture in the guest's machine with its rows reordered (VM) | Ordering alone yields an empty delta. | Empty delta. |
| One version changed in a copy of it (VM) | The version change names its package and stops attribution. | `native inventory changed, attribution stopped: zlib (x86_64)` with both versions. |
| Prepare that host again from the same inputs (VM) | The same inventory. | [Both runs](m0-display-rehearsals.json): `5e7b0d899bd7f26af28dc2f459a827a1e889ce35b084dc2a552fb6d9ca21e248`. The host below it had the pinned inventory of the CLI run. |

## 2026-12-25 UTC: the approved capture

[Approved run cli-51797511505-1](https://github.com/Astraive/Scud/actions/runs/51797511505) at `d9dc314563159df699d9582ad1e65aa83b54ecc6`, in a disposable Arch VM under KVM. [Record](m0-cli-approved.json), [receipt](scud-proof-001.md).

| Check | Expected | Observed |
| --- | --- | --- |
| Capture of the approved host after tool preparation (VM) | Sorted rows of package, architecture, version and install reason. | 209 rows, SHA-256 `3cefea282931b1b18d3c616d29baa5dbf894e8ab03db447555867fab488ab4be`. The inventory in the [log](https://github.com/Astraive/Scud/actions/runs/51797511505/job/160132845687) is byte for byte the committed [host-inventory.txt](../proof/host-inventory.txt), so the checks on that file are checks on this capture. |
| That capture with its rows reordered (offline, run in the same job) | Ordering alone yields an empty delta. | Empty delta. |
| One native version changed in a copy of it (offline, run in the same job) | The version change names its package and stops attribution. | `jq (x86_64): 1.8.2-1 explicit -> 1.8.2-2 explicit`, and the guest-install check refuses. No package of the host was changed for this. |
| The four later captures of the run (VM) | The same inventory. | The same hash before the guest, after the installation, before cleanup and after it. |

## Review record

The values of the [approved run](https://github.com/Astraive/Scud/actions/runs/51797511505). Those of the rehearsals follow where they differ.

| Field | Value |
| --- | --- |
| Approved image digest | Guest `sha256:2cdbdced2e493da98397988c0b9d4da21e8d4e4294a9bda51ee17d2df95e246a`, host image SHA-256 `3de1de012f79d1a1f7b06be245563f37074f02502361016419e3dcb35e64cb29`. Both are in the target that [the owner approved](../../docs/decisions/scud-lab-001-approval.md) on 2026-12-24, for the CLI run only. |
| Tool-preparation cutoff | `2026-12-25T14:13:18Z`. Rehearsals: A `2026-12-22T12:59:20Z`; B `2026-12-22T13:07:00Z`. |
| Baseline owner | `@NeerajCodz`, named in the approval. The rehearsals had none. |
| Reset reference | Sealed prepared disk, SHA-256 `69a794f25b80c9bdc8445e1ec61cf180df86d0dac5377347eeeb16720a567015`. Rehearsals: A `c8bbda99fdbbdb5858eae7ffffbc96007fdd4596cc62ca15899ca3256a53a57b`; B `6f52caf062976b96db8cbed37afbd3c4e06d20acffead7bca3a74469f610a15b`. |
| Reviewer | Self-check by the author. Independent review happens on the pull request. |
