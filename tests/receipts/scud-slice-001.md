# SCUD-SLICE-001: receipt for one package from two authorities

Decisions: [placement](../../docs/decisions/scud-cat-001.md), [history](../../docs/decisions/scud-txn-001.md), [exports](../../docs/decisions/scud-exp-001.md) · Issues [#99](https://github.com/Astraive/Scud/issues/99), [#124](https://github.com/Astraive/Scud/issues/124) to [#126](https://github.com/Astraive/Scud/issues/126), [#133](https://github.com/Astraive/Scud/issues/133), [#151](https://github.com/Astraive/Scud/issues/151) to [#153](https://github.com/Astraive/Scud/issues/153), [#155](https://github.com/Astraive/Scud/issues/155), [#183](https://github.com/Astraive/Scud/issues/183), [#193](https://github.com/Astraive/Scud/issues/193), [#195](https://github.com/Astraive/Scud/issues/195), [#200](https://github.com/Astraive/Scud/issues/200), [#207](https://github.com/Astraive/Scud/issues/207), [#208](https://github.com/Astraive/Scud/issues/208) · **2026-12-23 and 2026-12-24 UTC**

## Inputs

| Field | Value |
| --- | --- |
| Arch VM | Scud at `43d71257`, [Podman 6.2.1](https://github.com/Astraive/Scud/actions/runs/51461477846/job/159027653629) in a **KVM guest** on a GitHub runner, from the image and package snapshot of [target.json](../proof/target.json), with its own pacman and jq 1.8.2 |
| Runner | Scud at `30af94a9`, [Podman 4.9.3](https://github.com/Astraive/Scud/actions/runs/51471326852/job/159060935930) on GitHub's `ubuntu-24.04` machine, whose jq comes from its own APT. Scud has no adapter for that one, so only the VM has two candidates of Scud. |
| Roots | Two of Ubuntu 24.04 x86_64 from the approved image in [images.json](../../crates/scud-runtime/images.json). `play` reaches nothing of the user, `work` one project. |
| Sources | `ubuntu-24.04` (`noble` of 2024-04-25) and `ubuntu-updates` (`noble-updates` of 2026-12-23), signed by `F6EC B376 2474 EDA9 D21B 7022 8719 20D1 991B C93C` |
| Reviewer | Self-check by the author, Claude. Independent review happens on the pull request. |

[slice.py](../foreign-root/slice.py) and [routing.py](../foreign-root/routing.py) run the real `scud`. What each authority has is read with its own tools and never by Scud: `pacman`, `dpkg-query` and `apt-mark` for the packages with their install reasons, and the SHA-256 of every file of the repositories, their lists and keys. What is marked **fixture** ran in [the placement tests](../../crates/scud-cli/tests/placement/mod.rs), [install.rs](../../adapters/synthetic/tests/catalog/install.rs) or [history.rs](../../adapters/synthetic/tests/lifecycle/history.rs), with a stand-in for the runtime and the package manager.

## Each authority at each step

The digests are those of the runner, the first 12 digits of a SHA-256 over everything that was read, with the number of lines. In the VM the same steps changed the same parts.

| Moment | Host: packages | Host: repositories | `play`: packages | `play`: repositories | `work`: both |
| --- | --- | --- | --- | --- | --- |
| Without its lists | `755938b691f6`, 1463 | `516aa76bfe88`, 107 | `47e83130e9d2`, 183 | `2a7933773a88`, 17 | `47e83130e9d2`, 183; `5ae13b1e465a`, 36 |
| With them | `755938b691f6`, 1463 | `516aa76bfe88`, 107 | `47e83130e9d2`, 183 | `5ae13b1e465a`, 36 | `47e83130e9d2`, 183; `5ae13b1e465a`, 36 |
| With `jq` | `755938b691f6`, 1463 | `516aa76bfe88`, 107 | `020c053f3f41`, 187 | `5ae13b1e465a`, 36 | `47e83130e9d2`, 183; `5ae13b1e465a`, 36 |
| After the removal | `755938b691f6`, 1463 | `516aa76bfe88`, 107 | `47e83130e9d2`, 183 | `5ae13b1e465a`, 36 | `47e83130e9d2`, 183; `5ae13b1e465a`, 36 |

The differences are the ones that were asked for: the lists that `play` fetched, and then `jq`, `libjq1` and `libonig5` in `play`. Nothing else differs. `play` and `work` have equal digests at times because they were made from the same image on the same day; each was read on its own.

## Observations

| Ticket | Expected | Observed |
| --- | --- | --- |
| SEPARATE-001 | A name in common does not merge two packages. | `jq` was installed in `play`: three new lines in its dpkg and one new request of the user in its APT, and no change on the host or in `work`. In the VM there were two instances, `native` with 1.8.2-1 and `play` with 1.7.1-3ubuntu0.24.04.4. |
| SEPARATE-002 | A refresh changes only the lists of that root. | Without its lists, `play` had 17 files of repositories and keys on the runner, and after `scud sources refresh --env play` 36. **Control:** a new source file of the host was found, although the number of packages was equal. |
| SEPARATE-003, ROOT-006 | The host's library is no provider for a root. | The plan had `libjq1` and `libonig5` from Ubuntu's `noble` and `noble-updates`, also after the host's own library with the same name was taken away. **Control:** with the library on the host and none on offer for `play`, the plan was blocked: `libjq1: Depends: libonig5 (>= 6.8.1) but it is not installable`. |
| VERTICAL-001, SLICE-001 | Two candidates, one choice, and the command leads to it. | In the VM, `scud search jq` had `arch:extra/jq` 1.8.2-1, `ubuntu-24.04:main/jq` 1.7.1-3build1 and `ubuntu-updates:main/jq` 1.7.1-3ubuntu0.24.04.4. The dry run of `ubuntu-updates:jq` named three packages, and exactly those were new in dpkg afterwards. `ubuntu-jq --version` said `jq-1.7`, a marker file showed that it was `play`'s, and the filter `.a[1]` gave `2`. `jq` was still the host's `/usr/bin/jq`. |
| VERTICAL-002 | The package and its command go, and nothing else. | The plan of the removal named `ubuntu-jq`. Then the file, the record and the package were gone. After `libjq1` and `libonig5` every digest was the one from before, and no other file of the user had changed. **Control:** another install reason for one package of the host made the same comparison fail. |
| PLACE-001 | Only a ready root of the right kind that reaches nothing more is taken. | `work` was left out with `access`, and `--env` took it. Fixture: of four roots, `owner`, `access` and `unfinished` each kept one out, `--env` did not help the unfinished one, and each other difference has a reason of its own. |
| PLACE-002 | A plan belongs to one generation. | The plan of generation 1 was `stale-plan` after a rebuild, and the new one named generation 2. |
| PLACE-003 | A missing root is shown and not made. | The proposal had the image with its digest, 29,795,825 bytes to download, the owner and the table of what it could reach. After two previews the record, containers, images and volumes were the same. Fixture: a "no" on the terminal called nothing of the runtime and wrote no record. |
| PLACE-004, CAT-005 | Equal acceptances share one root. | Two processes accepted one proposal at once: both had a plan for the same environment, one of them had made it, and Podman had one container more. The third one asked for the system's scope and was refused with `missing-capability`. An older proposal was `stale-proposal`. Fixture: three at once and one for the system, one creation. |
| LAUNCH-003 | A program starts where its caller is, if that is shared. | From `~/scud-code` and `~/scud-code/src` it started in `/projects/scud-code` and `/projects/scud-code/src`, and `code-jq .name data.json` read the file there. From the home, `/etc`, another directory and a link in the project that leads to it, it started in `/home`, and jq ended with 2 because there was no `data.json`. The mounts and the access of the root stayed the same. |
| TXN-001, JOURNAL-001 | One request, one operation in each root. | `play` had the operation with five states, from `planned` to `finalized`. The same request again gave the same record, and dpkg did not change. In `work` it was an operation of its own, and after a rebuild of `work` it was `request-already-used`. |
| TXN-001 | A lost end is not made up. | Scud was killed while dpkg worked. The same request was `operation-unresolved`. After `scud reconcile` the states were `planned`, `verified`, `reconciled` and `finalized`, and the same request got that record. |
| TXN-001 | Repeating a command never applies it twice, whatever Scud would choose by now. | For `install ubuntu-updates:python3 --plan … --request later`, without `--env`, Scud and the root were killed while dpkg worked. The same command was `operation-unresolved`, and after `scud reconcile` it was `needs-repair`, from the same record, with and without `--env`. No root was made. The same package **without** the request was `environment-required`, and named `ubuntu-24.04` with its reason. Fixture: also after an operation that ended as `needs-repair`, after the source had a newer version, and with `--new-env`. |
| JOURNAL-001 | An interruption after the change loses nothing. | Fixture: Scud ended after the packages had changed and before its other records had. The operation was unresolved, and `scud reconcile` added the requester and the new version of the export. |
| JOURNAL-001 | An event of something else is no history. | Fixture: another generation, environment, request, operation or plan in one event, a gap, a wrong order, a state twice and a missing end each made the record invalid, and no change was started. A record of the first format stayed without a history. |
| LAUNCH-003 | A program does not start in another directory than its caller's. | The project was renamed and made again while the root ran. From the new one, and from a directory that only the new one has, the answer was `directory-replaced` and 125. With the old one back it went on. |

## Review record

| Field | Value |
| --- | --- |
| Request | `ubuntu-updates:jq` in the VM, for `manual`, request `slice`, operation `20261223T232918Z-1` |
| Candidates | The three above. `arch:extra/jq` was never touched. |
| Environments compared | `play` (`env-ff9ef698e1cea9694ceb88d46f0ac8db`, generation 1): no reason against it. `work` (`env-d1d01c56ec2cb4e3a12a30143b9946cd`, generation 1): `access` |
| Environments made for it | None. In the check of the proposal: one, for two acceptances |
| Plan | `1-55d502bf-3619acac-fb7b4f07-d05e293c8bebaade39a538cb4582fdc010a2b35575c4e0c5ebdcd8109ed0f1c4` |
| Last durable state | Event 5, `finalized`, by Scud at `43d71257` |
| Command | `ubuntu-jq`, `exp-aa670291c27e71cb5f40d9f48686280f`, a direct call without a terminal |
| Provider | `ubuntu:jq` 1.7.1-3ubuntu0.24.04.4, amd64, `/usr/bin/jq` of `play` |
| Command in the project | `code-jq`, `exp-a5d51b510e106906fae4b51ee760caa4`, of `work` in generation 2; exit code 0 in the project and 2 outside |

## Checks after the review

The rows about a repeated command, an interruption after the change and a replaced project were added after the first review. They ran at `307850f2` on [the runner](https://github.com/Astraive/Scud/actions/runs/51507341389/job/159180143477). The repeated command also ran in [the Arch VM](https://github.com/Astraive/Scud/actions/runs/51507341389/job/159180143923), whose job then stopped in the preparation of a later check.

These jobs of this branch were red for a reason that was not in the change under test:

| Job | What failed | What is known |
| --- | --- | --- |
| Fedora: [1](https://github.com/Astraive/Scud/actions/runs/51461477846/job/159027653614), [2](https://github.com/Astraive/Scud/actions/runs/51474878425/job/159073084268) | An approved installation was refused before anything changed, in the second job with `stale-plan`. The first log does not have the code. | Very likely the order of DNF's repositories: it prints them sometimes in one order and sometimes in another, and the digest of its configuration was one of the text as it came. [A later run showed that](scud-rpm-001.md#the-order-of-the-repositories), and these jobs did not keep the text. The first guess, a `dnf5` that could not print its configuration, was not the cause. That is an error with DNF's own message since then. |
| [Scud in an Arch virtual machine](https://github.com/Astraive/Scud/actions/runs/51489838472/job/159122801139), first attempt | After the power cut, the installation was `verification-failed`. The second attempt was green. | Very likely a file in pacman's cache without all of its contents; the log does not have pacman's own message. Scud lets pacman delete such a file, and now also download it once more. [The Arch root](https://github.com/Astraive/Scud/actions/runs/51507341422/job/159180143451) checks that with an empty file and with a part of one. |
| [Podman 6.2 in an Arch VM](https://github.com/Astraive/Scud/actions/runs/51507341389/job/159180143923) | The test could not install `jq` on the host with pacman, before it measured anything. | Not known: the test did not print pacman's message. It does now, and tries again. |
| [Scud against pacman](https://github.com/Astraive/Scud/actions/runs/51474878463/job/159072936977) | The package lists could not be fetched. | The archive of Arch did not answer in ten seconds. |

## Cleanup

The test took its own changes of the host back, and its packages and repositories were what they were. The environments, their volumes, the test files and Scud's records were removed.

## Not run

- A physical computer, a desktop session, and a power failure during a change. Killing Scud leaves the page cache of the machine alone.
- A root without these repositories that somebody made without Scud. Scud knows only its own.
- This shows that each package manager keeps its own records and providers. **It is no statement about security**: programs of an environment run on the host's kernel, as the user.
