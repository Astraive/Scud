# SCUD-QA-M3: one catalog and the way to a source

**Recommendation: Pass with the limits below, once M0 to M2 are decided.** This is a review by an independent AI agent, not by a person, and not a decision of the owner. The [graphical run](https://github.com/Astraive/Scud/actions/runs/52139534296) of M0, which the owner approved on [#8](https://github.com/Astraive/Scud/issues/8), was made on 27 December and passed ([receipt](../../tests/receipts/scud-feas-003.md)). The gate [#9](https://github.com/Astraive/Scud/issues/9) is not decided yet.

| Field | Value |
| --- | --- |
| Reviewer | Claude, run as a separate agent. It wrote none of the code, tests or receipts that it reviewed. |
| Date | 27 December 2026 |
| Revision | `c442c6619a14845870f02e27bbc191d114f3d838` on `main`. All jobs below ran on it and passed. |
| Gate | [#156](https://github.com/Astraive/Scud/issues/156), milestone M3 |

## Targets

| Short | Job | Target |
| --- | --- | --- |
| VM | [Packages of two authorities in an Arch VM](https://github.com/Astraive/Scud/actions/runs/52125357305/job/161204722825) | Arch KVM guest with its own pacman 7.1 and Podman 6.2.1. Real lists of Arch and Ubuntu 24.04. |
| CHROOT | [Scud against pacman](https://github.com/Astraive/Scud/actions/runs/52125357243/job/161185408103) | The Arch root of [target.json](../../tests/arch-root/target.json), with real lists of Arch, Ubuntu 24.04 and openSUSE Leap 15.6 |
| RUNNER | [Packages of two authorities on the runner](https://github.com/Astraive/Scud/actions/runs/52125357305/job/161204722335) | GitHub's Ubuntu machine. It has no pacman, so it counts for no row about two authorities. |

## Results

| Row | Evidence | Observed | Result |
| --- | --- | --- | --- |
| Both authorities | VM: [routing.py](../../tests/foreign-root/routing.py), [slice.py](../../tests/foreign-root/slice.py) | Arch's `jq` 1.8.2 and Ubuntu's `jq` 1.7.1 are two candidates, each with its source, version and age. The state of each authority was read with its own tools. | Met |
| Explicit route | VM | `ubuntu-updates:jq` goes into the root of that release and nowhere else. APT plans the version and file that the source lists. | Met |
| Default route | VM, CHROOT | A plain `jq` is Arch's, and the plan names the others as `native-preferred` | Met |
| Reuse of a root | VM | A fitting root is taken, one that can reach a project is not taken by itself, and two that fit are a question. A new root is only proposed. Two that accept the same proposal at once get one root. | Met |
| Dry run | VM, CHROOT | No package, repository, container or operation changed. The files of pacman have the same contents and dates. | Met |
| Bounded freshness | VM: [freshness.py](../../tests/foreign-root/freshness.py) | Without a network the lists keep their old time. With the clock eight days ahead a search warns, no match is no evidence of absence, and `install ubuntu-updates:jq` ends with `stale-metadata`, also with the ID of a plan from before. A refresh repairs it. | Met for configured sources. **Limit:** the lists of pacman and of a root have no age limit. Their date is shown. |
| No hidden fallback | VM | A disabled source, a root that is gone, missing lists and a library that does not fit are each a refusal of their own. The host was not asked in any of them, although it had a `jq`. | Met |
| Conflicts explained | CHROOT, VM | pacman's own conflict and APT's unmet dependency are in the answer, with the names | Met |
| Unsupported routes | [Limits](scud-cat-001.md#limits) of the catalog decision | See below | Met, because they are named |
| A listing is no installation | CHROOT: [catalog.py](../../tests/arch-root/catalog.py) | openSUSE is searched and nothing more. No row above counts it. | Met |

## Routes that are not supported

- **Nothing can be installed from an RPM source.** openSUSE Leap can only be searched.
- **Fedora cannot be a source**, because it does not sign `repomd.xml`. A Fedora package needs an environment that exists already.
- **Debian and Kali as configured sources: Not run.** They have the code of Ubuntu's source. Their environments are tested in [M2](scud-qa-m2.md).
- Lists that are not compressed with gzip, and repositories with a password.

## Attempts to refute it

- After every step the packages and repositories of the host and of each root were compared line by line. A control changed one reason in pacman's database, and the comparison noticed it.
- A key that pacman trusts signs nothing for Ubuntu, and pacman did not get Ubuntu's key.
- The host's `oniguruma` was removed and put back, and APT's plan stayed the same. So no root counts a library of the host.

## Limits

- **The age is that of the fetch.** Ubuntu and openSUSE sign no end date, so the first fetch accepts an old list that has a valid signature. `publishedAt` shows how old it is.
- Expiry depends on the clock of the machine.
- The author of the code and this reviewer are both AI agents of the same kind. They can share a blind spot.

## Next retest

VM, when a source of another distribution is to be called supported: `scud sources approve`, search, install and remove with a real Debian source.
