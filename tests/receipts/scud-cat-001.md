# SCUD-CAT-001 to 003: receipt for sources of other distributions

[Decision](../../docs/decisions/scud-cat-001.md) · Issues [#129](https://github.com/Astraive/Scud/issues/129), [#130](https://github.com/Astraive/Scud/issues/130), [#131](https://github.com/Astraive/Scud/issues/131), their child tickets, the choice of an environment in [#132](https://github.com/Astraive/Scud/issues/132), and the previews of [#138](https://github.com/Astraive/Scud/issues/138), [#139](https://github.com/Astraive/Scud/issues/139) and [#154](https://github.com/Astraive/Scud/issues/154) · **2026-12-23 UTC**

## Inputs

| Field | Value |
| --- | --- |
| Revision under test | `d773e3045a0de7f18e60db403b2b17dd85c68af2` |
| Run | [Arch root, 51344962313](https://github.com/Astraive/Scud/actions/runs/51344962313) and [Rust workspace, 51344962446](https://github.com/Astraive/Scud/actions/runs/51344962446) |
| Root | [target.json](../arch-root/target.json): a pinned Arch root on a GitHub runner, **not a virtual machine**. [catalog.py](../arch-root/catalog.py) uses it with pacman 7.1.0.r9.g54d9411-4. |
| Ubuntu | 24.04, suite `noble`, `main` and `universe` for `amd64`, published 2024-04-25, `InRelease` SHA-256 `cdb2f31d809f589719a53c6ad15f255b27569c4059542ada282aaa21b8e164b0`, signed by `F6ECB3762474EDA9D21B7022871920D1991BC93C` |
| Environments | [routing.py](../foreign-root/routing.py) with real Ubuntu 24.04 roots on [Podman 4.9.3 on a runner](https://github.com/Astraive/Scud/actions/runs/51344962342/job/158625717218) and [Podman 6.2.1 in an Arch **KVM guest**](https://github.com/Astraive/Scud/actions/runs/51344962342/job/158625716767), which also has the real pacman. Two sources: `noble`, and `noble-updates` as published on 2026-12-23 |
| openSUSE | Leap 15.6, `oss` for `x86_64`, published 2024-06-20, `repomd.xml` SHA-256 `ca2653101b9afba6656aea529109ba0c0f1ca1a92aa8614e7c887fda5264c230`, signed by `AD485664E901B867051AB15F35A2F86E29B700A4` |
| Test repositories | [catalog/mod.rs](../../adapters/synthetic/tests/catalog/mod.rs), [rpm.rs](../../adapters/synthetic/tests/catalog/rpm.rs) and [install.rs](../../adapters/synthetic/tests/catalog/install.rs) sign small repositories with a new key for each test and run the whole command line. The native side is [synthetic](../../adapters/synthetic/src/lib.rs). `curl`, `gpg` and `gpgv` are real. The files have the names below. |
| Clock | The tests set it, starting at 2026-12-23T04:26:40Z. The Arch root has the runner's. |
| Reviewer | Self-check by the author, Claude. Independent review happens on the pull request. |

No owner has approved the sources of Ubuntu and openSUSE or the environments. The Arch root has an [approval](https://github.com/Astraive/Scud/issues/35#issuecomment-8123076532) of 27 December 2026. In the Arch root, the fingerprints were compared with those written into `catalog.py`.

## Identity and versions

| Ticket | Expected | Observed |
| --- | --- | --- |
| CAT-001 | Equal names and versions of different authorities stay apart. | `jq 1.7.1-2` from pacman's stand-in, Ubuntu and Fedora fixtures: three candidates with their own source, ecosystem, distribution, release and architecture (`three_authorities_with_the_same_text_stay_three_packages`). In the Arch root: Arch's, Ubuntu's and openSUSE's real `jq`. |
| CAT-001 | No identity collides silently. | Two different files for one name, version and architecture refuse the set: `source-identity-collision`. |
| KEY-001 | One candidate has an instance in each environment, and none where it was never installed. | Two environments with different versions, and `[]` for an uninstalled one: `one_candidate_has_an_instance_in_each_environment`. |
| KEY-002 | Unknown fields stay unknown, beside the raw record. | An unreadable size and a missing license are `null`, and `raw` is the record, byte for byte. In the Arch root it equals the one in Ubuntu's list, read without Scud. |
| KEY-002 | No license permits passing a package on. | `redistributable` is `null`, also for an RPM that states `MIT AND ICU`. |
| KEY-003 | CPU names stay traceable, and do not replace an ABI. | `amd64` and `x86_64` keep their spelling beside `cpu: x86_64`. The Ubuntu package cannot go into the native environment: `source-conflict`. |
| KEY-004 | Each order is the native one. | 22 Debian pairs against `dpkg`, 20 RPM pairs against `rpm`, both in both directions ([version.rs](../../crates/scud-catalog/src/version.rs)). pacman's versions go to `vercmp`, checked in [native.rs](../../adapters/pacman/tests/native.rs). |
| KEY-004 | Versions of two systems have no order. | `jq>=1.7` over several of them: `version-incomparable` for search, info and install. `1.0a` and `1.0+` have the opposite order in Debian and RPM. |
| KEY-005 | Only listed packages share a group, and its label is no package. | `arch:jq` and `ubuntu-24.04:jqlang` do, `ubuntu-24.04:jq` does not. Installing the label ends with `application-no-package`. |

## The index

Every result has the review record of these tickets: `snapshot.revision`, `fetchedAt`, `lastAttempt` and the reason for a gap.

| Ticket | Expected | Observed |
| --- | --- | --- |
| INDEX-001 | Another source keeps its generation. | Refreshing one of two sources left every field of the other the same: `each_source_has_a_set_of_its_own`. |
| INDEX-002 | Repeated records count once, and an incomplete set never becomes current. | One record and one repetition. A truncated list, a record without its fields and a wrong digest left the set of before, and the search kept its two matches. A set whose list was emptied or deleted on the disk is `unavailable`, and a refresh of the same signed file repaired it: `a_changed_set_on_disk_is_not_believed_and_a_refresh_repairs_it`. |
| INDEX-003 | At most two sources at a time, and a timeout is no empty result. | Three sources, one of them sleeping: never more than two `curl` at once. The others worked, `source-timeout` for the slow one, and no warning for the one without a match. A first mirror that hangs leaves time for the second. |
| INDEX-004 | Every filter holds, and no match repeats. | Eight of nine matches in pages of three: the same list as in one piece. An environment that did not answer is not counted as installed. |
| INDEX-005 | A failure does not reset the age. | Three days later: `fetchedAt` unchanged beside the failed attempt, `retained`. After eight days: `expired`. |
| INDEX-006 | An offline search starts nothing. | With the repository gone and every program replaced by a counter: two matches with their date, no program started, and contents and dates of all files equal. In the Arch root, the searches ran without a network. |
| INDEX-006 | A missing cache is no proof of absence. | `source-unavailable` and `insufficient-evidence`, and `package-not-found` only with a complete current list |
| CAT-002 | Searching changes nothing native. | Contents and dates of pacman's lists, packages, configuration, keyring, lock and log were equal in the Arch root. |

## Trust

| Ticket | Expected | Observed |
| --- | --- | --- |
| SOURCE-001 | An ID has one authority. | Two meanings in one file, in two files, or against an environment stop every command. |
| SOURCE-002 | The approval names who, what and when, and covers no sibling. | The approved source has user, date and policy. The one beside it was never asked. A no, a look and another revision approved nothing. |
| SOURCE-003 | A new key ends the old policy. | The old set and approval did not count, metadata by the old key was refused, and the new set names the new revision. The record still has all five events. A date counts only within one authority: an older list is fine for another suite or key, and refused for the same one, also after the repositories changed (`dates_are_compared_within_one_authority`). |
| SOURCE-004 | Disabling removes nothing. | The packages were the same, each new request was refused with the reason, and the preview listed the packages from that source. In the Arch root it had exactly the names of `pacman -Qqn`. |
| SOURCE-005 | An equal mirror serves the same set, and one that lags is refused. | The same revision from another address. The older one gave `source-mirror-lags` with both dates. |
| CAT-003 | The wrong release, an unapproved source and expired metadata are refused, each with its reason. | Eleven cases for Debian's format and seven for RPM's, one of them a list without a package for this architecture. Metadata dated a day ahead: `source-metadata-not-yet-valid`. |
| CAT-003 | Keys do not move between authorities. | pacman did not get Ubuntu's key. A repository signed by a key that pacman trusts was refused for Ubuntu. openSUSE's own copy of its key beside Leap 15.6 has expired and was refused too ([run 51277902404](https://github.com/Astraive/Scud/actions/runs/51277902404)); the test uses the current copy. |

## Previews

| Ticket | Expected | Observed |
| --- | --- | --- |
| EXPLAIN-001 | Text and JSON have the same root and changes, and a missing solution is no empty one. | The same plan ID, environment and packages. Without an environment both say that nothing was solved. |
| EXPLAIN-002 | A conflict names both sides and its root. | pacman itself: `scud-rival-1-1 and scud-tool-1-1 are in conflict`, in `native`. No other root was chosen or its packages offered as a dependency. |
| EXPLAIN-003 | A missing environment gives an incomplete preview without an ID. | It names Ubuntu 24.04 for amd64 and the size of the one package. No program was started, no backend was asked, and there was nothing to approve. |

## Choosing an environment

| Ticket | Expected | Observed |
| --- | --- | --- |
| CAT-004 | An explicit Ubuntu candidate goes to its root and never to the host. | In the KVM guest, `ubuntu-updates:jq` was planned as `ubuntu:noble-updates/jq=1.7.1-3ubuntu0.24.04.4` in the only environment of that release, with the file that the source lists. After the approval dpkg had `jq`, `libjq1` and `libonig5` more, `jq` ran there, and the digests of pacman's database, lists and keyring were the same. |
| CAT-004 | What cannot be used has no substitute. | A source that is off: `no-eligible-candidate`. `--env native`: `source-conflict`. An environment without package lists: `backend-unavailable`. One whose root was deleted: `failed`. `ubuntu-24.04:jq`, which needs an older library than the root prefers: `plan-blocked`. The host was not asked in any of these cases. |
| CAT-004 | A plain name explains its choice. | `jq` was `arch:extra/jq`, `selected`. Both of Ubuntu's were `native-preferred`. |
| CAT-004 | Two environments that fit are a question. | `target-ambiguous`, and `--env work` answers it. Nothing was changed. |

## A real source that gets too old

Of 2026-12-25, from revision `a3271a983ddf79db6c3db8498c0c6f5bd9b18f1d`, by [freshness.py](../foreign-root/freshness.py) in [an Arch VM](https://github.com/Astraive/Scud/actions/runs/51809323311/job/160170392366), a **KVM guest** with the real pacman and a real Ubuntu 24.04 root. The sources were Ubuntu's `noble` and `noble-updates` with the default `max_age_days` of 7, fetched from Ubuntu's own server a minute before. The clock is the one of the whole machine, set with `date`, and the network was closed for the whole machine by a route.

| Step | Expected | Observed |
| --- | --- | --- |
| On the day of the refresh | A complete list can show an absence. | Both `fetched`. An unknown name: `package-not-found`. `ubuntu-updates:jq` had a plan. |
| Without a network | A failed refresh keeps what was there, with its age. | `source-unavailable` for both, then `retained` with the same `fetchedAt`. |
| The clock 8 days ahead | Age alone ends the trust in a list. | Both `expired` with the same `fetchedAt`, also after another failed refresh. |
| `scud search ubuntu-updates:jq` | What there was, and that it is old | `jq` with `source-metadata-old`: "too old to say what there is now", in JSON and as text |
| `scud search` and `scud info` for an unknown name | No proof of absence | `insufficient-evidence` |
| `scud install ubuntu-updates:jq`, the same with the plan of before, and `scud install libjq1` | No package and no substitute | `no-eligible-candidate`, with `stale-metadata` for every candidate and no target. Contents of pacman's database and lists, `pacman -Q`, dpkg's list in the root, the containers and Scud's history were what they were. |
| `scud install tree --dry-run` | The host's own package is no substitute but the first choice for a plain name. | `arch:extra/tree` was `selected`, and both of Ubuntu's were `stale-metadata`. |
| The clock and the network right again, `scud sources refresh` | It works again. | Both `fetched` with a new time, `package-not-found` for the unknown name, and the plan of the first step installed `jq` in the root. |

## Not run

- **Installing a package of an `rpm` source:** there is no environment for one.
- **A real computer:** not run. openSUSE was only read in the Arch root, not in a virtual machine.
- **Debian's own servers and `security` suites:** not run. The end date that Debian's metadata has is only in the test repositories.
- **A key that was really revoked:** not run. An expired one was.
