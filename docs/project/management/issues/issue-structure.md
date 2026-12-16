# Writing a Scud issue

An issue must describe one independently reviewable result. A public report can start with a title and the facts known to its author. Triage adds the planning fields before moving it to Ready.

## Intake

Use the [issue chooser](https://github.com/Astraive/Scud/issues/new/choose) for bugs, features, tasks, epics, research and gate decisions. Use a blank issue for a roadmap or an unusual case. The [forms](../../../../.github/ISSUE_TEMPLATE) collect the initial facts. Suggested labels apply only if they exist; check the resulting issue before considering triage complete.

## Identity

Use `[SCUD-<AREA>-<NNN>] <verb and observable result>` for tasks. Keep the ID when scope is clarified. Search open and closed issues for the ID and outcome before allocating a new one. GitHub assigns its own issue number; never predict it.

- `SCUD-ROADMAP-001` identifies the master roadmap.
- `SCUD-FEAS-EPIC` groups the initial feasibility work.
- `SCUD-FEAS-002` is a task in that workstream.
- `SCUD-QA-M0` identifies the independent M0 decision.

Use short, stable area codes such as `FEAS`, `ENV`, `CAT`, `TXN` or `EXP`. Record new codes in the roadmap before allocating them. Do not recycle closed IDs or embed mutable priority in a title.

## Minimum body

| Section | Information a reviewer needs |
| --- | --- |
| Metadata | ID, kind, type, area, platform, parent/roadmap, milestone, priority, size and effort estimate. Note unknowns explicitly. |
| Outcome and scope | User-visible result, why it matters, and exclusions. State whether this is a design, existing-tool test, or Scud behavior. |
| Target and prerequisites | Host authority and architecture; foreign distribution, release, backend, image identity, expected permissions and display needs where relevant. |
| Dependencies | Hard blockers and expected receipts; non-blocking references separately. Use actual links after publication. |
| Acceptance | Numbered, falsifiable observations including what must remain unchanged. |
| Verification and cleanup | Baseline, action, expected observation, comparison and cleanup. Identify what cannot be tested and why. |
| References | Repository-relative source path, section, pinned source revision, and decision or evidence links. |

For a bug, add expected versus actual behavior, version, reproducibility and a minimal sanitized example. Do not post sensitive logs. For an epic or gate, use [kind-specific criteria](issue-types.md).

## Example

**[SCUD-FEAS-002] Show an Ubuntu CLI export without changing the native package inventory**

On a disposable Linux target, compare host package records immediately before and after the foreign install. Show the guest package record and the qualified alias resolving to the expected provider. Preserve the native command and remove only the test-owned export and root. This is a feasibility observation, not a Scud release claim.

Source: [environment architecture §16](../../../architecture/environment-architecture.md#16-proof-of-concept). Attach the baseline, observed differences, command outcome and cleanup receipt. A screenshot of a version string alone does not establish which root supplied it.
