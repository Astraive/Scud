# SCUD-RPM-001: packages of a Fedora environment

**Decision: Fedora 45 with its own DNF 5. DNF stores the whole transaction, Scud reads and checks it, and DNF then replays exactly that.** It covers SCUD-RPM-001 to SCUD-RPM-005 and lives in `adapters/dnf`. The steps, the plan, the approval and the receipt are the ones of [the native packages](scud-nat-005.md). The [receipt](../../tests/receipts/scud-rpm-001.md) has the observations. It was written by Claude; the review by a maintainer is still open.

## The approved tuple

| Field | Value |
| --- | --- |
| Release | Fedora 45. Fedora supports it until about a month after Fedora 47, so until about the end of 2027. |
| Image | `registry.fedoraproject.org/fedora:45`, Fedora's own registry, used only as `sha256:278bbb80…` ([images.json](../../crates/scud-runtime/images.json)) |
| Repositories | `fedora`, `updates` and `fedora-cisco-openh264`, each through Fedora's own metalink |
| Key | `/usr/share/pki/rpm-gpg/RPM-GPG-KEY-fedora-45-x86_64` of the image |
| Architecture | x86_64. The digest for aarch64 is in the list and was compared with the registry, but such a root has never run. |

## Which interface

What was needed, and what the approved image has:

| Needed | DNF 5.4.10 with RPM 6.1.0 |
| --- | --- |
| A plan that a program can read completely | `--store=<directory>` writes `transaction.json` and every package file, and changes nothing. |
| Applying that plan and no other | `dnf5 replay <directory>` |
| Installed packages with epoch and release | `rpm --query --queryformat` |
| Why a package is installed | `dnf5 repoquery --installed` |
| The files of a package, and what it requires and provides, for [exports and `scud why`](scud-exp-001.md) | `rpm --query` with `--list`, `--queryformat` and `--whatprovides` |
| The end of a transaction, also after an interruption | `dnf5 history list --json`, where `--comment` leaves the ID of the operation |

Scud asks for the versions when it builds the root and records them. It does not take `dnf` to mean these abilities: Fedora's older DNF 4 and the small `microdnf` have the same purpose and not the same interface. If one of the calls above fails, that is an error. Nothing falls back to reading tables that are made for people, or to RPM alone.

## Which package

A package is its name, **epoch, version, release** and architecture. `2:9.2.1514-1.fc45` and `9.2.1514-1.fc45` are different versions, and an epoch of 0 is the only one that is left out, as RPM does it. The same text is in lists, plans, receipts and the requests to DNF. If somebody asks for a version without its epoch, there is no such package.

## Two checks

| What | How | What it proves |
| --- | --- | --- |
| Lists | The metalink comes from Fedora over TLS and names the digest of `repomd.xml`. That names the digest of each list. | That the lists are the ones that Fedora offers now. **They have no signature**, and the plan does not say so. |
| Packages | Each file needs an OpenPGP signature by the one approved key. Scud checks with a key database that has nothing else in it. DNF and RPM check again with `_pkgverify_level all`. | That Fedora built the package. |

Neither replaces the other. A package that a perfect list names, but whose signature does not fit, is `verification-failed`. A changed list offers nothing, however well the packages are signed.

The repositories count as they are in force, wherever DNF got its settings from. A repository without the check of signatures or certificates, with a fixed address, with a certificate of its own, or with another metalink or key is `unapproved-source`.

## Plan and change

| Step | How |
| --- | --- |
| Solve | DNF stores the transaction in the root. Each action needs a word in Scud's plan: install, upgrade, downgrade, remove, replaced by. Anything else, and every group or file that does not fit, is an error and no plan. |
| Verify | DNF stores it once more, and it has to have the same actions. Then the signature and the digest of each file are taken. |
| Last look | The stored files are measured once more, right before `dnf5 replay` starts. If one is different, DNF does not start. |
| Change | `dnf5 replay`, which does not solve anew |
| Result | RPM's own database decides. If DNF reports a success and RPM does not have the package, it is not one. |

## Choices

| Question | Choice |
| --- | --- |
| Does a preview download anything? | Yes, the packages. DNF stores a transaction only with its files, and not in its own cache. Scud keeps those of the last plan in `/var/cache/scud/packages` of the environment until they are installed, so the later steps need no network. DNF compares each with its list again. The plan says how much it was. `scud remove` and `--dry-run` of an update that changes nothing get nothing. |
| Why not the copy on `quay.io`? | It has the same images under the same digests, but deletes one as soon as the tag leads to the next, which is every day. On 2026-12-25 the approved one had been gone for a day, and no Fedora environment could be made. Fedora's own registry still had every one that was asked for, back to 2026-12-14. It promises no end date either, so if it ever deletes the approved one, creating an environment fails until a newer image is approved. |
| In which order does the plan show the packages? | The requested one, the others by name, and what goes at the end. DNF can list the same solution in another order each time, and RPM has its own. |
| What if a package replaces another one? | The plan has the removal with the reason `replaced-by` and the name of the new one. |
| May an update skip a package? | Yes, if it would not fit. The plan names it. |
| What if a removal needs others to go? | The plan is blocked and names them. |
| What if Scud is killed? | DNF goes on in the root. Its history says `Ok` only after the last script, so `scud reconcile` can find a real success. |
| What if DNF or the whole root stops in the middle? | The environment is `needs-repair` until a [repair](scud-txn-002.md) or a later transaction of DNF ends in it, or a rebuild. |
| Two versions of one package? | RPM adds the new one before it takes the old one away. Both at once mean an interruption, and the environment is `needs-repair`. |

## Limits

- Fedora 45 on x86_64 with DNF 5. No other release, and no other distribution with RPM packages.
- If the whole root is stopped while RPM unpacks its first package, RPM's database does not know about it. DNF's history does, so both the outcome and the environment are `needs-repair`, although no package was added. RPM has no state for a package that is only half unpacked, so nothing shows how far it came. `scud repair` therefore installs every package of the transaction again. If somebody uses DNF in the root instead, Scud does not check that this repairs what the interrupted transaction left; it only sees that one ended. `scud env rebuild` gives a clean root in any case.
- Module streams, groups and `dnf5 copr` are not supported.
- Installed sizes, services and restarts are reported as unknown.
