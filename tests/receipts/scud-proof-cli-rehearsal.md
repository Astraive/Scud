# M0 CLI proof: rehearsal receipt

**Rehearsal, not the proof.** The target pair is [proposed, not approved](../../docs/decisions/scud-lab-001-approval.md), so [SCUD-FEAS-002](https://github.com/Astraive/Scud/issues/7), [SCUD-PROOF-001](https://github.com/Astraive/Scud/issues/16), [SCUD-PROOF-002](https://github.com/Astraive/Scud/issues/18) and [SCUD-PROOF-003](https://github.com/Astraive/Scud/issues/20) stay open and the approved run is **Not run**. This shows that the harness can make every observation those issues ask for.

**2026-12-22 UTC**, in disposable Arch VMs under KVM on GitHub-hosted Ubuntu 24.04 runners. A is [cli-51063157788-1](https://github.com/Astraive/Scud/actions/runs/51063157788) at `dd0f0d9cef440416ce48c609283852a78926c3fb`; B is [cli-51064655851-1](https://github.com/Astraive/Scud/actions/runs/51064655851) at `37fd6657bf50ee7d73e5c6d094a769a4d07c02d2`. Both gave these results. The full [records](m0-cli-rehearsals.json) hold the container IDs, times and paths.

| Step | Expected | Observed |
| --- | --- | --- |
| Guest identity and package record | One container supplies the release and the `jq` record. | In one container, by ID: Ubuntu 24.04, and dpkg owns `/usr/bin/jq` as `jq 1.7.1-3ubuntu0.24.04.3`. |
| Install `jq` with APT | Only guest records gain `jq` and its dependencies. | The guest gained `jq`, `libjq1` and `libonig5`, exactly what APT planned. All 209 native rows were unchanged immediately after, before any cleanup. |
| Unrelated native change (offline fixture on the real capture) | Invalidates the comparison. | Refused, naming the changed package. No real host package was changed. |
| Both commands in fresh login shells, one JSON file | Different providers, the expected value. | `ubuntu-jq` is the guest's launcher and read Ubuntu 24.04's `/etc/os-release`. `jq` is `/usr/bin/jq` from the native `jq 1.8.2-1` and read Arch's. Both returned the expected value. |
| An alias of the same name that points to native `jq` | Fails even with correct output. | Correct value, refused: it resolves to `native:jq` and read Arch's root. |
| Remove the guest, leave the launcher | Cleanup stays incomplete. | Verdict `incomplete`: `ubuntu-jq` still resolved in a fresh shell. |
| Finish cleanup | The alias is gone and native `jq` resolves as before. | Verdict `complete`. `ubuntu-jq` is absent. `jq` is still `/usr/bin/jq`, owned by the native package. |
| Native inventory | Equal at every point. | SHA-256 `3cefea282931b1b18d3c616d29baa5dbf894e8ab03db447555867fab488ab4be` before the guest, after the install, before cleanup and after it. |

**Limits:** no display, desktop, other architecture, physical machine or Scud command was tested. Distrobox shares the test home and session with the guest; this is not isolation. Each run also installed Distrobox's own guest packages from the pinned Ubuntu snapshot before the guest baseline was taken; that baseline was the same in both runs, 348 packages.

**To finish the four issues:** the owner approves the pair, then one dispatch of the workflow **M0 CLI proof** with that approval. Its record says `approved` and names the approver and baseline owner.
