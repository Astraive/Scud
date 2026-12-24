# SCUD-LAB-005: teardown rehearsal receipt

[Harness](../proof/run_proof.py) · [Issue #14](https://github.com/Astraive/Scud/issues/14) · **2026-12-22 UTC**

**Issue still open.** These are rehearsals on an unapproved pair, so they do not count as its result, and no baseline owner is named. Both wait on [#10](https://github.com/Astraive/Scud/issues/10); [#12](https://github.com/Astraive/Scud/issues/12) and [#13](https://github.com/Astraive/Scud/issues/13) also come first. An approved run has to repeat them.

Rehearsed twice in disposable Arch VMs under KVM: A [cli-51063157788-1](https://github.com/Astraive/Scud/actions/runs/51063157788) at `dd0f0d9cef440416ce48c609283852a78926c3fb` and B [cli-51064655851-1](https://github.com/Astraive/Scud/actions/runs/51064655851) at `37fd6657bf50ee7d73e5c6d094a769a4d07c02d2`. Both gave the results below. The [records](m0-cli-rehearsals.json) list what each run owned before teardown.

The comparison covers the native inventory, pacman's transaction log, the resolution of `jq` and `ubuntu-jq`, every file of the test account outside Podman's storage directory, and Podman's own lists of containers, images and volumes.

| Check | Expected | Observed |
| --- | --- | --- |
| Remove only the listed resources: container, volumes, image, launcher, and the run directory with its disposable marker | The preserved marker and native snapshot agree with baseline. | Verdict `complete`: no owned resource left, nothing else changed. The preserved marker beside them kept its content. The native inventory kept SHA-256 `3cefea282931b1b18d3c616d29baa5dbf894e8ab03db447555867fab488ab4be`. |
| Then add a file that the allocation does not list | An unowned residual file triggers review rather than broad cleanup. | Verdict `review`, naming only `/home/scudlab/unrelated-residual`. The harness left that file and the preserved marker in place. |
| Sealed disks after the run | Unchanged. | The prepared reset and vendor image kept their hashes. |

**Limits:** Podman's storage directory, `/run` and `/dev/shm` are not compared file by file. The virtual machine is discarded at the end, so this shows accounting inside it, not cleanup of a kept machine.

## 2026-12-24 UTC: teardown after a graphical run

[Two rehearsals](m0-display-rehearsals.json) of the graphical run removed more kinds of resources and looked again after a new start of the machine. The issue stays open for the same reason.

| Check | Expected | Observed |
| --- | --- | --- |
| Remove only the listed resources beside a preserved marker and a preserved launcher | The preserved marker and native snapshot agree with baseline. | `complete`. Both were kept, and the native inventory was the one from before. |
| Then add a file that the allocation does not list | An unowned residual file triggers review rather than broad cleanup. | `review`, naming only `/home/scudlab/unrelated-residual`, which stayed. |

## Review record

| Field | Value |
| --- | --- |
| Approved image digest | **Missing: none is approved.** The [proposed](../../docs/decisions/scud-lab-001-approval.md) guest digest `sha256:2cdbdced2e493da98397988c0b9d4da21e8d4e4294a9bda51ee17d2df95e246a` was used. Approval is [#10](https://github.com/Astraive/Scud/issues/10). |
| Tool-preparation cutoff | A `2026-12-22T12:59:20Z`; B `2026-12-22T13:07:00Z` |
| Baseline owner | **Missing: none is named.** Only the repository owner can name one. The workflow prepared the baseline. |
| Reset reference | Sealed prepared disk, SHA-256 A `c8bbda99fdbbdb5858eae7ffffbc96007fdd4596cc62ca15899ca3256a53a57b`; B `6f52caf062976b96db8cbed37afbd3c4e06d20acffead7bca3a74469f610a15b` |
| Reviewer | Self-check by the author. Independent review happens on the pull request. |
