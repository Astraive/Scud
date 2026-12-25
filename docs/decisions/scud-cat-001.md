# SCUD-CAT-001: packages of other distributions, before any environment exists

**Decision: Scud reads the signed package lists of configured sources itself, keeps one complete set for each source, and never mixes them with pacman's.** This covers SCUD-CAT-001 to SCUD-CAT-003 with their child tickets, and the previews of SCUD-EXPLAIN-003. The code is in `crates/scud-catalog`. The [command line reference](../reference/command-line.md#sources) has the commands, and the [receipt](../../tests/receipts/scud-cat-001.md) the observations. It was written by Claude; the review by a maintainer is still open.

## What a source is

A source binds an ID to **one authority**: a distribution release, its repositories, and the keys that have to sign its metadata.

| Rule | Reason |
| --- | --- |
| One ID, one authority. If two settings files, or a file and an environment, give one ID two meanings, every command that uses sources stops with `source-id-reused`. | A package key starts with the source ID. It must never change its meaning silently. |
| **Nothing is fetched before the user approves the policy.** The policy is everything above, with the SHA-256 of the keyring. Its digest is the revision that an approval names. | Whoever can edit a settings file does not decide what is trusted. |
| Another key, release or repository is another revision and needs another approval. What was checked under the old one does not count any more. Every earlier decision stays in the record. | A retired key must not prove anything new. |
| A mirror is not part of the policy. It has to serve metadata of the same release, signed by the same keys, not dated later than now, and not older than the newest that Scud already took from the same release and keys. | A mirror that moves is no new authority, and one that lags must not undo an update. |
| Keys count for one source. Scud gives exactly that keyring to `gpgv`, and never reads or changes pacman's. | A key that signs for Ubuntu says nothing about Arch, and the other way round. |
| Approvals and sets belong to one user, below `$XDG_DATA_HOME/scud/sources`. | What one user trusts does not bind root or anybody else. |
| An approval allows fetching and showing metadata, and choosing from it. | Installing a package always needs the approval of its own plan. |

Scud understands two kinds of metadata:

| Ecosystem | Signed file | Bound to the release by | Version order checked against |
| --- | --- | --- | --- |
| `apt` | `InRelease` | `Origin`, `Suite` or `Codename`, `Version` and `Architectures` | `dpkg --compare-versions` |
| `rpm` | `repomd.xml` with `repomd.xml.asc` | the CPE name of the distribution | `rpmvercmp` of RPM itself |

pacman's own versions are still compared by its `vercmp`. **Versions of two systems have no order.** `jq>=1.7` over several of them is refused with `version-incomparable`.

## What a set is

- **It is complete or it is not used.** Every list is compared with the size and SHA-256 or SHA-512 that the signed file names, and every record has to have a name, version, architecture and digest. A repeated record counts once. Two files with one identity refuse the whole set.
- **One set for each source.** A new one takes the place of the old one in one step. A failed attempt changes nothing but the record of attempts. A set whose files were changed on the disk counts as none, and the next refresh replaces it.
- **Two sources at a time, each with its own time limit.** The mirrors of a source share it, so one that hangs leaves time for the next. A slow one does not hold up or damage another, and a timeout is reported as one, not as an empty result.
- **Its age is always shown.** `fetched`, `retained` (a later attempt failed), `expired` (over `max_age_days`, or over the end that the metadata states) or `unavailable`. A failed attempt never makes metadata look newer.
- **Looking something up starts no program and opens no connection.** If a source has no current set, no match is `insufficient-evidence`, not an absent package.

## What a candidate is

The identity is source, ecosystem, distribution, release, repository, name, version and architecture, each as the source writes it. The rest stands beside it:

| Field | Rule |
| --- | --- |
| `raw` | The record as the package system wrote it, with the adapter and format that read it. A field that it does not have is `null`. |
| `cpu` | The CPU behind `arch`, so `amd64` and `x86_64` are both `x86_64`. It never decides where a package can go: that takes an environment of its own distribution. |
| `installed` | The environments that have a package of that name, with the version there. `null` when one of them did not answer. |
| `licenses`, `redistributable` | A license is what the list displays. Nothing here allows passing a package on, so `redistributable` is always `null`. |
| `applications` | Groups that somebody wrote into the settings. The same name in two sources makes no group, and the ID of a group cannot be installed. |

## What `scud install` does with it

1. **An explicit source is a contract.** `ubuntu-24.04:jq` is never replaced by Arch's jq, whatever the reason that it cannot be used.
2. **A plain name goes to pacman if pacman has it.** The plan lists the other candidates. If pacman does not answer, nothing else is chosen: nobody knows whether it would have come first.
3. **Without a native package, one configured source may be left.** Two that fit are a question, and Scud names both.
4. **Every other candidate has one reason:** its source is disabled or excluded, its policy changed, its metadata is too old, it is for another CPU, or it belongs to the machine and not to a root, such as a kernel or boot loader. None of these is described as a missing package.

