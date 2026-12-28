# SCUD-NAT-001: native adapter receipt

[Decision](../../docs/decisions/scud-nat-001.md) · Issues [#22](https://github.com/Astraive/Scud/issues/22), [#23](https://github.com/Astraive/Scud/issues/23), [#25](https://github.com/Astraive/Scud/issues/25), [#26](https://github.com/Astraive/Scud/issues/26), [#30](https://github.com/Astraive/Scud/issues/30) · **2026-12-22 UTC**

The third criterion of SCUD-NAT-001 asks for a review with a maintainer. This receipt is older than that: on 27 December 2026 the owner [approved](https://github.com/Astraive/Scud/issues/22#issuecomment-8123076005) pacman and the Arch root of [target.json](../arch-root/target.json).

## Inputs

| Field | Value |
| --- | --- |
| Revision under test | `782584438cc4f44c67c42915f363780e896f03e1` |
| Run | [Arch root, 51187059314](https://github.com/Astraive/Scud/actions/runs/51187059314/job/158096226000): every check passed |
| Target | [target.json](../arch-root/target.json), SHA-256 `431f84878476757ce9f69b99caa92d8db7e90bc657589fcbddd7e48d9800a32d` |
| Kind of target | **A chroot on a GitHub `ubuntu-24.04` runner**, without a network except to prepare it. Not a virtual machine, not a real host. |
| Starting state | 142 packages; the digest of `pacman -Q` is `3824c8121cb741ebbcbd4816b474e32243f4eec883d824166e30052c18e887b4` |
| Native interface | pacman 7.1.0.r9.g54d9411-4, libalpm 16.0.1 |
| Reviewer | Self-check by the author, Claude. Independent review happens on the pull request. |

Repeat with [run.py](../arch-root/run.py), as [arch-root.yml](../../.github/workflows/arch-root.yml) does. Every check runs in a throw-away copy of the sealed root. The run ends by comparing the sealed root with its first fingerprint and its package digest with the pin; both were equal.

## SCUD-ADAPT-001: the fixture

| Check | Expected | Observed |
| --- | --- | --- |
| Rebuild from the pins | The same packages | The pinned digest matched in this run and in the ones before it |
| Discard a changed copy | The baseline is back | Fingerprint and package digest unchanged |
| Query the root | An inventory | 142 packages, 4 explicit and 138 dependencies |
| A rolling mirror, the archive's `last`, a missing list or a missing digest | Refused | Refused: `test_a_rolling_or_unpinned_input_is_refused` |

## SCUD-ADAPT-002: libalpm

[libalpm-probe](../arch-root/libalpm-probe/src/main.rs) with `alpm` 5.0.2. It never commits.

| Check | Observed |
| --- | --- |
| Lookup | 12 matches for `jq` in 0.19 s, exact sizes 213086 and 492406; 161 installed packages in under 1 ms |
| Prepare `tree` without a lock, then release | Adds `tree 2.3.2-1`, 44562 bytes, with a SHA-256. No `db.lck`. Also works as an ordinary user. |
| Prepare the removal of `jq` | Removes `jq` and `oniguruma` |
| Prepare a package that conflicts with an installed one | `ConflictingDeps`, naming both |
| Prepare with the lock | `db.lck` exists after `trans_init` and is gone after the release |
| A second transaction, or no permission | `HandleLock` |
| Drop the handle that holds the lock | `db.lck` is gone |
| Native files afterwards | Only the modification time of `/var/lib/pacman` differs, from the lock file |
| Start the program where libalpm 16 is missing | Exit 127: `error while loading shared libraries: libalpm.so.16` |
| Build `alpm` 4.0.3 against libalpm 16 | Refused: `does not support libalpm v16.0.1 only v15.x.x is supported` |

## SCUD-ADAPT-003: the command line

| Query | `C` | `de_DE.UTF-8` | Exit |
| --- | --- | --- | --- |
| `-Ss ^jq$` | `extra/jq 1.8.2-1 [installed]` | `extra/jq 1.8.2-1 [Installiert]` | 0 |
| `-Q jq` | `jq 1.8.2-1` | the same | 0 |
| `-Si jq` | `Download Size   : 208.09 KiB`, `Groups : None` | `Größe des Downloads : 208,09 KiB`, `Gruppen : Nichts` | 0 |
| `-Qi jq` | `Install Reason  : Explicitly installed` | `Installationsgrund : Ausdrücklich installiert` | 0 |
| `-Si absent`, `-Qi absent` | `error: package 'absent' was not found` | `Fehler: Paket »absent« wurde nicht gefunden` | 1 |
| `-Ss no-such-package` | nothing | nothing | 1 |

| Preview | Observed |
| --- | --- |
| `-Sp --print-format` for `tree` | `extra tree 2.3.2-1 x86_64 44562` and the SHA-256, the same as from libalpm |
| `-Rsp --print-format` for `jq` | `jq` and `oniguruma`, the same as from libalpm |
| `-Sp --print-format` for the conflicting package | **Lists it and exits with 0. The conflict is not mentioned.** |
| `-S` of that package | Exit 1. The conflict appears only as text, half of it translated. |
| With `db.lck` in place | `-Q` and `-Ss` answer; `-S` fails with `unable to lock database` |
| `-Qi` without an installed database, as root | Creates an empty database, prints nothing, exit 1 |

`-Qi` for all packages took 0.03 s. `scud list` took 0.05 s, `scud search jq` 0.47 s and `scud search lib` 1.27 s, with a debug build.

## SCUD-ADAPT-004: the operations in use

At this revision, `nothing_can_be_applied` in [replies.rs](../../adapters/pacman/tests/replies.rs) asks for a change through the router: `missing-capability`, and pacman is not started. The decision ranks the operations separately.

## Not run

- **Commit through either interface:** not run by Scud or the probe. Retest with SCUD-NAT-005.
- **A virtual machine or a real host, other architectures, other pacman releases:** not run.
- **Review with a maintainer:** missing at this revision. The owner's decision came on 27 December 2026, see above.
