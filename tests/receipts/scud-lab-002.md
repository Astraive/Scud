# SCUD-LAB-002: data-sharing boundary receipt

[Decision](../../docs/decisions/scud-lab-002.md) · [Issue #11](https://github.com/Astraive/Scud/issues/11) · **2026-12-22 UTC**

The CLI side was seen again in the [approved run](#2026-12-25-utc-the-approved-cli-run). The two sections before it are fixtures and rehearsals from before the approval.

Two kinds of evidence: offline fixtures, and rehearsal [cli-51064655851-1](https://github.com/Astraive/Scud/actions/runs/51064655851) at revision `37fd6657bf50ee7d73e5c6d094a769a4d07c02d2` in a disposable Arch VM under KVM.

| Check | Expected | Observed |
| --- | --- | --- |
| Compare the CLI and graphical manifests (fixture) | Only the display run requests the named session. | The CLI manifest has no display session and the graphical one names it. Giving the CLI run a session, or taking the graphical one's away, is refused. |
| A manifest that maps an ordinary home (fixture) | A home with personal data disqualifies the target. | `/home/person` is refused as the test home. As shared paths, `/home`, `/home/person`, `/root`, `/var/home/person`, `/mnt/person` and another account's runtime directory are refused. No home was opened; the manifests did not change. |
| Mounts of the real container (VM) | Only declared paths. | 13 bind-mount sources, all declared; the only home was `/home/scudlab`. The [record](m0-cli-rehearsals.json) lists them. |
| Session of the test account (VM) | Rootless Podman, no `sudo`, no display. | A normal SSH login: rootless with a mapped user range, `sudo` refused, no display variable or X11 socket. |
| Graphical run | Its own approved session. | **Not run** on this date, and no approved run since. [Rehearsed](scud-display-001.md) later. |

Two earlier rehearsals stopped on real differences. [The first](https://github.com/Astraive/Scud/actions/runs/51058339559) found two undeclared mounts, `/dev/null` and `/etc/hostname`; Distrobox always makes them, so they are now declared. [The next](https://github.com/Astraive/Scud/actions/runs/51061259533) found a desktop entry and icon that `distrobox create` writes by default; the CLI run now turns them off. It also found Distrobox's empty cache directory, which preparation now creates before the baseline.

Repeat the fixtures with `python3 -B -m unittest discover -s tests/proof -v` (class `Allocation`).

## 2026-12-24 UTC: the graphical side

The graphical manifest is used now, by a [rehearsal](scud-display-001.md) of its own.

| Check | Expected | Observed |
| --- | --- | --- |
| Compare what both runs really asked for (VM) | Only the display run requests the named session. | The CLI rehearsals stop if a display can be reached. The graphical ones name `scud-lab-display`, and only the account's own grant opens it. |
| Mounts of the graphical guest (VM) | Only declared paths. | 13 bind-mount sources, all declared; the only home was `/home/scudlab`. |

## 2026-12-25 UTC: the approved CLI run

[Approved run cli-51797511505-1](https://github.com/Astraive/Scud/actions/runs/51797511505) at `d9dc314563159df699d9582ad1e65aa83b54ecc6`, in a disposable Arch VM under KVM. [Record](m0-cli-approved.json), [receipt](scud-proof-001.md).

| Check | Expected | Observed |
| --- | --- | --- |
| Session of the approved CLI run (VM) | Only the display run requests the named session. | A normal SSH login of `scudlab`, no display variable, no X11 socket, no `sudo`, rootless Podman. Its manifest names no session. |
| Mounts of the approved guest (VM) | Only declared paths, and no ordinary home. | 13 bind-mount sources, all declared. The only home was the synthetic `/home/scudlab`. |
| A manifest that maps an ordinary home (fixture, run in the same job) | A home with personal data disqualifies the target. | Refused, as on 2026-12-22. |

On that date the session of the graphical run had been seen in rehearsals only. The [approved graphical run](scud-feas-003.md) followed on 2026-12-27, with [its own approval](../../docs/decisions/scud-display-001.md).

## Review record

The values of the [approved run](https://github.com/Astraive/Scud/actions/runs/51797511505). Those of the rehearsals follow where they differ.

| Field | Value |
| --- | --- |
| Approved image digest | Guest `sha256:2cdbdced2e493da98397988c0b9d4da21e8d4e4294a9bda51ee17d2df95e246a`, host image SHA-256 `3de1de012f79d1a1f7b06be245563f37074f02502361016419e3dcb35e64cb29`. Both are in the target that [the owner approved](../../docs/decisions/scud-lab-001-approval.md) on 2026-12-24, for the CLI run only. |
| Tool-preparation cutoff | `2026-12-25T14:13:18Z`. Rehearsal: `2026-12-22T13:07:00Z`. Not applicable to the fixtures: they use no tools or host. |
| Baseline owner | `@NeerajCodz`, named in the approval. The rehearsals had none. |
| Reset reference | Sealed prepared disk, SHA-256 `69a794f25b80c9bdc8445e1ec61cf180df86d0dac5377347eeeb16720a567015`. Rehearsal: `6f52caf062976b96db8cbed37afbd3c4e06d20acffead7bca3a74469f610a15b`. Not applicable to the fixtures. |
| Reviewer | Self-check by the author. Independent review happens on the pull request. |
