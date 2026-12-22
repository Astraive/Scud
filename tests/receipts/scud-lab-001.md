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

## 2026-12-17 UTC: preparation observations

**Preparation only.** Native evidence recorded by Sol 6.2 High. Preserve the 2026-12-16 observations above as the earlier document-only review.

| Check | Expected | Observed |
| --- | --- | --- |
| Pinned source identity | Verify the Arch detached signature against the independently sourced release key and verify the selected Ubuntu OCI bytes by digest. | Arch Boxes v20261215.640028 QCOW2: 569,732,096 bytes; SHA-256 and detached signature matched the [target sheet](../../docs/decisions/scud-lab-001.md#candidate-inputs). The official Ubuntu 24.04 linux/amd64 index, manifest, config and layer, including the uncompressed layer digest, matched. Parsed OCI package metadata had 92 packages, with jq and xterm absent. This was not an OCI signature or execution check. |
| Native install and reset | Take inventory before and after signed offline tool setup; preserve the baseline separately from diagnostics. | Pre-tool sorted inventory SHA-256 `8abb0ddb46ef731890b05c6431b2ea7471a7a6d04e981d968ac3968301878b6b`; 185 original package records unchanged, 83 additions, 268 total. Recorded the UTC cutoff, post-tool inventory hash and read-only reset digest on the target sheet; rehashed the reset unchanged after diagnostics. |
| Private direct X11 diagnostic | Display a native test window as a synthetic non-root user without exposing a listener or sharing host directories. | A guest-authenticated native xterm was mapped under the synthetic non-root user and observed in the private VM framebuffer. Sorted native inventory was unchanged before and after. Normal PAM/logind startup was bypassed by the diagnostic, and no container, export or M0 app was tested. The diagnostic guest powered off; its overlay is not a reset. |
| Private stock-init VGA-only diagnostic | Boot ordinary unmasked Arch userspace and reach managed synthetic login and X11 on a separate fresh child, with no serial dependency. | Reached stock userspace but displayed a kernel-time-sync wait, static `/dev` creation stall and recurring Namespace Resource Manager failures. No managed login, X11 window or rootless measurement was observed. Stopped at the 12-minute bound; an ACPI shutdown request did not finish within the 45-second grace, so the VM process was stopped and reaped through the private monitor. The diagnostic child is not a reset. No single root cause is established. |
| Signed offline APT candidate | Preserve signed Noble sources, verify indexes and payloads, and separate bootstrap from app changes. | [Ubuntu Snapshot Service](https://snapshot.ubuntu.com/) snapshot `20261215T000000Z`: noble, noble-updates and noble-security signatures matched Ubuntu archive key `F6ECB3762474EDA9D21B7022871920D1991BC93C` from the pinned OCI keyring. Verified 12 amd64 indexes and 269 payloads; read-only data-media SHA-256 `b283a8a32eff0577148327d8ea1e53c3d2c6bab2bb68c72e58d6251c13900155`. Host-side APT 3.0.3 simulations selected 256 bootstrap additions, then separate jq (+3) or xterm (+10) changes from the same simulated baseline. None was installed. |
| Ubuntu APT and real G0 | Use Ubuntu APT `2.8.4ubuntu0.1` with the verified media mounted read-only to validate signed file-only sources, UTC freshness and exact dependency selections. Keep bootstrap separate; measure G0 after normal Distrobox init. | **Not run.** No network fallback or relaxed signature/date checking is allowed. The releases provide no `Valid-Until`; the proposed outer cutoff is `2026-12-22T00:00:00Z`, with a shorter window subject to review. A host-side simulation is not evidence for the guest resolver or G0. |
| Approved pair, rootless CLI and visible container GUI | Independently review the exact eligible target and verify each separate run with before/after inventories and clean reset. | **Not run.** A supported managed session, effective rootless runtime and sharing checks, guest APT/real G0, and approval for both run windows are still missing. No release or support claim follows. |

## 2026-12-22 UTC: offline media window lapsed

The proposed outer cutoff of `2026-12-22T00:00:00Z` for the Ubuntu APT candidate passed with no run. The media has no current window. Review a new cutoff, and a refreshed snapshot if one is needed, before any use. Nothing else was measured on this date.
