# SCUD-ROOT-008: receipt for the Fedora root

[Decision](../../docs/decisions/scud-rpm-001.md) · Issues [#104](https://github.com/Astraive/Scud/issues/104), [#114](https://github.com/Astraive/Scud/issues/114), [#116](https://github.com/Astraive/Scud/issues/116), [#117](https://github.com/Astraive/Scud/issues/117), [#118](https://github.com/Astraive/Scud/issues/118), [#119](https://github.com/Astraive/Scud/issues/119) · **2026-12-23 UTC**

## Inputs

| Field | Value |
| --- | --- |
| Revision under test | `2a9dd669144eb35a670f2ad1822cfe8903a9f20d` |
| Runner | [Podman 4.9.3](https://github.com/Astraive/Scud/actions/runs/51410128600/job/158852024978) with crun 1.14.1, overlay on ext4, on GitHub's `ubuntu-24.04` machine, itself a Microsoft virtual machine. The [comparison with the registry](https://github.com/Astraive/Scud/actions/runs/51410128600/job/158852025226) is a job of its own. |
| Arch VM | [Podman 6.2.1](https://github.com/Astraive/Scud/actions/runs/51410128600/job/158852025362) with crun 1.31, overlay on Btrfs, Linux 7.3.8.arch1-1, in a **KVM guest** on such a runner, from the image and package snapshot of [target.json](../proof/target.json) |
| Root | Fedora 45 x86_64, image `sha256:c43c5abe084915c80171952dfd28c7e1d24a3e5346c33b41e0585edb62c24256` from [images.json](../../crates/scud-runtime/images.json) |
| Package manager | DNF 5.4.10.0 and RPM 6.1.0 of the root |
| Neighbors | An Ubuntu 24.04 root and the two other distributions, at the same time and for the same user |
| Reviewer | Self-check by the author, Claude. Independent review happens on the pull request. |
| Repositories | Fedora's own on the day of the run. `updates` changes, so versions differ on another day. |
[distributions.py](../foreign-root/distributions.py) runs the real `scud` with the real packages of the distribution, and asks the root's own programs separately. Dates, versions and digests below are those of the runner.

The Fedora part is [fedora.py](../foreign-root/fedora.py).

## Observations

| Ticket | Expected | Observed |
| --- | --- | --- |
| RPM-001 | The interface is probed. | DNF and RPM were recorded when the root was built. `--store`, `--allow-downgrade`, `--no-autoremove`, `replay` and `history list --json` are there, and `_pkgverify_level` is `all`. |
| RPM-001 | A reduced client is not taken for DNF. | A `dnf5` that refuses everything: an error, no payload, and the packages stayed. Nothing else was tried. |
| ROOT-008 | Other versions are labeled. | `--release 44` and `--release rawhide`: `image-not-approved` |
| RPM-002 | Identities stay apart. | `vim-minimal` was `2:9.2.1514-1.fc45` for RPM and Scud. It went to `2:9.2.1129-1.fc45` and back, with both versions in each preview. That versions which differ only in epoch or release stay apart is checked with prepared texts. |
| RPM-002 | A short form is no key. | `vim-minimal=9.2.1514-1.fc45`, without the epoch: `package-not-found` |
| RPM-003 | Two separate checks | The plan names the metalink's digest for the lists and the key for the packages. |
| RPM-003 | A trusted list does not make up for a package. | The same lists and the same `jq`, but an older Fedora key in the keyring: `verification-failed`, nothing installed. With the right key it was installed. |
| RPM-003 | Changed lists and other repositories offer nothing. | A changed `repomd.xml`: `package-lists`. A repository with `gpgcheck=0`, and `pkg_gpgcheck=0` for `fedora` itself: `unapproved-source`. |
| RPM-004 | Every replaced package is in the preview, with the reason. | An old `fontpackages-filesystem`: removed, `replaced-by` `fonts-filesystem`. RPM did just that. An old `wget` that `wget2-wget` conflicts with: `conflict`. |
| RPM-004 | An unknown effect is no plan. | A stored transaction with an action, a group or a file that Scud has no word for is an error. This is checked with **prepared** transactions, because DNF writes none here. |
| RPM-004 | A changed file is no plan either. | One byte of a stored package changed after the last check: `stale-plan`, RPM never started. |
| RPM-005 | Install, run, remove | RPM had `jq` and `oniguruma` with the planned versions, `jq` ran, and after the removal RPM's list was the one from before. Before and after installing, and again after removing: SHA-256 over the sources, keyrings and package list of each other root, and over the host's package databases, repositories and `/etc/containers`. All the same. |
| RPM-005 | A success without a record does not count. | A `dnf5` that prints `Complete!` and ends with 0: `not-applied`, with both missing packages named. |

Beyond the tickets: Scud was killed with `SIGKILL` while RPM installed `vim-enhanced` and 7 others. DNF finished alone, and `scud reconcile` found `succeeded`. When the whole root was killed during `scud install emacs-nw`, RPM's database had no new package yet, but DNF's history had the beginning: `needs-repair` for the operation and for the environment. `scud exec` did not start it and a plan was blocked, and a second `scud reconcile` changed nothing. After `dnf5 install emacs-nw` had ended in the root, it was `ready`. A rebuild gave a clean root.

## Review record

| Field | Value |
| --- | --- |
| Release and manager | Fedora 45, DNF 5.4.10.0, RPM 6.1.0 |
| Lists | `fedora` `b773d5b26da5…`, `updates` `236c17bc4502…`, `fedora-cisco-openh264` `8e590f46e661…` (SHA-256 of `repomd.xml`) |
| Native verification | One key, `RPM-GPG-KEY-fedora-45-x86_64`, file SHA-256 `846912c73a91…` |
| RPM | Absent → `jq` 1.8.2-5.fc45 (`bbc9eb8ae54e…`, `trusted`) and `oniguruma` 6.9.10-5.fc45 (`ceb747ff2976…`, `trusted`) → absent |

## The data in `/home`

Of 2026-12-25, from revision `a3271a983ddf79db6c3db8498c0c6f5bd9b18f1d`, on [the runner](https://github.com/Astraive/Scud/actions/runs/51809323311/job/160170392262) and in [the Arch VM](https://github.com/Astraive/Scud/actions/runs/51809323311/job/160170391952), a **KVM guest**. A file of two lines in `/home/kept`, with the mode 0640 and the name of the distribution in it, was written when the root was new. Its bytes, owner, mode and time were read again without Scud and were the same each time:

- after `scud install jq`, after `jq` and its dependencies were removed, and after `scud env rebuild fedora`, in the new root. Before that, RPM and then the whole root had been killed in the middle of installations;
- after `scud env remove fedora`, in the volume itself. That was all that Podman still had of the environment, and only the test deleted it.

Ubuntu's root had a file of its own in the same run.

## The image moved

On 2026-12-25 no Fedora environment could be made: `quay.io` answered `manifest unknown` for the approved digest. It had deleted every image of the days before, and had only the newest one. Fedora's own registry had the same list and images under the same digests, and [every other one that was asked for](https://github.com/Astraive/Scud/actions/runs/51803399550), back to 2026-12-14. Scud gets the image there now. The digests, sizes and repositories did not change, and the [comparison with the registry](https://github.com/Astraive/Scud/actions/runs/51809323311/job/160170392213) found them so.

## The order of the repositories

An approved plan was refused in three jobs although nothing had changed. The [second](https://github.com/Astraive/Scud/actions/runs/51474878425/job/159073084268) and the [third](https://github.com/Astraive/Scud/actions/runs/51814367420/job/160186476378), of 2026-12-25, have the code `stale-plan` in their log, and the [first](https://github.com/Astraive/Scud/actions/runs/51461477846/job/159027653614) has no code. None of them kept the texts that were compared, so the cause is a conclusion from what a later run showed. [A probe](https://github.com/Astraive/Scud/actions/runs/51820266552) kept every text that `dnf5 --dump-repo-config=*` printed in twelve Fedora roots. In nine of them there were two texts, with the same settings and another order: seven times only of `fedora-cisco-openh264-debuginfo` and `fedora-cisco-openh264-source`, and twice also of others, such as `updates`. The digest in the plan was one of the whole text. It is one of all lines in a fixed order now, each with the repository that it belongs to. Fixture: two orders have one digest, and a setting that moves to another repository has another one.

## Cleanup

The test removed its environments and volumes; no container or volume of Scud was left. The runner and the VM's disk are thrown away.

## Not run

- **A real `microdnf` or DNF 4:** the reduced client is a stand-in with the name `dnf5`.
- **A package that is damaged on the way:** played with another key and with a changed file in the store.
- **aarch64:** the image was compared with the registry and its repository files were read. No such root was started.
- **A physical machine.**
