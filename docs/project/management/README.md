# Managing Scud work

Start with the **outcome**: which package, in which root, under whose authority, with what evidence? Installing Ubuntu’s `jq` in a separate root, launching its qualified alias, and removing only that instance are three observable results. A search hit proves none of them.

Scud is at the [planning baseline](../../../README.md). A milestone describes work to verify, not support already shipped. A demonstration using existing tools is not an implementation of the Scud CLI.

## Choose the next step

| You need to… | Read |
| --- | --- |
| File a ticket | [Issue structure](issues/issue-structure.md), [types](issues/issue-types.md), [labels](issues/issue-labels.md) |
| Triage or unblock work | [Lifecycle](issues/issue-lifecycle.md), [dependencies](issues/issue-dependencies.md) |
| Set up or check the board | [Structure](projects/project-structure.md), [fields](projects/project-fields.md), [views](projects/project-views.md), [automation](projects/project-automation.md) |
| Plan a phase | [Roadmap and epics](planning/roadmap-and-epics.md), [milestones](planning/milestones.md), [prioritization](planning/prioritization.md) |
| Review work or decide a gate | [Acceptance gates](delivery/acceptance-gates.md), [pull request workflow](delivery/pull-request-workflow.md) |

## What controls each decision?

- **Scope:** the [package specification](../../architecture/package-management-architecture.md) and [environment specification](../../architecture/environment-architecture.md) describe intended behavior. Cite a revision and heading in each ticket. Record accepted changes through [governance](../../../GOVERNANCE.md).
- **Execution:** the [issue](https://github.com/Astraive/Scud/issues) owns the outcome, blockers, tests and acceptance. A project item presents the work; it cannot replace its evidence. A milestone groups a phase. A gate records a decision.
- **Release:** [versioning](../../../VERSIONING.md) and the [changelog](../../../CHANGELOG.md) are separate from issue labels, milestone names and package versions. A portable lock, a profile archive and a Scud release are different artifacts.
- **Safety:** keep vulnerability reports and private data off public issues, PRs and attachments. Use the [security policy](../../../SECURITY.md).

The setup pages describe the intended operating model. Verify live fields, views, permissions and enabled workflows before relying on them.
