# Milestones and phase gates

Use one undated repository milestone per package phase. The **M** code follows [package architecture §23](../../../architecture/package-management-architecture.md#23-development-roadmap-and-acceptance-criteria). The **E** code below is shorthand for the parallel [environment stages in §19](../../../architecture/environment-architecture.md#19-roadmap-and-open-decisions), not a second milestone series.

## Entry and exit criteria

| Milestone | Before scheduling | Evidence needed at exit |
| --- | --- | --- |
| M0 — Existing-tool feasibility | A disposable Linux target, approved sources and separate CLI/GUI observations. | Record foreign CLI and GUI launches, separate package inventories and test cleanup using existing tools. No Scud implementation or support claim. |
| M1 — Native CLI and inventory | A recorded host/backend choice and a testable native operation contract. | Verify native search, info, install, removal, coherent upgrades, a transaction record and reconciliation against the selected host authority. |
| M2 — Foreign roots | A root identity and lifecycle contract, approved source policy and inventory baseline. | Exercise a managed foreign root and independent repository, solver and lifecycle evidence for each initial distribution. |
| M3 — Catalog and routing | Comparable candidates and observable native solver outcomes for each target. | Show explicit and native-first selection, compatible root reuse, dry runs and explanations when no safe routing exists. |
| M4 — Exports and ownership | A verified provider identity, generation and explicit ownership model. | Verify qualified aliases and desktop launchers, collision handling, shared intent and removal without losing native or user-owned entries. |
| M5 — Transactions and recovery | A journal, transaction outcomes and documented recovery boundaries. | Demonstrate durable per-root receipts, interruption recovery, repair and tested checkpoints with explicit data exclusions. |
| M6 — Profile requests and portability | Agreed versions for package intents, manifests, locks and their consumers. | Verify versioned intents, environment manifests, package locks and honest offline readiness, including unavailable artifacts. |
| M7 — Additional backends | A working first slice plus a specific backend and support matrix. | Expand one backend at a time with independent lifecycle, provenance, licensing and recovery decisions. |
| M8 — Desktop and headless reliability | Named hardware, sessions, workloads, data-retention rules and a comparison baseline. | Measure real workloads and verify desktop, service, hardware and no-display paths on named targets. |
| M9 — Managed deployments | Defined support scope, operators, policy responsibilities and recovery objectives. | Assess signed policy, curated snapshots, private mirrors, staged operations, repair and support on a controlled deployment. |

## Environment crosswalk

| Environment stage | Package milestone(s) | How to interpret it |
| --- | --- | --- |
| E0 | M0 | Existing tools only. CLI and GUI each need a separate observation. |
| E1 | M1–M2 | Native inventory and an environment manager with durable state. |
| E2 | M2 | Separate Ubuntu, Debian, Fedora and Kali lifecycle results. An Ubuntu run cannot validate another userland. |
| E3 | M4 | Exports, collisions, input/output behavior and permission boundaries. |
| E4 | M5–M6 | Recovery, environment manifests and reproducible locks. |
| E5 | M8 | Services, development mounts, headless operation and hardware-specific behavior. |
| E6 | M6–M7 | Versioned integration and extended adapters. |
| E7 | Conditional research | Advanced runtime work only where measured need justifies it; no automatic release milestone. |

## Operating rules

1. Match the exact title in [the inventory](../../../../.github/project-management.json) and check [open and closed milestones](https://github.com/Astraive/Scud/milestones) before creating a duplicate. Record the objective, entry evidence, exit decision and exceptions. Leave the due date blank until approved.
2. Assign the relevant phase, not every phase that may someday benefit. A task may prototype a narrow prerequisite early; full acceptance still depends on its own gate.
3. Record a separate `SCUD-QA-M<n>` [gate](../delivery/acceptance-gates.md) when a phase enters execution. Close the milestone only after that gate passes and every outstanding issue has a documented disposition. Reopen the decision when its evidence no longer applies.
4. Milestones are not package versions, Git tags or release promises. A Scud version follows [versioning](../../../../VERSIONING.md); native package versions retain backend semantics. A lock or a portable bundle is not a release, and an archive is not a backup of user data.
