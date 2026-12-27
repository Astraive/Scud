# SCUD-LAB-002: data-sharing boundary of the M0 proof

**Boundary of the approved CLI run and of the approved graphical run.** Each has its own approval: [CLI](scud-lab-001-approval.md), [graphical](scud-display-001.md). [Issue #11](https://github.com/Astraive/Scud/issues/11). The virtual machine is the boundary. Inside it, Distrobox shares the host session and home with the guest on purpose, so nothing between that host and that guest counts as isolation.

The two allocation manifests are [allocation-cli.json](../../tests/proof/allocation-cli.json) and [allocation-gui.json](../../tests/proof/allocation-gui.json). The CLI one is used by the harness of the CLI run, and the graphical one by [that of the graphical run](scud-display-001.md), which was rehearsed from 2026-12-24 and [approved and run](../../tests/receipts/scud-feas-003.md) on 2026-12-27. The `status` line in the graphical manifest is older than that.

| Resource | CLI run | Graphical run |
| --- | --- | --- |
| Home | `/home/scudlab`, synthetic, created with the disposable machine | The same rule, in its own machine |
| Runtime directory | `/run/user/1100` of that account | The same |
| Host root and devices | `/`, `/dev`, `/sys`, `/tmp` and the host's name files, as Distrobox mounts them. Reached with the test account's rights only. | The same |
| Display | **None.** The run stops if a display variable or X11 socket exists. | [A dedicated X11 server](scud-display-001.md) inside the disposable machine, never a personal session. It needs its own approval. |
| Installer permission | A separate operator account may use `sudo`, and only before the cutoff. The test account has none. APT is root only inside the rootless guest. | The same |
| Test-owned resources | Container, guest image, launcher, disposable marker | Container, guest image, desktop entry, disposable marker |
| Teardown owner | The run that created them, under [its own identity](scud-lab-004.md) | The same |

## Rules

1. Only the graphical run may request a display session, and it must name one.
2. A manifest may declare only the synthetic home and the fixed paths that Distrobox itself shares. Anything else, so any other home wherever it lies, disqualifies the target. The check compares paths. It never opens a home to look for personal data. `/` is one of the fixed paths, so another home on that host would be closed to the guest by file permissions only; the prepared machine has the operator's account and no personal one.
3. A path that the created container mounts but the manifest does not declare stops the run before the guest installs anything for the proof.
4. `distrobox create` writes a desktop entry and an icon by default. The CLI run turns that off with `--no-entry`, because launchers belong to the graphical run. That one turns it off too, and exports one entry on purpose.
5. The graphical run declares every file that it may write in the home, in [display.json](../../tests/display/display.json). A guest application writes there like any other program of the account.

`allocation_problems` in [evidence.py](../../tests/proof/evidence.py) applies rules 1 to 3. The [receipt](../../tests/receipts/scud-lab-002.md) has the observations.
