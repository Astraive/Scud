# SCUD-DISPLAY-002: foreign window receipt

[Harness](../display/run_display.py) · [Issue #17](https://github.com/Astraive/Scud/issues/17) · **2026-12-24 UTC**

**Issue still open.** A rehearsal without an approval is no result of it. The owner's [approval](../../docs/decisions/scud-lab-001-approval.md) of 2026-12-24 covers the CLI run only. The one for the graphical run, on [#8](https://github.com/Astraive/Scud/issues/8), comes first, and an approved run has to repeat this.

Two rehearsals of the graphical run in disposable Arch VMs under KVM: A [gui-51513527862-1](https://github.com/Astraive/Scud/actions/runs/51513527862/attempts/1) at `9ac8fe71` and B [gui-51513527862-2](https://github.com/Astraive/Scud/actions/runs/51513527862/attempts/2) at `9ac8fe71`. Both gave the results below unless a row says otherwise. The [records](m0-display-rehearsals.json) have every value.

![The screen of the virtual machine: a calculator on a black background](m0-display-window.png)

The picture is what QEMU's graphics card showed in A, SHA-256 `f03160fc404226d0a78bb27d607fa3a06923fa2753c5d42c23686fbda65bad0f`. B had the same picture, byte for byte.

| Check | Expected | Observed |
| --- | --- | --- |
| From the package to the entry | The guest's package record leads to the exported action. | dpkg gives `/usr/bin/galculator` and `galculator.desktop` to `galculator`. The one new launcher of the host has `Exec=/usr/bin/distrobox-enter -n scud-lab-gui-51513527862-1 --  galculator`. |
| Press the key of the session that opens the entry | One observed window corresponds to the intended guest process. | One new window: `Galculator`, `IsViewable`, 331 by 343. Its process is in the container's mount namespace, has the root `ubuntu 24.04` and runs `/usr/bin/galculator`. 107912 of its 113533 pixels on the screen were not as before. |
| Press the key that closes it | A normal exit. | The window and the process were gone, Podman recorded exit code 0 for the command of the launch, and every pixel of the screen was as before. |
| Take the program away in the guest and press the key again | A registered entry without a window is not a pass. | The entry was still there and was started. No window came in 15 seconds: `0 new windows, not one`. The program was put back. |
| A second window, a hidden one, another class, process, root or owner, or a screen without a change (fixture) | No pass. | Each is refused with its reason. |

**Attempts that stopped:** [the first](https://github.com/Astraive/Scud/actions/runs/51505633538) at files that nobody had declared, the font cache of the guest's GTK; they are declared now. [The second](https://github.com/Astraive/Scud/actions/runs/51507669539) because Podman listed two ended commands of the guest and the harness did not know which one was the launch, so it now only counts commands that were not there before the key, and [the fourth](https://github.com/Astraive/Scud/actions/runs/51511524926) because the window closed while the harness asked about it. Both were faults of the harness. [The third](https://github.com/Astraive/Scud/actions/runs/51509277709) passed, on a trial branch.

## Review record

| Field | Value |
| --- | --- |
| Session protocol | X11, session `scud-lab-display` of `scudlab` on `seat0`, terminal 7, in the virtual machine |
| Application identity | `galculator` of Ubuntu 24.04, `/usr/bin/galculator`; the guest's dpkg: `galculator (amd64): absent -> 2.1.4-1.2build2 installed` |
| Observation of the window | One window, `Galculator`, 331 by 343 at 474, 236; seen, closed on request, exit code 0 |
| Teardown result | `complete` in both, A `2026-12-24T05:22:06Z`, B `2026-12-24T05:33:44Z` |
| Approved image digest | **Missing: none is approved for a graphical run.** The [guest digest of the CLI run](../../docs/decisions/scud-lab-001-approval.md) `sha256:2cdbdced2e493da98397988c0b9d4da21e8d4e4294a9bda51ee17d2df95e246a` was used. |
| Tool-preparation cutoff | A `2026-12-24T05:16:16Z`; B `2026-12-24T05:27:07Z` |
| Baseline owner | **Missing: none is named for a graphical run.** Only the repository owner can name one. The workflow prepared the baseline. |
| Reset reference | Sealed disk with the display, SHA-256 A `230cbfd41095adddfd6d84ff7170e449d0cf7ff1489132135994c4dd7a425cdb`; B `bd68ac438fee41788ebb90599f2d186ea06f91e622342ebd3cc9a068d8d3b8d5` |
| Reviewer | Self-check by the author, Claude. Independent review happens on the pull request. |
