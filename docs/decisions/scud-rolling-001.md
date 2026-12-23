# SCUD-ROLLING-001: which state of Kali

**Decision: Kali 2026.4 on x86_64, with the package state of that release, until Kali publishes the next one.** It covers SCUD-ROLLING-001 to SCUD-ROLLING-003 and uses the [root](scud-root-003.md) and [package](scud-root-005.md) steps that Ubuntu has. The [receipt](../../tests/receipts/scud-rolling-001.md) has the observations. It was written by Claude; the review by a maintainer is still open.

## The approved tuple

| Field | Value |
| --- | --- |
| Release | Kali 2026.4, published on 17 December 2026 |
| Image | `docker.io/kalilinux/kali-last-release`, used only as `sha256:0021481892fb…` ([images.json](../../crates/scud-runtime/images.json)) |
| Archive | `http.kali.org/kali` with the suite `kali-last-snapshot` |
| Package state | The `InRelease` with the SHA-256 `edfe6a548330…` and no other |
| Keyring | `/usr/share/keyrings/kali-archive-keyring.gpg` of the image |
| Architecture | x86_64. The digest for aarch64 is in the list and was compared with the registry, but such a root has never run. |

## Why a digest for the packages too

Kali has no releases in the sense of Debian. `kali-rolling` changes several times a day. `kali-last-snapshot` changes with each release, about four times a year, but its **name** stays the same. So neither name says which packages are meant.

| Candidate | Can it be repeated? |
| --- | --- |
| `kali-rolling` | No. The next hour has other packages under the same name. |
| `kali-last-snapshot` by its name | No. In a few months the name leads to another state. |
| `kali-last-snapshot` with the digest of its `InRelease` | Yes. That file names the digest of every list, and each list the digest of every package. |

An approved repository can therefore have a `snapshots` entry with this digest. If the archive has another one, `scud sources refresh` ends with `verification-failed`, and every plan is blocked with `package-lists`. The signature may be perfectly valid; it still is not what was approved.

## When it ends

Kali keeps no old snapshots at an address of its own. When 2027.1 appears, probably in March 2027:

- Existing Kali environments keep working. They get no new packages, and Scud says why.
- Whoever maintains Scud looks up the new image and the new digest and changes the entry. There is no command that accepts a new snapshot by itself.
- Until then, the test only shows that Scud refuses. It says that the rest was not run.

Kali has no security updates for a snapshot. Fixes come with the next one. Do not keep a service running in such a root.

## What this is not

- **No support of rolling distributions in general.** Another one needs its own approved state.
- **No statement about Kali's security tools.** The test installs, runs and removes `jq`, a text utility. Many tools need rights, devices or network access that an environment [does not have](scud-grant-001.md).
- **No source for anything else.** Kali's archive is never added to a Debian, Ubuntu or host system, and theirs are unapproved in a Kali root.
