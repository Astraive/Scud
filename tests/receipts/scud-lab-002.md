# SCUD-LAB-002: data-sharing boundary receipt

[Decision](../../docs/decisions/scud-lab-002.md) · [Issue #11](https://github.com/Astraive/Scud/issues/11) · **2026-12-22 UTC**

**Issue still open.** Its third criterion is not met: the target pair is not approved and no baseline owner is named. Both wait on [#10](https://github.com/Astraive/Scud/issues/10). What follows is fixtures and a rehearsal on the unapproved pair.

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

The graphical manifest is used now, by a [rehearsal](scud-display-001.md) of its own. The issue stays open for the same reason.

| Check | Expected | Observed |
| --- | --- | --- |
| Compare what both runs really asked for (VM) | Only the display run requests the named session. | The CLI rehearsals stop if a display can be reached. The graphical ones name `scud-lab-display`, and only the account's own grant opens it. |
| Mounts of the graphical guest (VM) | Only declared paths. | 13 bind-mount sources, all declared; the only home was `/home/scudlab`. |

## Review record

| Field | Value |
| --- | --- |
| Approved image digest | **Missing: none is approved.** The [proposed](../../docs/decisions/scud-lab-001-approval.md) guest digest `sha256:2cdbdced2e493da98397988c0b9d4da21e8d4e4294a9bda51ee17d2df95e246a` was used. Approval is [#10](https://github.com/Astraive/Scud/issues/10). |
| Tool-preparation cutoff | `2026-12-22T13:07:00Z` in the rehearsal. Not applicable to the fixtures: they use no tools or host. |
| Baseline owner | **Missing: none is named.** Only the repository owner can name one. The workflow prepared the baseline. |
| Reset reference | Sealed prepared disk of the rehearsal, SHA-256 `6f52caf062976b96db8cbed37afbd3c4e06d20acffead7bca3a74469f610a15b`. Not applicable to the fixtures. |
| Reviewer | Self-check by the author. Independent review happens on the pull request. |
