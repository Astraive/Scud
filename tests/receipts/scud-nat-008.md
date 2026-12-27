# SCUD-NAT-008: update receipt

[Decision](../../docs/decisions/scud-nat-008.md) · Issues [#36](https://github.com/Astraive/Scud/issues/36), [#64](https://github.com/Astraive/Scud/issues/64), [#67](https://github.com/Astraive/Scud/issues/67), [#69](https://github.com/Astraive/Scud/issues/69), [#71](https://github.com/Astraive/Scud/issues/71) · **2026-12-23 UTC**

## Inputs

| Field | Value |
| --- | --- |
| Revision under test | `540e3210e6914dd54945bb4316b254e26e7c74ec` |
| Run | [Arch root, 51271890380](https://github.com/Astraive/Scud/actions/runs/51271890380): every check passed |
| Root | [target.json](../arch-root/target.json): a pinned Arch root on a GitHub runner, **not a virtual machine**. [updates.py](../arch-root/updates.py) uses it with Arch's own lists of 2026-12-15 and a small signed repository that plays the mirror. |
| Guest | The host image of [target.json](../proof/target.json): **a virtual machine with KVM**. [run_native.py](../proof/run_native.py) uses only Arch's own packages. |
| Cohort of the guest | [update.json](../proof/update.json): Arch Linux Archive 2026-12-20, `core` and `extra`, by the SHA-256 of each list |
| Solver | pacman 7.1.0.r9.g54d9411-4 |
| Stand-ins | [replies.rs](../../adapters/pacman/tests/replies.rs) replaces pacman, and [lifecycle/mod.rs](../../adapters/synthetic/tests/lifecycle/mod.rs) the whole backend. |
| Reviewer | Self-check by the author, Claude. Independent review happens on the pull request. |

## Review record

| Field | Value |
| --- | --- |
| Synchronization boundary | Looking at the mirrors writes only `/var/lib/scud/lists`. pacman's lists change only in the pacman run that makes an approved update. |
| Repository cohort | All repositories of `pacman.conf` together, each list by SHA-256 in the plan. In the guest: 2026-12-15 to 2026-12-20. **No owner has approved this cohort or the guest.** The Arch root has an [approval](https://github.com/Astraive/Scud/issues/35#issuecomment-8123076532) of 27 December 2026. |
| Unresolved interventions | In the guest: none. In the root: a foreign package and a provider choice, which block, and a `.pacnew` file and a failed hook, which stay in the receipt. |
| Recovery | The root is an overlay on a sealed directory, and the guest an overlay on the pinned image. Both were thrown away, and the originals kept their fingerprints. Scud has no way back of its own. |

## UPGRADE-001: fetching is not synchronizing

| Expected | Observed |
| --- | --- |
| The fetched lists can get newer while the installed state stays the same. | The fetched list of `lab` had another digest. Contents and dates of pacman's lists, packages, lock and log were equal, in the root and in the guest. |
| No synchronization is hidden behind a lookup. | The same comparison after every preview. An installation still used pacman's own lists. Tracing `scud search`, `info` and `list` shows no attempt to write or connect ([receipt](scud-nat-003.md)). |
| Everybody may plan with them. | Fetched with umask 077, and an ordinary user still got the same plan |
| A failed fetch leaves a complete set. | One list was missing on the mirror: `backend-unavailable`, and the set of before was still in use |

## UPGRADE-002: the whole transition

| Expected | Observed |
| --- | --- |
| The first plan has every change. | Two upgrades, a new dependency and a replacement in the root; six packages, `linux` among them, in the guest. In both, the same versions and files that pacman selected without Scud. |
| What is held back is visible. | `scud-held: ignoring package upgrade (1-1 => 2-1)` in the plan |
| A list that nobody fetches is named. | With `Usage = Search Install Upgrade` for `lab`, the plan was blocked and named that setting. |
| An open intervention blocks. | `installing scud-lib (2-1) breaks dependency 'scud-lib=1-1' required by scud-foreign`, and `2 providers available for scud-virtual`. No actions, the plan ID approved nothing, and pacman's lists were untouched. Once settled, the update worked. |

## UPGRADE-003: no part of an update

| Expected | Observed |
| --- | --- |
| The user sees the way on. | pacman's lists were newer than the packages. Installing an outdated and a new package ended with `partial-upgrade` and named `scud sources refresh` and `scud update`. |
| Nothing is synchronized or upgraded alone. | pacman's log had no new line, and its lists and packages were equal. The approval of an older list was void: `stale-plan`. |

## UPGRADE-004: a complete update

| Expected | Observed |
| --- | --- |
| The outcome accounts for each planned transition. | In the root and in the guest, the differences in the receipt, the installed packages and the plan were the same. pacman had exactly the planned lists, although the mirror in the root had newer ones by then. Nothing was outdated, apart from the package that is held back. |
| The updated system works. | The guest restarted with its new kernel 7.3.9-arch1-1 and the same packages |
| An open decision or failed hook stays visible. | `/etc/scud-tool.conf.pacnew` in the result, in the receipt and in `scud history`. A failed hook gives `needs-repair`, although pacman reported a success. So does a hook that pacman did not start, because its `Depends` was not met. |
| A held lock stops it. | Another program took the lock just before pacman wanted it: `backend-busy` and `not-applied`, with the same lists and packages |
| An interruption is told apart. | Ended after the lists and before the packages: `not-applied`, with a note about the lists. Ended between the packages: `needs-repair` with 5 of 8 changes. Installations were refused, and the next update made the rest. |

## Not run

- **A real computer:** not run. Retest when a maintainer names one.
- **A `.pacnew` file, a held package or a power cut during an update in the guest:** not run there. The root has the first two, and killed programs instead of the power cut.
- **Mirrors that need `XferCommand` or signed lists:** not run. pacman handles both by its own configuration.
