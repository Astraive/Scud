# M0 graphical proof: receipt of the approved run

[Harness](../display/run_display.py) · [Record](m0-display-approved.json) · [Approval and session](../../docs/decisions/scud-display-001.md) · **2026-12-27 UTC**

One receipt for four issues, because one run made all their observations: [SCUD-FEAS-003](https://github.com/Astraive/Scud/issues/8), [SCUD-DISPLAY-001](https://github.com/Astraive/Scud/issues/15), [SCUD-DISPLAY-002](https://github.com/Astraive/Scud/issues/17) and [SCUD-DISPLAY-003](https://github.com/Astraive/Scud/issues/19).

| Identity | Value |
| --- | --- |
| Run | [gui-52139534296-1](https://github.com/Astraive/Scud/actions/runs/52139534296), [job log](https://github.com/Astraive/Scud/actions/runs/52139534296/job/161224982093), workflow **M0 display proof** started on `main` |
| Revision | `c442c6619a14845870f02e27bbc191d114f3d838` |
| Status | `approved`, by [comment 8123692487](https://github.com/Astraive/Scud/issues/8#issuecomment-8123692487) of `NeerajCodz`, `2026-12-27T15:22:26Z` |
| Target ID | `14d1cbf2c959f26216442a13b01ba19cb8511577e2b5f3945caea0de0816a909`, on the host and guest pair `ab5d5db47a3d5b869e40ad6523baa19bfe99a8e8b3c640715f7bd53e6bf4da3e` |
| Host | Arch Linux x86_64 in a disposable VM under KVM, on a GitHub-hosted Ubuntu 24.04 runner. pacman `7.1.0.r9.g54d9411-4`, Podman `6.2.1-1` (rootless), Distrobox `1.8.2.6-1`, crun `1.31-1`, kernel `7.3.8-arch1-1`, Xorg `21.1.26-1`, Openbox `3.6.1-14` |
| Guest | Ubuntu 24.04, `docker.io/library/ubuntu@sha256:2cdbdced2e493da98397988c0b9d4da21e8d4e4294a9bda51ee17d2df95e246a` |

The [record](m0-display-approved.json) is the text that the log printed, unchanged. Statements below that are not in the record come from the log. GitHub deletes logs after a time, so the lines that matter are quoted here.

## Before the guest

- **Inventory.** The host had the 209 packages of the CLI baseline and 83 more for the display, and no version of the 209 had changed. All 292 have the pinned SHA-256 `5e7b0d899bd7f26af28dc2f459a827a1e889ce35b084dc2a552fb6d9ca21e248`.
- **Launchers.** Four desktop entries: `lstopo`, `openbox` and `org.gnupg.pinentry-qt` in `/usr/share/applications`, and `scud-lab-preserved.desktop` in the account's own directory. The last one stands for an entry that is not from this run.
- **What the guest may reach.** It mounted 13 host paths, all of them [declared](../proof/allocation-gui.json). They include the synthetic home, `/tmp` and `/run/user/1100`, which has the grant of the display. That is shared access, not isolation.

## SCUD-DISPLAY-001: the session

| Check | Expected | Observed |
| --- | --- | --- |
| Ask logind about the login that has the screen | A named interactive session. | `Service=scud-lab-display`, `Name=scudlab`, `Type=x11`, `Seat=seat0`, `VTNr=7`, `Active=yes`, `Remote=no` |
| Review the grant | One that can be reviewed, and nothing beside it. | `/run/user/1100/scud-lab-xauthority scudlab 600`. Without it, a client of the same account got `xprop:  unable to open display ':0'`. Xorg runs as `scudlab` and listens on no TCP port. The account has no `sudo`. |
| Ask the same about the harness's own SSH login | A headless allocation records Not run, never GUI success. | Refused: `['Type is tty, not x11', 'Seat is missing, not seat0', 'VTNr is 0, not 7', 'Remote is yes, not no', 'Service is sshd, not scud-lab-display']`, then `PASS a headless login is Not run, not a graphical result`. |

## SCUD-DISPLAY-002: the window

![The screen of the virtual machine: a calculator on a black background](m0-display-window.png)

The log has the picture that QEMU's graphics card showed, as text, with SHA-256 `f03160fc404226d0a78bb27d607fa3a06923fa2753c5d42c23686fbda65bad0f`. It is byte for byte the picture of the rehearsals, which was already here.

| Check | Expected | Observed |
| --- | --- | --- |
| Install `galculator` with APT in the guest, then compare every row of both sides, before any cleanup | Only guest records change. | Guest: `galculator 2.1.4-1.2build2` and `libquadmath0 14.2.0-4ubuntu2~24.04.2` were added, as APT had planned, and nothing else changed. Host: the same inventory hash. |
| From the package to the entry | The guest's package record leads to the exported action. | dpkg gives `/usr/bin/galculator` and `galculator.desktop` to `galculator`. The host has one new launcher, with `Exec=/usr/bin/distrobox-enter  -n scud-lab-gui-52139534296-1  --   galculator`. No other entry changed. |
| Press the key of the session that opens the entry | One observed window corresponds to the intended guest process. | No window before, one after: `Galculator`, `IsViewable`, 331 by 343 at 474, 236. Its process 7983 is in the mount namespace of the container, has the root `ubuntu 24.04` and runs `/usr/bin/galculator`. 107912 of the window's 113533 pixels on the screen were not as before. |
| Press the key that closes it | A normal exit. | The window and the process were gone, Podman recorded exit code 0 for the command of the launch, and every pixel of the screen was as before. |
| Take the program away in the guest and press the key again | A registered entry without a window is not a pass. | The entry was still there. No window came in 15 seconds: `0 new windows, not one`, and the screen was as before. The program was put back. |

## SCUD-DISPLAY-003: what is left

| Check | Expected | Observed |
| --- | --- | --- |
| Look before anything is removed | The inventory is as before, and every change belongs to this run. | The same inventory hash. The run had written its own directory, the entry, its icons, the settings of the calculator and a font cache. The [record](m0-display-approved.json) lists them under `owned` with the container, its image and its two volumes. |
| Remove the container, its volumes, the image and the run's directory, leave the entry, and start the machine again | Any remaining test-owned action is named and blocks signoff. | Verdict `incomplete`: `a launcher of this run is left: /home/scudlab/.local/share/applications/scud-lab-gui-52139534296-1-galculator.desktop`. |
| Remove what this run wrote, and start the machine again | The original launcher list and inventory survive teardown. | Verdict `complete`: the four entries have the digests from before, the inventory has the same hash, nothing owned is left and nothing else changed. |
| Then add a file that is not from this run | It is not cleaned up. | Verdict `review`, naming only `/home/scudlab/unrelated-residual`. That file and an older marker were kept. |

No unexpected host change was found. The machine was thrown away after the job.

## Review record

| Field | Value |
| --- | --- |
| Session protocol | X11, session `scud-lab-display` of `scudlab` on `seat0`, terminal 7, in the virtual machine |
| Application identity | `galculator` of Ubuntu 24.04, `/usr/bin/galculator`, in container `cba344346b05ee5d2f7ffdd12f3c76b203ff48d240662f7c4d0c711125468e92`; dpkg: `galculator (amd64): absent -> 2.1.4-1.2build2 installed` |
| Observation of the window | One window, `Galculator`; seen, closed on request, exit code 0 |
| Teardown result | `complete`, `2026-12-27T16:53:48Z` |
| Approved image digest | Guest `sha256:2cdbdced2e493da98397988c0b9d4da21e8d4e4294a9bda51ee17d2df95e246a`, host image SHA-256 `3de1de012f79d1a1f7b06be245563f37074f02502361016419e3dcb35e64cb29`. The approved target names this pair by its ID. |
| Baseline | Owner `@NeerajCodz`; cutoff `2026-12-27T16:46:36Z`; sealed reset SHA-256 `c126ae0685b2b45cc2ddefaa4922de662c89b836a4a9ca9d42da45d93ffa338f` |
| Reviewer | Self-check by the author, Claude. Independent review happens on the pull request. |

Nothing is omitted. Repeat the offline checks of this record with `python3 -B -m unittest discover -s tests/display -v` (class `Approved`).

## Limits

- One run, one application, one protocol, one window manager and one architecture.
- **The host was a virtual machine and its screen a virtual one.** The picture comes from QEMU's emulated graphics card. No physical computer, monitor or graphics card took part, and nobody sat in front of it: the harness pressed the keys and read the screen.
- Distrobox installed its own packages in the guest before the guest baseline was taken. They are not part of the comparison.
- Podman's storage directory, `/run` and `/dev/shm` were not compared file by file. The display's own lock and socket in `/tmp` are new after every start and left out.
- GitHub shows which account posted the approval, not who typed it.
- **Not run**, each on its own: sound, GPU acceleration, Wayland, a physical screen, a desktop environment's menu, other applications, other distributions, the [M0 gate](https://github.com/Astraive/Scud/issues/9) and any Scud command.
