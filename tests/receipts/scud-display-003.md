# SCUD-DISPLAY-003: desktop artifacts receipt

[Harness](../display/run_display.py) · [Issue #19](https://github.com/Astraive/Scud/issues/19) · **2026-12-24 UTC**

**Issue still open.** A rehearsal without an approval is no result of it. The owner's [approval](../../docs/decisions/scud-lab-001-approval.md) of 2026-12-24 covers the CLI run only. The one for the graphical run, on [#8](https://github.com/Astraive/Scud/issues/8), comes first, and an approved run has to repeat this.

Two rehearsals of the graphical run in disposable Arch VMs under KVM: A [gui-51513527862-1](https://github.com/Astraive/Scud/actions/runs/51513527862/attempts/1) at `9ac8fe71` and B [gui-51513527862-2](https://github.com/Astraive/Scud/actions/runs/51513527862/attempts/2) at `9ac8fe71`. Both gave the results below unless a row says otherwise. The [records](m0-display-rehearsals.json) have every value.

| Check | Expected | Observed |
| --- | --- | --- |
| Before the guest | A list of the launchers and native packages. | 4 desktop entries, one of them an unmanaged one in the account's own directory. The native inventory with the display has SHA-256 `5e7b0d899bd7f26af28dc2f459a827a1e889ce35b084dc2a552fb6d9ca21e248`. |
| After the launch | No unmanaged entry is overwritten. | One entry more, and no other changed. The native inventory was the same directly after the installation and before the removal. |
| Remove the container, its volumes, the image and the run's directory, leave the entry, and start the machine again | Any remaining test-owned action is named and blocks signoff. | `a launcher of this run is left: /home/scudlab/.local/share/applications/scud-lab-gui-51513527862-1-galculator.desktop`, verdict `incomplete`. |
| Remove what this run wrote, and start the machine again | The original launcher list and inventory survive teardown. | The same 4 entries with the same digests, the same native inventory, the same files of the account and the same transaction log of pacman: `complete`. |

**What a guest application writes in the shared home:** besides the entry and icons, its own settings in `~/.config/galculator` and a font cache in `~/.cache/fontconfig`. The run removes them because it knows that they were not there before.

**Limits:** the display's own lock and socket in `/tmp` are new after every start and left out. Podman's storage directory, `/run` and `/dev/shm` are not compared file by file. The machine is thrown away at the end.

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
