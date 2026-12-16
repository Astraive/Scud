# Issue lifecycle

Project status locates work. The issue body and linked evidence explain why it can move.

| Status | Enter when | Leave when |
| --- | --- | --- |
| Backlog | A distinct outcome has been recorded. | Triage confirms identity, labels, scope, target, phase and prerequisites. |
| Ready | Hard blockers have satisfactory evidence, the test target is available and the acceptance plan is actionable. | A contributor claims the work and confirms the baseline. |
| In Progress | The assignee is executing the scoped work. | A focused PR or complete research receipt is ready for review. |
| In Review | A reviewer can examine an exact revision or evidence set. | Resolve findings, verify the final candidate and confirm applicable changes on `main`. |
| Done | The issue is closed as completed with a linked acceptance record. | Reopen if the evidence is invalidated or the accepted behavior regresses. |
| Blocked | Required evidence, a decision or an appropriate test environment is unavailable. | Recheck the specific unblock condition, then return to the right active state. |

## Transitions that need care

- **Triage:** verify the real package source, release, root and backend. A shared package extension is not enough to identify a target.
- **Blocked:** name the missing receipt, who can supply it and the next check. An unavailable display blocks the GUI task, not a separately executable CLI check. A missing prerequisite is not a failed product test.
- **Verification** is an evidence step within review, not a separate board status. Distinguish a proposed interface from an observed behavior. If the review changes the candidate, repeat affected tests.
- **Closure:** post the criterion-by-criterion results, revision or test record, decisions and exclusions. Verify the issue’s closed reason and project status after the change. A research issue can end with a justified negative result; that result cannot certify a positive milestone gate.
- **Duplicate or withdrawn:** link the canonical issue or reason, use the appropriate non-completion disposition and exclude it from delivery counts.
- **Reopen:** preserve the earlier receipt, state what changed, link new evidence, review dependent items and clear stale completion status. A reopened gate requires a fresh decision.

See [dependencies](issue-dependencies.md) and the [PR workflow](../delivery/pull-request-workflow.md).
