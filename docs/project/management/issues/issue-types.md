# Issue kinds and work types

A **kind** describes a ticket’s place in the plan. A **type** says what the contributor will deliver. Use one of each. Neither is a promise that an organization-level GitHub issue type has been configured.

| Kind | Typical type | Required completion record |
| --- | --- | --- |
| `kind:roadmap` | `type:epic` | Phase map, deliverable boundaries, acceptance decisions and disposition of deferred scope. |
| `kind:epic` | `type:epic` | Child list, common invariant and integrated result. A closed child count is insufficient. |
| `kind:task` | `type:research` | Bounded question, compared options or experiment, observations, limits and a decision. |
| `kind:task` | `type:feature` or `type:task` | Contract, implementation, test results and evidence against the specified target. |
| `kind:task` | `type:bug` | Reproduction, expected and actual effects, fix and regression result. |
| `kind:task` | `type:test` or `type:documentation` | Reproducible checks or a verified document with source links. |
| `kind:gate` | `type:test` | Separate [acceptance decision](../delivery/acceptance-gates.md) with named evidence and unresolved risks. |

A **subtask** is a task with a parent, not a fifth kind. Use a checklist for small sequential observations that cannot be reviewed independently. Split into issues when a different reviewer, test environment, or outcome is needed.

## Scud examples

- Measuring whether a rootless runtime can produce a usable launcher is research. Implementing a Scud-managed launcher is a separate feature.
- An explicit source selector silently choosing another source is a bug in an implemented contract. A disagreement about a proposed default is a decision task.
- A change to an adapter’s declared capability must say whether it affects discovery, installation, execution, removal or recovery. Do not file a blanket “support this distro” task that conflates all five.

Treat a duplicate as a disposition: link the surviving issue and preserve any unique evidence. Do not count it as a delivered capability.
