# Scud issue labels

The [setup inventory](../../../../.github/project-management.json) lists the intended names, colors and descriptions. It is data for a reviewer, not an active workflow. Compare it with [live labels](https://github.com/Astraive/Scud/labels) before assigning or reconciling anything.

## Assignment rules

- Each triaged issue gets one each of `kind:`, `type:`, `priority:`, `size:` and `area:`. Add at least one `platform:` label. Use `platform:all` alone for shared planning or contracts, never as a compatibility claim.
- Pick the area that owns the **result**. A CLI experiment verifying distinct inventories belongs to `area:environments`. An alias collision defect belongs to `area:exports`. Include affected backends in the issue, not a label per release.
- Use `path:critical` only for a confirmed [dependency chain](../planning/prioritization.md). A P0 is not automatically critical-path work. Use the project’s status for blockers rather than introducing a second state machine.
- Keep stock labels such as `bug`, `duplicate` and `good first issue` for intake and disposition. They do not replace a planning dimension. Never delete existing labels just because they are not in this inventory.
- When metadata is missing, leave the ticket in Backlog with the intended values in its body. Resolve conflicts explicitly and compare the saved labels with the issue afterward.

## Reference

| Label | Color | Use |
| --- | --- | --- |
| `kind:roadmap` | `#181a20` | Master Scud delivery plan tracking phase decisions. |
| `kind:epic` | `#2b2f38` | Workstream parent with independently reviewable children. |
| `kind:task` | `#5a7bff` | One independently verifiable outcome. |
| `kind:gate` | `#ff6476` | Independent phase acceptance decision with evidence. |
| `priority:P0` | `#ff6476` | Critical prerequisite, release blocker or data integrity risk. |
| `priority:P1` | `#ffc65a` | Required capability or material risk reduction. |
| `priority:P2` | `#b9c0cc` | Planned work outside immediate gate requirements. |
| `priority:P3` | `#727a89` | Optional, deferred or exploratory improvement. |
| `size:S` | `#f5f6f8` | Up to one person-day. |
| `size:M` | `#d7dbe3` | More than one and up to three person-days. |
| `size:L` | `#9298a3` | More than three and up to five person-days. |
| `size:XL` | `#2b2f38` | Coordination container only; split delivery into smaller tasks. |
| `type:epic` | `#181a20` | Roadmap or epic grouping independently deliverable work. |
| `type:research` | `#73cfff` | Bounded investigation that ends in evidence and a decision. |
| `type:task` | `#9298a3` | Scoped engineering or integration deliverable. |
| `type:test` | `#b28cff` | Test coverage, evidence gathering or acceptance review. |
| `type:feature` | `#5a7bff` | New package, runtime or user-facing capability. |
| `type:bug` | `#ff6476` | Observed deviation from an implemented contract. |
| `type:documentation` | `#f5f6f8` | Documentation or source traceability. |
| `type:enhancement` | `#7c8cff` | Improve an existing capability without redefining its scope. |
| `type:maintenance` | `#727a89` | Ongoing compatibility and upkeep. |
| `type:refactor` | `#b9c0cc` | Internal change with no intended behavior change. |
| `type:performance` | `#ffc65a` | Measured latency, resource use or throughput improvement. |
| `type:chore` | `#2b2f38` | Repository, tooling or engineering housekeeping. |
| `type:security` | `#ff6476` | Public design or policy work only; report vulnerabilities privately. |
| `platform:all` | `#b9c0cc` | Shared contract or planning outcome; not proof of support. |
| `platform:linux` | `#73cfff` | Linux host or userland behavior. |
| `platform:cli` | `#73cfff` | Shell, arguments, command output and exit status. |
| `platform:desktop` | `#73cfff` | Graphical session, launcher or desktop behavior. |
| `platform:headless` | `#73cfff` | Operation without a graphical session. |
| `path:critical` | `#b60205` | Effort-weighted dependency chain for a named phase gate. |
| `area:release-engineering` | `#d7dbe3` | Milestone coordination, packaging and release readiness. |
| `area:feasibility` | `#d7dbe3` | Existing-tool proof and host compatibility decisions. |
| `area:native-adapter` | `#d7dbe3` | Host package authority, native solver and inventory. |
| `area:environments` | `#d7dbe3` | Foreign roots, trusted bases, runtime and generation lifecycle. |
| `area:catalog` | `#d7dbe3` | Source metadata, search results and freshness. |
| `area:routing` | `#d7dbe3` | Source selection, placement and conflict explanations. |
| `area:exports` | `#d7dbe3` | Command aliases, desktop launchers and collision handling. |
| `area:ownership` | `#d7dbe3` | Intent tracking, reconciliation and safe removal. |
| `area:transactions` | `#d7dbe3` | Plan validation, authorization, locking, journals and receipts. |
| `area:recovery` | `#d7dbe3` | Per-root checkpoints, interrupted operations and repair. |
| `area:portability` | `#d7dbe3` | Package locks, environment manifests and artifact availability. |
| `area:quality` | `#d7dbe3` | Evidence review, compatibility testing and acceptance gates. |
| `area:cli` | `#d7dbe3` | Command contract, diagnostics and machine-readable output. |
| `area:repository` | `#d7dbe3` | Contributor tooling and repository maintenance. |
| `area:documentation` | `#d7dbe3` | Guides, decisions and specification traceability. |

An M0 GUI feasibility check, for example, can carry `kind:task`, `type:research`, `priority:P0`, `size:M`, `area:exports`, `platform:linux` and `platform:desktop`. Its successful completion would not demonstrate hardware acceleration, a working Scud implementation or general desktop compatibility.
