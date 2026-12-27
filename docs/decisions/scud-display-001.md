# SCUD-DISPLAY-001: display session of the graphical proof

**Proposed. Nobody has approved it.** [Issue #15](https://github.com/Astraive/Scud/issues/15). A graphical run needs a named interactive session that nobody uses for anything else. This page defines one inside the disposable virtual machine, and has the text with which the repository owner would approve it. The [harness](../../tests/display/run_display.py) runs as a rehearsal until then. A rehearsal tests the harness. It is no result of [#8](https://github.com/Astraive/Scud/issues/8), and says `rehearsal` in its record.

## The session

| Field | Value |
| --- | --- |
| Name | `scud-lab-display`, the name under which logind knows the login |
| Protocol | X11: Xorg on terminal 7 of `seat0`, display `:0`, with Openbox as the window manager |
| Owner | The synthetic account `scudlab`, which has no `sudo`. Xorg runs with the account's rights too. |
| Screen | The virtual machine's own graphics card and keyboard, which only the harness uses. **It is no physical screen**, and nobody sits in front of it. |
| Grant | One cookie in `/run/user/1100/scud-lab-xauthority`, which only the account can read. A client without it is refused, and nothing listens on the network. The guest gets the grant because Distrobox shares that directory and the environment of the caller. |
| Application | `galculator` of Ubuntu 24.04, a calculator that needs no network and opens no file |
| Launch path | A key of the session opens the exported desktop entry with `gio launch`. No command of the harness starts the application. |

[display.json](../../tests/display/display.json) pins all of this with the added host packages and the inventory that has to result from them. It names the [host and guest](scud-lab-001-approval.md) of the CLI run by their target ID and changes nothing about them. The harness first prepares exactly that host, then adds the display and seals the result as a baseline of its own.

What the guest may reach is in the [allocation](scud-lab-002.md) of the graphical run. The machine is the boundary: X11 lets every client of a display read the input and the windows of the others, so a session with personal programs in it is never a target.

## What counts

1. **The session comes first.** logind has to report the name, account, type, seat, terminal and that it is active and not remote. For any other login, such as the harness's own over SSH, the graphical result is **Not run**. It is no failure and never a pass.
2. **A window counts, not a launcher.** After the key, exactly one new window has to be there and viewable. The process that owns it has to run in the guest's container and root, from the file that the guest's package database gives to the application. The picture that the machine's graphics card shows has to differ where the window is.
3. **The end is observed.** Another key asks the window to close. Then the window and the process are gone, Podman recorded exit code 0 for the command that the launch started, and the screen is as before the launch.
4. **Launchers are compared in a fresh session.** The machine is restarted after the removal, and every desktop entry and file of the account is compared with the state before. An entry of this run that is left is named and blocks the sign-off.
5. **Everything that the run may write in the home is declared.** Another changed file stops the run before the removal.

## What the owner would post

A comment on [issue #8](https://github.com/Astraive/Scud/issues/8), from the owner's own account, with the GitHub login of the accountable person in the last line:

```text
I approve one disposable graphical proof run of this exact target for SCUD-DISPLAY-001.

Target ID: 14d1cbf2c959f26216442a13b01ba19cb8511577e2b5f3945caea0de0816a909
Scope: Graphical run only
Baseline owner: @<login>
```

Then start the workflow **M0 display proof** on `main` with that comment's ID as `approval-comment`. The ID is the SHA-256 of `display.json`, so any change needs a new approval. The [rules for the comment](scud-lab-001-approval.md#what-the-owner-would-post) are those of the CLI run, and an approval of either run is none of the other. The CLI run came first, with [its own approval](scud-lab-001-approval.md) of the pair for that run only. The harness does not check that: before starting the graphical run, a person has to check that the CLI approval and [its run](https://github.com/Astraive/Scud/actions/runs/51797511505) exist. This text still has to be posted.

## Limits

One application, one protocol and one window manager in a virtual machine. Sound, GPU acceleration, Wayland, a desktop environment's menu, a physical screen and other applications are **Not run**. No Scud command takes part.
