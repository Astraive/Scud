# SCUD-NAT-005: plan and apply a change with pacman itself

**Decision: Scud talks to the interactive pacman.** It lets pacman prepare the transaction, reads what pacman selected at the question whether to go on, and agrees only if that is exactly the approved plan. This covers SCUD-NAT-005 to SCUD-NAT-007 and their child tickets. The [command line reference](../reference/command-line.md#changing-packages) describes the behavior, and the [receipt](../../tests/receipts/scud-nat-005.md) has the observations. It was written by Claude. On 27 December 2026 the owner [approved](https://github.com/Astraive/Scud/issues/35#issuecomment-8123076532) pacman for Arch, with the Arch root of [target.json](../../tests/arch-root/target.json) as its test system. That decided which program Scud uses. No person has reviewed the steps below one by one.

## Why not another way

| Way | Reason |
| --- | --- |
| `pacman -S --print` | It leaves out conflicts and takes the first of several providers without a word. Scud uses it only for the file names and digests, and compares it with the transaction. |
| `pacman -S --noconfirm` | It resolves the package name again and nobody sees the result before it happens. |
| A helper that links libalpm | It has typed answers, but Scud would have to rebuild everything that pacman does around a transaction: its configuration, keys, downloads, hooks and log. It would need the GPL-3.0 license and a rebuild for every libalpm version. It stays the fallback if pacman's text turns out to be too unstable. |

At the question, pacman holds its lock, its answer is final and nothing has changed. No other moment has all three.

## How a change goes

1. **Rehearsal.** pacman prepares the transaction on the real databases, but with its lock and log in a temporary directory. `checkupdates` from Arch's `pacman-contrib` works the same way. Scud hangs up at the question. An ordinary user can do this too, in a user namespace of `unshare`.
2. **Plan.** The plan has the exact actions, files and digests, everything that they depend on, and the signature policy. Its ID names all of that. Costs are shown but not part of the ID.
3. **Approval.** Somebody answers on the terminal, or the command line names the ID. An approval has the user, the plan and the time. There is no option that accepts any plan.
4. **Verification.** `pacman -Sw` downloads the files into its cache and checks them under its own policy. A power cut can leave a file in the cache without all of its contents. pacman offers to delete it, Scud agrees and lets it download once more. If that fails too, the answer is `verification-failed`. Scud measures each file and compares it with the plan. A repository that does not require trusted signatures blocks the plan.
5. **Second look.** The whole plan is made again. If anything is different, the old approval is void and the answer names what changed.
6. **Record.** The plan, the approval, the evidence and the packages before the change are stored, synchronized and read back. Without that, pacman is not started.
7. **Change.** pacman runs for real. At its question, Scud checks once more that pacman holds its lock, that all inputs are the same and that the transaction is the plan. Otherwise it hangs up, which pacman takes for a no.
8. **Observation.** Scud reads the installed packages again. They decide the outcome, not pacman's exit code.

## Choices

| Question | Choice |
| --- | --- |
| How does a stale plan tell what changed, if only its ID is known? | The ID starts with three short digests, of pacman with its configuration, the installed packages and the package lists. Only the whole SHA-256 after them decides whether two plans are the same. |
| Which package does a bare name mean? | The one of the first repository in `pacman.conf`, as in pacman. The plan names it. |
| How does the record find its way to pacman's log? | pacman logs its own command line. Scud gives it a configuration file that includes the real one and has the operation ID in its path. |
| What if Scud is killed? | pacman writes to a file and not to Scud, and runs in its own process group, so it finishes what it has started. The record has no result, and `scud reconcile` looks for one. It never finds a plain success: pacman logs the end of a transaction before its last hooks, and only their start. Scud names them. |
| What if pacman is killed or the power fails? | The same. If every package is there but the transaction did not end properly, the outcome is `needs-repair`, because scripts may be missing. So it is if only a hook before the first package had started. [`scud repair`](scud-txn-002.md) goes on from there. |
| Can a failure mean that nothing was changed? | Only until pacman gets its yes. After that Scud takes no text for that, because scripts of packages print into the same output. The installed packages decide. |
| Which locale? | C.UTF-8. It has the same untranslated text as C, and in C pacman cannot unpack a file whose name is not ASCII. |
| Who removes pacman's lock? | pacman, or the administrator. Never Scud. |
| Why one JSON file per operation and not SQLite? | As for the [inventory](scud-nat-004.md): each record is read and written whole. |
| Where? | `/var/lib/scud/operations`, because all users share the native packages. Everybody can read it, like pacman's log. |

**Partial upgrades are refused.** If any package is older than the package lists, or the plan would change the version of an installed one, the plan is blocked and points to the [update of the whole system](scud-nat-008.md). Packages that `IgnorePkg` holds back do not count; that is the administrator's own decision.

## What it depends on

- pacman's untranslated text, in version 7 only. Any question, count or line that Scud does not know ends the attempt before a change.
- The questions on the terminal do not say whether a package restarts a service or needs a restart of the system. Both are reported as unknown.
- Without Scud there is no proof that pacman's last hooks finished. After an interruption the answer is `needs-repair`, even if pacman went on and ended well, and `scud repair` runs them again.
