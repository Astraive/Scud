# SCUD-ROOT-005: packages of an environment

**Decision: Scud lets the root's own APT solve, download and apply a change, and stops it right before dpkg starts if it is not the approved plan.** It covers SCUD-APT-001 to SCUD-APT-006 and lives in `adapters/apt`. The steps, the plan, the approval and the receipt are the ones of [the native packages](scud-nat-005.md). The [reference](../reference/command-line.md#packages-in-an-environment) describes the behavior, and the [receipt](../../tests/receipts/scud-root-005.md) has the observations. It was written by Claude; the review by a maintainer is still open.

## What a package can be traced to

A Debian package has no signature of its own, and Scud does not claim one. The chain is:

1. `gpgv`, or `sqv` in Debian and Kali, accepts the signature of `InRelease` with the keyring that was approved for the repository, and the signed text names the suite.
2. The signed text names the digest of every package list. Scud measures the lists that APT has and compares them. An old list, a changed one and a missing one block the plan.
3. The package list names the digest of the file. It is part of the plan.
4. Scud measures the file that was downloaded.

The plan has the digest of each release, the keys and the checks. The evidence of a file says `trusted-release` and never `trusted`.

Before that, the repositories have to be the approved ones, as when [the root was built](scud-root-003.md). With another one in the root, Scud neither searches nor installs. A repository can call itself `noble` too, so the name of a suite is no proof:

- APT's options can lead it to other files than those in `/etc/apt`, or add a package list without any repository. If `Dir::Etc::sourcelist`, `Dir::Etc::sourceparts` or `Dir::State::lists` has another value than usual, or `APT::Sources::With` has any, that is an unapproved source.
- APT itself has to name every list that it uses. One from another address or suite than the approved ones is an unapproved source as well.

## Plan and change

| Step | How |
| --- | --- |
| Solve | `apt-get --simulate` with the exact version of the requested package. It takes no lock. Every line about a package has to be understood. |
| Costs | From the package lists and the cache |
| Verify | `apt-get --download-only`, then SHA-256 of each file. APT itself only compares the size of a file that it already has. |
| Last look | APT runs a program with `DPkg::Pre-Install-Pkgs` while it holds dpkg's lock, and gives it everything that dpkg is going to do. Scud's program compares the names, versions, removals and the digests of the files with the plan. If it fails, APT stops, and dpkg was never started. |
| Change | `apt-get` without network access, questions, automatic removals or purges. A changed configuration file stays, and the new one is put beside it. |
| Result | dpkg's own list decides. A package that is `unpacked` or `half-configured` is not an installed one. |

The last look is why Scud does not talk to APT as it talks to pacman: APT has a place for it.

## Choices

| Question | Choice |
| --- | --- |
| Which version does a bare name mean? | APT's own candidate. If a repository or version was asked for, the newest one that fits. |
| Is a partial update allowed? | Yes. Unlike Arch, Debian and Ubuntu support it. |
| What if a removal needs others to go? | The plan is blocked and names them. APT alone would remove them too. |
| What about a hold? | It counts, and only `apt-mark unhold` ends it. APT speaks of held packages whenever it finds no solution, so Scud names a hold only if there is one. |
| How does Scud know that dpkg never ran? | APT opens an entry in its log before it starts dpkg, and the entry has the ID of the operation. Without one, and with the same packages as before, nothing was changed. No text of a script can make up for that. |
| What if Scud is killed? | APT goes on in the root. It writes the end of the entry only after every script and trigger, so `scud reconcile` can find a real success. |
| What if the root is stopped? | The entry has no end. The environment is `needs-repair`, and [`scud repair`](scud-txn-002.md) finishes it. |
| Who may use the environment meanwhile? | Programs that run already. New ones are not started while the packages change. |
| Where are the records? | With the user's environments, because only this user can change them. |

## Limits

- Ubuntu 24.04, [Debian 13](scud-debian-001.md) and [Kali 2026.4](scud-rolling-001.md) on x86_64, as for the root itself.
- One architecture. A root with the same package for two architectures is refused.
- Installed sizes, services and restarts are reported as unknown. A container of Scud starts no services.
- Each command starts and stops the root if nobody else uses it, which takes about a second.
