# Scud roadmap and epics

The roadmap follows the [package architecture’s phases](../../../architecture/package-management-architecture.md#23-development-roadmap-and-acceptance-criteria). Its central invariant is **one native package authority per root**. No foreign manager may treat a host package database or library as its own.

## Build the smallest meaningful plan

| Ticket | Kind | Outcome |
| --- | --- | --- |
| `SCUD-ROADMAP-001` | Roadmap | Own the M0–M9 phase map, unresolved decisions, accepted scope and milestone receipts. |
| `SCUD-FEAS-EPIC` | Epic | Decide whether existing tools demonstrate independent userlands and transparent launch. |
| `SCUD-FEAS-001` | Research task | Agree a disposable test tuple, trust inputs, evidence protocol and cleanup boundary. |
| `SCUD-FEAS-002` | Research task | Observe a qualified Ubuntu CLI export while preserving the host package inventory and native command. |
| `SCUD-FEAS-003` | Research task | Observe a separate foreign GUI launch on a named session, its permissions and cleanup. |
| `SCUD-QA-M0` | Gate | Review the two observations and decide which claims, if any, the evidence permits. |

These are stable planning IDs, not GitHub issue numbers or completion claims. Keep the roadmap open across phases. Plan downstream work there until a deliverable has a clear target, acceptance test, dependencies and owner. The [initial gate](../delivery/acceptance-gates.md) evaluates the proof; it cannot certify production code.

## From a proof to an implementation

The first **Scud** vertical slice is the [native and Ubuntu jq workflow](../../../architecture/package-management-architecture.md#first-useful-vertical-slice). Protect the native `jq` command, show both candidates, honor an explicit Ubuntu request, observe its package inventory, exercise the qualified launcher and remove only the foreign instance and its managed alias. Each result needs a different observation; a successful download is insufficient.

That slice touches M1–M4. Implement the narrow path before extending the adapter matrix; do not treat the path as approval of all four milestones. Keep these responsibilities separate:

- The catalog describes candidates; the selected native adapter owns dependency resolution and the target inventory.
- The environment manager owns identity, generation and execution. Export records identify the provider, target generation and owned alias.
- The transaction engine records the plan, authorization, outcome and recovery limits. Ownership records distinguish manual, project and profile requests.

## Keep the plan traceable

For each epic, record the source revision, section and requirement, affected roots, test boundary, child outcomes, hard prerequisites and expected integration evidence. Trace each child back to the requirement and forward to a test or decision. A shared requirement should have one accountable owner, not duplicate tickets.

Review [open package decisions](../../../architecture/package-management-architecture.md#decisions-still-to-finalize) and [runtime decisions](../../../architecture/environment-architecture.md#19-roadmap-and-open-decisions) before promising a host base, command grammar, runtime version, lock format or supported platform. Record choices and rejected alternatives in the issue and update the specification when accepted.
