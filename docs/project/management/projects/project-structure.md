# Scud project structure

Use one organization-owned GitHub Project, **Scud — Master Development Roadmap**, for `Astraive/Scud`. The project tracks package-engine work, including API obligations to downstream consumers. It does not take ownership of their host policy, installer, UI or release plans.

## Source of truth

| Question | Record to consult |
| --- | --- |
| What must be delivered, and why? | The Scud issue with source headings and acceptance criteria. |
| What contains or blocks it? | Parent/sub-issue links and specific prerequisite evidence. |
| Which phase owns it? | One repository milestone. The master roadmap spans phases; leave it outside a single milestone. |
| What is active? | The project item’s status and assignee, reconciled against the issue. |
| What actually passed? | The exact test, review and gate receipts linked from the issue. |

Use an issue as the unit of work. Link its pull request rather than counting both as independent deliverables. Keep proposals in Backlog until the decision, permissions or execution environment they need are available.

## Setup and audit

1. Confirm the organization, repository, exact project identity and authorized audience. Do not widen visibility solely because repository issues are public. Look for the intended board before creating one.
2. Link `Astraive/Scud` and compare repository labels, milestone titles and Status options against the [desired inventory](../../../../.github/project-management.json). Preserve existing unrelated records.
3. Configure [fields](project-fields.md) and [views](project-views.md). Review [automation](project-automation.md) before assuming any state transitions.
4. Add original issue URLs once each. For a sample, trace `SCUD-FEAS-002` from its issue through the project to its parent and prerequisite. Verify the item represents the original issue, not a draft copy.
5. Compare project issue numbers with the intended tracker set. Record missing, duplicate and out-of-scope entries, any unavailable configuration, and a reviewer’s reconciliation result.

A repository link does not by itself prove that all existing issues are included or their fields are synchronized. Keep private board links, internal notes and credentials out of public issue bodies.
