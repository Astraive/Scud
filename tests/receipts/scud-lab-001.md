# SCUD-LAB-001: identity review receipt

[Target sheet](../../docs/decisions/scud-lab-001.md) · [Issue #10](https://github.com/Astraive/Scud/issues/10) · [Source baseline](https://github.com/Astraive/Scud/tree/0a659a872a055dfb8fb2dac3a3b6d55bcd40286e)

**2026-12-16 UTC.** Document and artifact checks only. Self-check by Astra 6.3 xhigh, independent reviewer pending. No host or guest was prepared for an experiment. The available Debian machine is not the proposed Arch pacman host.

| Check | Expected | Observed |
| --- | --- | --- |
| Host file | SHA-256 matches the versioned mirror's checksum; detached signature matches the specified key. | Both matched. GnuPG reported a valid signature and no local trust certification; key trust still needs independent confirmation. |
| Ubuntu index and manifest | SHA-256 of each raw registry response matches its own digest. The Linux amd64 descriptor identifies that manifest and Ubuntu 24.04. | Both hashes matched. One Linux amd64 descriptor matched the pinned child; its version annotation was `24.04`. No image layer was executed. |
| Tag-only boundary | A sheet retaining only `ubuntu:24.04` for the guest cannot authorize either experiment. | In the document check, removing the guest digests leaves the Arch identity unchanged and the guest unresolved. Both experiments stay blocked under the review rule. There is no implemented guard. |
| Approved pair and prepared reset | Reviewer resolves the exact pair, sees a post-tool inventory and accepts a reproducible reset. | **Not run.** Operator, reviewer approval, prepared Arch host, measured tool versions, cutoff and snapshot ID are missing. Record these before retesting. |
| CLI and GUI | Separate approved run receipts. | **Not run.** No guest package change or display test was attempted. |

## Reproduce the identity checks

- Use the versioned Arch directory named on the sheet. Compare `sha256sum` of the specified file with its `.SHA256` companion and the recorded digest. Verify the detached `.sig` over the original file. Check the primary key fingerprint in GnuPG's `VALIDSIG` record against a trusted Arch source, not just the key bundled with the artifact.
- Use the registry's `library/ubuntu` manifests endpoint with each pinned digest. Request OCI index and image manifest media types; hash the original response bytes before parsing. Inspect the index's `platform.os`, `platform.architecture`, `digest` and `org.opencontainers.image.version` annotation. Do not substitute the current tag or the image configuration digest.
- For the negative fixture, keep the host values and omit both guest hashes. The tag identifies neither a fixed manifest nor a reviewed pair. Do not resolve a new tag silently.
- Tools used for these observations: GNU coreutils 9.7, GnuPG 2.4.7 and Python 3.12.16. Only public metadata, detached signatures and the existing read-only host image were inspected. No new guest, export or package installation needs teardown.
