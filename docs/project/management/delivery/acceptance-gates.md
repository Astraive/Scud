# Scud acceptance gates

A gate answers a specific question about **one named target and revision**. A reviewer must be able to reproduce the result or identify exactly which evidence is missing. A green build, a merged PR and a closed issue are different observations.

## M0: separate inventories and transparent launch

The [existing-tool proof](../../../architecture/environment-architecture.md#16-proof-of-concept) tests feasibility with an approved disposable Linux environment. It does not test a Scud binary. The [decision](../../../decisions/scud-qa-m0.md) of 2026-12-28 has the result and its limits.

| Criterion | Required receipt | Insufficient on its own |
| --- | --- | --- |
| Known baseline | Host OS and architecture, native authority, runtime versions, verified guest image identity, approved test resources and cleanup plan. | A mutable image tag or a generic VM boot. |
| Independent inventories | Host inventory before and after the foreign operation; foreign release identity and its own native package records. | A package appearing in search. |
| CLI launch | The qualified alias runs the expected guest `jq` from the ordinary host shell. The native command and inventory remain intact. | A version string from an unidentified shell. |
| GUI launch | A named graphical session displays and closes a benign guest application through an approved launch path, with an observed result and declared integration scope. | A headless command, a build or an unverified launcher entry. |
| Cleanup | Only test-owned aliases and disposable roots are removed. Compare host state again and account for retained data. | A report that the cleanup command merely returned success. |

Take the host baseline **after** preparing the test tools and **before** exercising the guest. Otherwise normal setup changes can be mistaken for package leakage. Keep CLI and GUI results separate. GPU acceleration, other architectures and other distributions need their own evidence.

Use the [per-run stop and evidence procedure](m0-run-stop-and-evidence.md) to record the CLI and GUI results separately.

## Record the decision

- Identify the gate, date of observation, reviewer, exact commit or tool versions, target tuple and evidence links. Distinguish independent review from self-review.
- For each criterion mark **Pass**, **Fail** or **Not run**, with the expected result, observation and limitation. Redact personal material and use only reviewable evidence.
- Record **Pass** only when all mandatory criteria pass, no unresolved P0 or data-integrity risk remains, and the reviewer signs off the exact supported scope. State any accepted, non-blocking limits explicitly.
- Otherwise record **No-go**, list the blocking tickets and minimum retest, and leave the gate open. A missing environment is Not run, not a passed test or evidence of a product defect. A later decision supersedes the previous record without deleting it.

## Later phases

Use the [testing matrix](../../../architecture/package-management-architecture.md#22-testing-observability-and-performance) and [compatibility limits](../../../architecture/environment-architecture.md#17-compatibility-limits). Report discovery, installability, execution, removal and recovery separately for each backend. Include plan and receipt IDs, per-root outcomes, export ownership and repair behavior where applicable. A partial update must not be summarized as global success.

For portability, distinguish a declarative manifest from a resolved lock, an offline artifact set and a data backup. A reproducible offline claim needs the actual verified, redistributable artifacts and a successful offline run. Availability and licensing gaps stay explicit. No gate authorizes release publication by itself.

## Reviews

Each page is the review of an independent AI agent, not of a person, and only a recommendation. **No gate has been decided**, M0 included, whose [graphical run](https://github.com/Astraive/Scud/actions/runs/52139534296) was made on 27 December ([receipt](../../../../tests/receipts/scud-feas-003.md)). A gate counts only after the ones before it. Whoever decides one writes the decision, the date and who made it into the last column before its issue is closed. The [support matrix](../../../reference/support-matrix.md) has the tested targets in one place.

| Gate | Recommendation on 27 December 2026 | Decision |
| --- | --- | --- |
| [M1](../../../decisions/scud-qa-m1.md) | Pass for an Arch host with pacman 7.1 | None yet |
| [M2](../../../decisions/scud-qa-m2.md) | Pass for Ubuntu 24.04, Debian 13, Fedora 45 and Kali 2026.4 on x86_64 | None yet |
| [M3](../../../decisions/scud-qa-m3.md) | Pass, with limits on the age of lists and on RPM sources | None yet |
| [M4](../../../decisions/scud-qa-m4.md) | Pass for commands and programs in a terminal, once programs with windows have a recorded disposition | None yet |
| [M5](../../../decisions/scud-qa-m5.md) | No-go for now: the limits have no issues, and the correction of two rows is not merged yet | None yet |
