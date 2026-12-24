# SCUD-LAB-003: native inventory calibration receipt

[Comparison](../proof/evidence.py) · [Issue #13](https://github.com/Astraive/Scud/issues/13) · **2026-12-22 UTC**

**Issue still open.** The capture comes from a rehearsal on an unapproved pair, and no baseline owner is named. Both wait on [#10](https://github.com/Astraive/Scud/issues/10); [#11](https://github.com/Astraive/Scud/issues/11) also comes first. An approved run has to repeat it.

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

The graphical run has a baseline with more packages, and calibrates the comparison on its own capture before it uses it. The issue stays open for the same reason.

| Check | Expected | Observed |
| --- | --- | --- |
| The capture in the guest's machine with its rows reordered (VM) | Ordering alone yields an empty delta. | Empty delta. |
| One version changed in a copy of it (VM) | The version change names its package and stops attribution. | `native inventory changed, attribution stopped: zlib (x86_64)` with both versions. |
| Prepare that host again from the same inputs (VM) | The same inventory. | [Both runs](m0-display-rehearsals.json): `5e7b0d899bd7f26af28dc2f459a827a1e889ce35b084dc2a552fb6d9ca21e248`. The host below it had the pinned inventory of the CLI run. |

## Review record

| Field | Value |
| --- | --- |
| Approved image digest | **Missing: none is approved.** The [proposed](../../docs/decisions/scud-lab-001-approval.md) guest digest `sha256:2cdbdced2e493da98397988c0b9d4da21e8d4e4294a9bda51ee17d2df95e246a` was used. Approval is [#10](https://github.com/Astraive/Scud/issues/10). |
| Tool-preparation cutoff | A `2026-12-22T12:59:20Z`; B `2026-12-22T13:07:00Z` |
| Baseline owner | **Missing: none is named.** Only the repository owner can name one. The workflow prepared the baseline. |
| Reset reference | Sealed prepared disk, SHA-256 A `c8bbda99fdbbdb5858eae7ffffbc96007fdd4596cc62ca15899ca3256a53a57b`; B `6f52caf062976b96db8cbed37afbd3c4e06d20acffead7bca3a74469f610a15b` |
| Reviewer | Self-check by the author. Independent review happens on the pull request. |
