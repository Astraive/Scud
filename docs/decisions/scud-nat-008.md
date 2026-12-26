# SCUD-NAT-008: update the whole system, or nothing

**Decision: an update is one plan for every package, made from package lists that Scud fetched for itself.** pacman's own lists change only inside the pacman run that also updates the packages. This covers SCUD-NAT-008 and SCUD-UPGRADE-001 to SCUD-UPGRADE-004. It builds on [how Scud plans and applies a change](scud-nat-005.md). The [receipt](../../tests/receipts/scud-nat-008.md) has the observations. It was written by Claude; the review by a maintainer is still open.

## The boundary

On Arch, the installed packages and pacman's lists belong together. A newer list without the update makes every later installation a partial upgrade, which Arch does not support. So Scud has two different operations:

| Operation | What it changes | Command |
| --- | --- | --- |
| **Looking at the mirrors** | Only `/var/lib/scud/lists`. pacman's lists, packages, lock and log stay as they are. | `scud sources refresh` |
| **Synchronizing pacman** | pacman's lists and every outdated package, in one pacman run after one approval | `scud update` |

Nothing else fetches or changes a list. `scud search`, `scud info`, `scud list`, `scud install` and `scud remove` use the lists that pacman has.

| Request | Answer |
| --- | --- |
| Install a package while pacman's lists are newer than the installed packages, for example after `pacman -Sy` | Refused with `partial-upgrade`. The message names the way on: `scud sources refresh`, then `scud update`. |
| Install a newer version of one package alone | The same, or `package-not-found` if only the fetched lists have it |
| Update some packages only | Not possible. `scud update` takes no package. |
| Update while one of the environment's sources is not permitted | Refused with `source-refused` |

**Allowed source and target:** the environment `native` with pacman 7, and all repositories that `pacman.conf` enables, taken together. Each has to require trusted signatures. This was tested on x86_64 with Arch's `core` and `extra` and a test repository.

## How an update goes

1. **Fetch.** `pacman -Sy` runs with a database directory of its own, as `checkupdates` from Arch's `pacman-contrib` does. pacman checks the lists under its own policy. The new set replaces the old one with one rename, so nobody sees a mixed one. If a list cannot be fetched, the old set stays.
2. **Plan.** pacman prepares `-Su` on the installed packages and the fetched lists. The plan has every upgrade, new dependency, replacement and removal, each file by SHA-256, and each list by SHA-256. It also shows pacman's warnings, for example about packages that `IgnorePkg` holds back.
3. **Approval, files, second look, record.** As for every change. The files are in pacman's cache before pacman's lists change.
4. **Change.** `pacman -Syyu` runs with pacman's effective configuration and one addition: the fetched lists are the first server of each repository. pacman takes over exactly the planned lists by itself, prepares the transaction and asks. Scud says yes only if pacman holds its lock and the lists and packages are the planned ones.
5. **Observation.** Every planned transition is compared with the installed packages.

## What stops it, and what stays open

| Case | Result |
| --- | --- |
| A foreign package needs an old version, several packages provide a new dependency, or something is protected or unsigned | The plan is blocked and has no way around it. Not even the rest is updated. Somebody settles it and asks for a new plan. |
| A package takes the place of an installed one, by `replaces` or by a conflict | The plan shows the removal and its successor. The approval covers it. |
| pacman put a new configuration file beside a changed one | The update succeeds with the warning `configuration-pending`. The receipt keeps the file names, so `scud history` still shows them. |
| A script or hook failed or could not be started, although pacman reports a success | `needs-repair`. Every error that pacman prints after the approval counts. The missing step may be the one that builds the boot image. |
| pacman ended between the lists and the packages | `not-applied`, with a note that the lists may be the new ones. Installations are refused until the update is made. `scud update` offers it again. |
| pacman ended between two packages | `needs-repair` with every difference. [`scud repair`](scud-txn-002.md) installs these packages again and makes the rest. |

## Choices

| Question | Choice |
| --- | --- |
| Why not let `pacman -Syu` fetch the lists? | The mirror may have changed since the approval. Then the plan would be void, and pacman would have new lists without an update. |
| Why does Scud not copy the lists into pacman's directory? | pacman writes its own files, checks the signatures and holds its lock. Scud never writes there. |
| Why does fetching need root? | There is one set for the machine, in a directory that only root may write. Reading and planning need no root. |
| What if the mirror moves on after the fetch? | The update still goes to the planned lists. If a file is gone from the mirror, nothing changes, and a new fetch gives a new plan. |
| What if only the lists changed? | They are taken over as a plan without packages. Otherwise a new package could not be installed. |
| Which package has the reason of a replaced one? | pacman gives it to the successor that the repository names. The plan says so. |

## Limits

- **Arch announces manual steps on its website.** Scud does not read them. Look at <https://archlinux.org/news/> before an update.
- pacman does not always say which script or hook failed. Its log has what it printed.
- pacman releases its lock for a moment between the lists and the transaction. Another program could start in between; Scud notices any difference before it says yes.
- There is no automatic way back. Coordinated recovery and several environments at once belong to a later milestone.