The chosen package goes into the environment of its release, repositories and CPU. Scud compares each environment with what the package needs, and the result lists every one with all reasons against it:

| Reason | Meaning | With `--env` |
| --- | --- | --- |
| `distribution`, `release`, `architecture`, `repositories` | Its package manager is the wrong one for this source. | Refused |
| `owner` | It belongs to another user, or to another scope than the one that was asked for. | Refused |
| `unfinished` | A change was interrupted or did not end as planned. | Refused |
| `keys` | Its package manager trusts another keyring than the one that was approved for the source, so what the package needs would come under other keys. | Taken |
| `access` | It can reach some of the user's directories, and nobody said that this package may. | Taken |

One without a reason is taken. Only the user can accept the last two reasons, by naming the environment. The plan then belongs to exactly that environment and generation: after a rebuild it is stale.

- **The environment's own package manager installs it**, from its own signed lists. Scud asks it for exactly the chosen version in the chosen suite, and refuses the plan unless its file has the SHA-256 that the configured source lists. So both have to agree, each under its own keys.
- **Two such environments are a question**, and `--env` answers it.
- **No answer, another file or an unknown version ends the command.** The host is never asked instead.

Without such an environment, step 1 and 3 end in an **incomplete preview**. It names the missing environment and the size of this one package, and says that the rest is not known. It has no plan ID, so nothing can approve it, and nothing is created.

### A new environment

If Scud has an approved image that could have the package, the preview has a **proposal**: the name, the image with its digest and download size, the owner, and what the environment could reach, which is nothing of the user's files. Its ID is the digest of all that. `--new-env <ID>`, or a yes on a terminal, accepts it.

- **Accepting makes the environment and nothing else.** The package still has a plan of its own, because only then its package manager can work it out.
- **The ID is also the ID of the request that makes the root.** Whoever accepts the same proposal at the same time waits for the first one, and gets that environment if it still fits by then.
- **A proposal ends** when an environment that fits appears, when the approved image changes, or when another environment of that release was made. It is always about the user's own scope, so a request for the system's scope never joins it.
- **It does not expire by itself**, and nothing is reserved: before somebody accepts it, there is no record, image, container or volume of it.

## Choices

| Question | Choice |
| --- | --- |
| Why files and no SQLite, which the architecture proposes? | A set is a few signed files that never change. They are the raw records as well, there is nothing to migrate, and reading Ubuntu's 60,000 records takes less than a second. |
| Why run `curl`, `gpgv` and `gpg`? | pacman needs them, so every Arch system has them. Scud then has no network or signature code of its own. |
| Why no `official` label? | Scud cannot tell. The review shows the fingerprints, and the user compares them with the distribution's website. |
| Why does disabling a source not touch its packages? | They still work, and only the user knows whether they are wanted. The preview lists them and what stops working. |

## Limits

- **An environment has its own ID for its source.** An Ubuntu root calls it `ubuntu`, whatever the settings call the same repositories. A configured source may have that ID only if the release, the repositories and the keyring are the same. `policy.allowed_sources` has to name both.
- **Host-only packages are known by their names**, because no package list says that a package needs the machine itself. An unknown one is installed into the root and does nothing there.
- **A search starts no environment.** What one that is not running has installed is `null` then.
- **Nothing can be installed from an `rpm` source.** It names no suite that Scud could look for in a Fedora root, and Fedora itself cannot be a source.
- **Fedora cannot be a source.** It signs its packages and not `repomd.xml`, and Scud does not replace that with HTTPS alone. openSUSE signs both.
- Only lists compressed with gzip are read. Debian, Ubuntu and openSUSE Leap have them.
- Security updates of Ubuntu and Debian are suites of their own (`noble-updates`, `noble-security`), so each is a source of its own. A root prefers the newest of all of them, and Scud never makes it take an older library for a chosen package.
- Repositories with a password are not supported, and an address with one is refused.
- **The age is that of the fetch.** A mirror that serves the same old signed file for years stays `fetched`, and the first fetch accepts any old release with a valid signature, because Ubuntu and openSUSE state no end date. `publishedAt` shows how old it is.
- **Nothing that is signed names the repository of an `rpm` source.** A mirror can serve another repository of the same distribution, signed by the same keys, and its packages then have the configured repository's name. Scud only refuses a list without a package for this architecture.
- `expired` depends on this machine's clock.
- **Only configured sources can expire.** The package lists of pacman and of an environment have no age limit. `scud search` and `scud info` show when each was published, and `scud install jq --env work` uses the ones that the environment has.
