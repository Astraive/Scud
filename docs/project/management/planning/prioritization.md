# Prioritizing Scud work

Choose priority by impact and dependency, not by how many package families a proposal mentions.

| Priority | Use when | Example |
| --- | --- | --- |
| P0 | A phase cannot pass or a core invariant is at risk. | The host package inventory changes during a supposedly isolated foreign transaction. |
| P1 | Required behavior or a material uncertainty must be addressed for the selected target. | A native solver conflict is reported without its affected root. |
| P2 | Valuable planned work can follow the current acceptance path. | Improve comparison of cold and warm catalog queries. |
| P3 | Optional work has no current gate dependency. | Explore an additional source after the initial support matrix is proven. |

An untested gate requirement is still required. An unavailable GUI environment must not be reclassified as optional just to let M0 pass.

## Size and effort

Effort is an estimate in person-days for this ticket, including review and verification. It is not a calendar commitment. Use S for up to one day, M for more than one through three, and L for more than three through five. Split a larger task into testable outcomes. XL denotes a coordination container, not an estimate to add on top of all its children.

Record unknown effort as unknown. Estimate work separately from time waiting for a test machine, repository decision or external contract. Update the estimate when evidence changes; do not rewrite an old receipt.

## Critical path

1. Pick a milestone gate. List the hard dependencies needed to reach that decision and reject cycles.
2. Estimate each leaf’s remaining work. Exclude rollup duplicates. When tasks can run independently, use the longest predecessor chain instead of summing every branch.
3. For example, a one-day protocol followed by parallel two-day CLI and three-day GUI checks and one day of review gives a five-day ideal chain. That assumes separate test capacity. A shared test machine changes the schedule.
4. Use `path:critical` only when the selected chain is known. Keep priority and path labels separate. Re-evaluate after a scope change, failed test or lost resource.

Work on ready prerequisites first. Do not open a speculative series of adapter PRs while the minimum [end-to-end workflow](roadmap-and-epics.md) has no evidence.
