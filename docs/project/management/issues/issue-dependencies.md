# Dependencies and ownership

Use a parent to answer **what contains this work?** Use a blocker to answer **what has to be true first?** A parent is not automatically a blocker. A phase is not a parent.

| Relationship | Record | Consequence |
| --- | --- | --- |
| Parent / sub-issue | One primary parent and a link to the roadmap | Roll up scope without implying execution order. |
| Blocked by | Upstream issue and exact required decision, artifact or test | Keep the dependent out of Ready until the evidence is valid. |
| Blocks | The reverse of a hard relationship | The upstream owner can see what needs rechecking. |
| Related | Shared context, alternate backend or useful experiment | No readiness constraint. |

Use GitHub’s native sub-issue and [dependency links](https://docs.github.com/en/issues/tracking-your-work-with-issues/using-issues/creating-issue-dependencies) where available. Otherwise record reciprocal links in the issue bodies. An issue mention on its own does not create a native relationship.

## Initial feasibility graph

1. `SCUD-FEAS-001` fixes the target tuple and reviewable evidence protocol.
2. `SCUD-FEAS-002` and `SCUD-FEAS-003` require that protocol. Neither needs to wait for the other when independent test instances are available.
3. `SCUD-QA-M0` requires both execution receipts, including the baseline and cleanup comparisons. It does not block the tests that supply those receipts.

The feasibility epic contains its tasks. The gate reports to the roadmap separately. Never add a dependency from an epic back to a gate that waits on the same epic.

## Cross-repository contracts

Keep the Scud issue about Scud’s output: for example, a versioned package lock and environment manifest. Link the consumer’s actual `owner/repository#number` and state which schema revision and compatibility results it requires. Do not duplicate another repository’s deliverable or close its issue.

Reconcile both ends after a change or reopening. Inspect the upstream receipt, not just its closed state. If a dependency cycle appears, separate the smallest reviewable contract from its consumers before scheduling implementation. Track a missing decision as a blocker, not a fictional issue number.
