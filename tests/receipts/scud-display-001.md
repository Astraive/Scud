# SCUD-DISPLAY-001: display session receipt

[Decision](../../docs/decisions/scud-display-001.md) · [Issue #15](https://github.com/Astraive/Scud/issues/15) · **2026-12-24 UTC**

**Issue still open.** A rehearsal without an approval is no result of it. The owner's [approval](../../docs/decisions/scud-lab-001-approval.md) of 2026-12-24 covers the CLI run only. The one for the graphical run, on [#8](https://github.com/Astraive/Scud/issues/8), comes first, and an approved run has to repeat this.

Two rehearsals of the graphical run in disposable Arch VMs under KVM: A [gui-51513527862-1](https://github.com/Astraive/Scud/actions/runs/51513527862/attempts/1) at `9ac8fe71` and B [gui-51513527862-2](https://github.com/Astraive/Scud/actions/runs/51513527862/attempts/2) at `9ac8fe71`. Both gave the results below unless a row says otherwise. The [records](m0-display-rehearsals.json) have every value.

| Check | Expected | Observed |
| --- | --- | --- |
| Ask logind about the login that has the screen | A named interactive session. | `Service=scud-lab-display`, `Name=scudlab`, `Type=x11`, `Seat=seat0`, `VTNr=7`, `Active=yes`, `Remote=no` |
| Review the grant | One that can be reviewed, and nothing beside it. | `/run/user/1100/scud-lab-xauthority scudlab 600`. A client of the same account without it: `xprop:  unable to open display ':0'`. The server runs as `scudlab` and listens on no TCP port. The cookie itself is in no log. |
| Ask the same about the harness's own SSH login | A headless allocation records Not run, never GUI success. | Refused for its type, seat, terminal, remote login and name: **Not run**. |
| Personal account, other login service, covered or Wayland session (fixture) | Not this session. | Each is refused with its reason. |
| The account | No rights of the operator. | Podman is rootless, and `sudo` is refused. |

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
