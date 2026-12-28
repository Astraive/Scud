# SCUD-NAT-001: read pacman through its command line

**Decision: the native adapter runs `pacman`, `pacman-conf` and `vercmp`.** It does not link libalpm. This record covers search, exact package info and the installed inventory. [SCUD-NAT-005](scud-nat-005.md) decided later how to prepare and apply a change, with the same programs.

This record also covers SCUD-ADAPT-001 to SCUD-ADAPT-004. The [receipt](../../tests/receipts/scud-nat-001.md) has the measurements. It was written by Claude. On 27 December 2026 the owner [approved](https://github.com/Astraive/Scud/issues/22#issuecomment-8123076005) pacman for Arch, with the Arch root below as its test system.

## Target matrix

| Field | Value |
| --- | --- |
| System | Arch Linux, x86_64, as the root of a chroot on a GitHub `ubuntu-24.04` runner. Not a virtual machine or a real host. |
| Packages | Arch Linux Archive snapshot 2026-12-15, repositories `core` and `extra`, by the digest of each package list |
| Start | Bootstrap archive 2026.12.01 by digest, then upgraded to the snapshot |
| Native interface | pacman `7.1.0.r9.g54d9411-4`, libalpm 16.0.1 |
| Binding compared | `alpm` 5.0.2 with `alpm-sys` 5.0.1 |
| Benign packages | `jq` (explicit) with `oniguruma` (dependency), and two empty packages that the harness builds |

All pins are in [target.json](../../tests/arch-root/target.json). A mirror's current repository is no anchor: two runs could select different packages. The harness refuses a snapshot without a date and any input without a digest.

**Restore point.** The prepared root is sealed. Each check gets a writable overlay that is thrown away, and the run ends by comparing the sealed root with its first fingerprint. The digest of `pacman -Q` is pinned too, so a rebuilt root has to hold the same packages.

This fixture is separate from the host and guest pair of [SCUD-LAB-001](scud-lab-001-approval.md), whose approval covers one run of another proof and not this fixture.

## What was compared

| Operation | pacman command line | libalpm binding |
| --- | --- | --- |
| Search and info | Works. `-Ss` gives repository, name and version in any locale. The other fields exist only as text with labels. Sizes are rounded. | Works, with typed fields and exact sizes. |
| Inventory | Works. `-Qi` has every field. Reasons are text. | Works. The `alpm` crate has no value for an unknown reason. |
| Version comparison | `vercmp`, one short process for each match of a search with a version | Function call |
| Preview of an installation | `-Sp --print-format` gives exact packages, sizes and digests, but **says nothing about conflicts** and exits with 0. | `trans_prepare` gives additions and removals and names the conflict. |
| Preview of a removal | `-Rsp --print-format` gives the exact packages. | The same |
| Errors | Exit code 0 or 1 and translated text. A search without a match is 1 without a message. | Typed |
| Lock | Queries and previews ignore `db.lck`. A real change fails while it exists. | `trans_init` takes it, unless told not to, and fails with `HandleLock` while it exists. Releasing or dropping the handle frees it. |
| Without an installed database | As root, it creates an empty one and reports nothing. | Not measured |

Two locales showed what is stable: the search headers, `-Q`, the values themselves and the exit codes. Labels, `None`, decimal separators, dates, reasons and error messages are translated. **Translated text alone cannot establish an exact plan**, and the structured preview omits conflicts, so that preview alone cannot supply a plan for SCUD-NAT-005.

Limits of the binding:

- A program that links libalpm does not start where that version is missing. Even `scud --version` would fail, which the [command contract](scud-core-001.md) rules out, and so would every Scud until it is rebuilt after an update of libalpm's major version.
- The binding for libalpm 15 refuses to build against 16. **An unsupported version is a reason to stop, not something to try.**
- The `alpm` crate is licensed GPL-3.0 and Scud MIT, so a linked Scud could not be distributed under the MIT license alone.
- It does not read `pacman.conf`.

## Ranking

This was the state before SCUD-NAT-005.

| Need | Better | State |
| --- | --- | --- |
| Lookups | Command line: enough fields, no build or license cost | **In use** |
| Read-only preparation | libalpm: it reports conflicts and removals | Measured, not in Scud |
| Binding a plan to exact artifacts | Both give a SHA-256 before the download | Not proven through to a commit |
| Changing packages | Neither has been tested | **Disabled** |
| Locks | Both respect `db.lck` | Only read: Scud reports an inventory as unavailable while the lock exists |

The router refuses a capability that the adapter does not report before the adapter is called, so an unproven operation cannot run because queries work. A separate helper program that links libalpm would keep both limits above out of `scud`.

## How the adapter stays strict

- It runs the programs by absolute path, with an empty environment and the C locale, in which pacman prints the text of its source.
- It accepts pacman 7 only. Another major version is an error until its output has been tested.
- A reply with an error message, a missing field, a repeated label or fewer records than expected is an error. It is never a shorter result.
- Before every query it checks that the installed database exists and has a version, because pacman would otherwise create one, even for a search. After an inventory it checks that no program changed it in the meantime and that every package was reported.
- It reports only the lists that pacman searched. A repository whose `Usage` leaves out searches is never called searched.
- Pacman counts a package without a recorded reason as explicit. Scud reports what pacman says, and `unknown` when pacman names none or one that it does not know.
- `arch` is the source of everything that `pacman.conf` enables, third-party repositories included. A policy that allows `arch` allows those too.

## Unavailable or not decided

No refresh, upgrade, recovery or offline plan. Other architectures, pacman forks and other major versions were not tested. Another program could change the packages between two of Scud's queries; Scud notices that or reports the state before it.
