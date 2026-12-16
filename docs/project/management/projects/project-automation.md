# Project automation and reconciliation

A board must remain understandable without a bot. The [metadata inventory](../../../../.github/project-management.json) does not execute anything. Treat the following as the intended workflow and verify each setting in GitHub before relying on it.

| Event | Intended handling | Guardrail |
| --- | --- | --- |
| New Scud issue | Add the original issue once and triage in Backlog. | Native auto-add, if approved, should target `Astraive/Scud` and `is:issue is:open`. Do not add PRs as independent outcomes. |
| Issue classified | Mirror priority, size, work type, kind, area and platform from the issue. | Do this manually unless a tested integration is explicitly configured. A conflicting label pair needs triage. |
| Blocking receipt changes | Review the downstream evidence and move affected work to Blocked or Ready as justified. | Never mark a dependency satisfied just because another issue closed. |
| PR opened or merged | Link to the issue; inspect its exact changes, tests and remaining requirements. | A merge is not permission to close a task or approve a gate. |
| Issue completed | Verify the closure record and reconcile Done. | Separate duplicates and not-planned dispositions from delivered work. |
| Issue reopened | Restore an active status, revisit dependents and retain the old evidence. | Do not keep a stale pass after the accepted evidence changes. |

## Safe setup and fallback

1. Inspect the existing workflow settings, including any status sync or issue auto-close rule. Do not use a card move as the authority for issue closure. Keep gate decisions manual.
2. Reconcile existing open issues by URL before depending on [auto-add](https://docs.github.com/en/issues/planning-and-tracking-with-projects/automating-your-project/adding-items-automatically). Enabling that workflow does not backfill the existing backlog.
3. Check a representative task and gate after an authorized change. Compare the original issue, native milestone, labels, field values and saved views. Record the result and unresolved drift.
4. If automation fails, leave the issue intact. Fix the specific gap manually and re-read it before retrying. A second run with no changes should not add an item, publish another issue or overwrite an unrelated field.
5. Keep operational reconciliation records outside public artifacts: ticket ID, issue URL, source revision, last verified field values, and action outcome. Never put credentials into issue templates or project fields.

[GitHub’s built-in workflow documentation](https://docs.github.com/en/issues/planning-and-tracking-with-projects/automating-your-project/using-the-built-in-automations) describes the available controls. Inspect configured behavior rather than inferring it from a default.
