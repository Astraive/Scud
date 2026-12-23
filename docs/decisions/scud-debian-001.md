# SCUD-DEBIAN-001: which Debian

**Decision: Debian 13 (trixie) on x86_64, from one image that is fixed by its digest, with Debian's own archive and keyring.** It covers SCUD-DEBIAN-001 to SCUD-DEBIAN-003 and uses the [root](scud-root-003.md) and [package](scud-root-005.md) steps that Ubuntu has. The [receipt](../../tests/receipts/scud-debian-001.md) has the observations. It was written by Claude; the review by a maintainer is still open.

## The approved tuple

| Field | Value |
| --- | --- |
| Release | Debian 13, the stable release since August 2025. `/etc/os-release` has to say `debian` and `13`. |
| Image | `docker.io/library/debian`, looked up as `trixie-20261218` and used only as `sha256:db311a288aef…` ([images.json](../../crates/scud-runtime/images.json)) |
| Archive | `deb.debian.org/debian` with `trixie` and `trixie-updates`, `deb.debian.org/debian-security` with `trixie-security`, component `main` |
| Keyring | `/usr/share/keyrings/debian-archive-keyring.pgp` of the image |
| Architecture | x86_64. The digest for aarch64 is in the list and was compared with the registry, but such a root has never run. |

Every other release or architecture is `image-not-approved`, before anything is downloaded.

## Why not another suite

| Candidate | Verdict |
| --- | --- |
| `trixie`, by its version and an image digest | Chosen. The packages of a stable release change only with point releases and security updates. |
| `forky` (testing) | No. It changes every day until it is released, and gets security updates late. |
| `stable` or `latest` | No. The name leads to another release one day, so the same command would build another system. Scud accepts neither as a release. |

The image is the same each time. The packages are not frozen: `trixie-security` has to be able to change. What was installed can be traced all the same, because each plan and receipt has the digest of every release file. A run of the test on another day gets newer versions.

## How long

Debian supports a release for about three years, and volunteers a selection of packages for two more. The entry has to be replaced or removed by August 2028. It also has to be looked at again with each point release, because until then a new root starts with the packages of the approved image. `scud update --env <environment>` brings a root up to date.

## What differs from Ubuntu

| | Ubuntu 24.04 | Debian 13 |
| --- | --- | --- |
| APT | 2.8, `gpgv` | 3.0, `sqv`. Scud runs whichever the root has, always with the approved keyring only. |
| Security updates | A suite of the same kind | Another archive address with its own suite |
| Source files | `/etc/apt/sources.list.d` | The same, and there is no `sources.list` |

Debian signs `trixie`, `trixie-updates` and older releases with the same keys. So a valid signature does not prove that a list belongs to the suite that it is stored as. Scud therefore requires that the signed text of a release names the suite or codename of the repository. This holds for Ubuntu and Kali too.

Nothing of Debian is ever added to another root, and Ubuntu's archive in a Debian root is an unapproved source. A `.deb` file by itself cannot be installed with Scud.
