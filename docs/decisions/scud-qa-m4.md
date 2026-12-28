# SCUD-QA-M4: exports, ownership and the first slice

**Recommendation: Pass for commands and programs that run in a terminal, once M0 to M3 are decided and programs with windows have a recorded disposition.** This is a review by an independent AI agent, not by a person, and not a decision of the owner. The [graphical run](https://github.com/Astraive/Scud/actions/runs/52139534296) of M0, which the owner approved on [#8](https://github.com/Astraive/Scud/issues/8), was made on 27 December and passed ([receipt](../../tests/receipts/scud-feas-003.md)). The gate [#9](https://github.com/Astraive/Scud/issues/9) is not decided yet. Nothing here replaces that decision.

| Field | Value |
| --- | --- |
| Reviewer | Claude, run as a separate agent. It wrote none of the code, tests or receipts that it reviewed. |
| Date | 27 December 2026 |
| Revision | `c442c6619a14845870f02e27bbc191d114f3d838` on `main`. All jobs below ran on it and passed. |
| Gate | [#189](https://github.com/Astraive/Scud/issues/189), milestone M4 |

## Targets

| Short | Job | Target |
| --- | --- | --- |
| SESSION | [A desktop entry in a session of an Arch VM](https://github.com/Astraive/Scud/actions/runs/52125913266/job/161181299155) | An X11 session of an ordinary user in an Arch KVM guest, with Openbox, `xterm` and Podman 6.2.1 |
| VM | [Packages of two authorities in an Arch VM](https://github.com/Astraive/Scud/actions/runs/52125357305/job/161204722825) | Arch KVM guest, pacman 7.1, Podman 6.2.1, roots with Ubuntu 24.04 and Fedora 45 |
| RUNNER | [Packages of two authorities on the runner](https://github.com/Astraive/Scud/actions/runs/52125357305/job/161204722335) | GitHub's Ubuntu machine, Podman 4.9.3, the same roots |

## Results

| Row | Evidence | Observed | Result |
| --- | --- | --- | --- |
| Actual command | VM, RUNNER: [exports.py](../../tests/foreign-root/exports.py) | Exports from two Ubuntu roots and one Fedora root each start the `jq` of their own root, and `jq` stays the host's. Arguments arrive as they are, 4 MB go in and out, the exit code is the program's, and `SIGINT` ends it with 130 and stops the root. | Met |
| Actual visible desktop | SESSION: [run_export.py](../../tests/export-session/run_export.py) | A key started the menu entry with `gio launch`. One new `xterm` window of the host showed `micro` from Scud's root: this reviewer decoded the picture in the log and saw the editor. The process belonged to this export. Its own key closed it with exit code 0, and the screen was as before. With the program moved away, the entry opened nothing, and Scud named the reason. | Met for a program in a terminal. **Limit:** see below. |
| Collisions | VM, RUNNER | A name of the host needs a decision. The desktop IDs of the system are refused. Of two claims at once one wins, five times. A file, link or entry of somebody else stays. | Met |
| Shared and explicit ownership | VM, RUNNER | `manual`, `profile:web` and `project:shop` want one `jq`. A removal waits for the last of them. A library stays because APT needs it. The `jq` of another root has requests of its own. | Met |
| Scoped cleanup | VM, SESSION | A removal takes the exports of that package and no other. A changed entry, a shared icon and a file in `/home` stay. In SESSION the account and the packages of the host were as before at the end. | Met |
| First slice | VM: [slice.py](../../tests/foreign-root/slice.py), [receipt](../../tests/receipts/scud-slice-001.md) | Search, choice, installation, `ubuntu-jq` and removal, with every authority as before at the end | Met, for the target below only |
| Unsupported details open or deferred | [Limits](scud-exp-001.md#limits) of the export decision | **Programs with windows cannot be exported at all.** They are documented as unsupported. No issue and no word of the owner defers them. | **Not met** |

## The first slice is not the whole

Its exact target is an Arch guest with the packages of 15 December 2026, `jq` 1.8.2-1 on the host, and Ubuntu 24.04 with `jq` 1.7.1-3ubuntu0.24.04.4 in Podman 6.2.1, all x86_64. The commands differ from the ones in the [architecture](../architecture/package-management-architecture.md#first-useful-vertical-slice): `ubuntu-updates:jq` instead of `ubuntu:jq`, an explicit name for `ubuntu-jq`, and `scud remove jq --env play`. It says nothing about other packages, roots or machines.

## Attempts to refute it

- SESSION follows the processes from the window through `scud launch` to the program in the container. A window of another program would not pass, and neither does an entry that opens nothing.
- A copy of a retired command file starts nothing, although two other `jq` are there.
- A package that was removed without Scud keeps its request and is not installed again.

## Limits

- Not run: Wayland, GNOME, KDE, a login through a display manager, a physical screen, sound and graphics acceleration.
- The entry needs a terminal on the host. Scud brings none.
- A program sees only directories that are shared with its environment, so a file that is opened with an entry often has no path there.
- The author of the code and this reviewer are both AI agents of the same kind. They can share a blind spot.

## After the review

[#244](https://github.com/Astraive/Scud/pull/244) closes gaps of M5. It is not merged yet and changes no export. SESSION, VM and RUNNER passed again at its commit `a959fba9`: [SESSION](https://github.com/Astraive/Scud/actions/runs/52166549876/job/161311499710), [VM](https://github.com/Astraive/Scud/actions/runs/52166550049/job/161311501095), [RUNNER](https://github.com/Astraive/Scud/actions/runs/52166550049/job/161311501024). So every row has the result of the table, and the last one is still not met: no issue for programs with windows is filed, and nobody has deferred them.

## Next retest

None, if programs with windows are put off to [M8](../project/management/planning/milestones.md) by an issue or by the owner's word. Otherwise SESSION, with a program that opens its own window.
