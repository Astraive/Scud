# Nine Scud project views

These are target views, not evidence that a particular layout is live. Scope each view to `repo:Astraive/Scud is:issue`. Save each filter, layout, grouping and sort separately. The examples below are additions to that scope.

| View | Layout | Selection | What to show |
| --- | --- | --- | --- |
| Master Roadmap | Roadmap | `label:"kind:roadmap","kind:epic","kind:gate"` | Order by phase. Show approved start and target dates only. |
| Development Board | Board | `is:open` | Columns by Status, with area, priority and assignee. An empty Done column is normal when closed items are excluded. |
| Backlog | Table | `is:open status:Backlog,Ready` | Group by milestone. Sort by priority, then effort. |
| Epics | Table | `label:"kind:epic"` | Show parent, child progress and unverified integration work. |
| Milestones | Roadmap | `label:"kind:gate"` | One decision per phase, grouped by milestone. Show dates only when approved. |
| Critical Path | Table | `is:open label:"priority:P0","path:critical"` | Distinguish high priority from the estimated dependency path. Show blocker and effort. |
| Blocked | Table | `is:open status:Blocked` | Show what is missing, owner and unblock evidence. Inspect native dependency indicators too. |
| Quality Gates | Table | `label:"kind:gate"` | Show milestones, open and closed gate decisions, evidence and outstanding risks. |
| Repository Work | Table | No additional filter | Reconcile all Scud issues, including completed, reopened and unclassified work. |

## Verify the views

- A roadmap with no approved dates is valid. Use the table to account for undated items; never insert dates to make a timeline look populated.
- Inspect the native filter chips after saving. A comma list requests alternatives within one field. Different fields narrow the result. For example, the critical-path filter should include a P0 without `path:critical` and a lower-priority dependency carrying that label.
- Compare the issue count with [Repository Work](https://github.com/Astraive/Scud/issues?q=is%3Aissue) in the tracker, allowing explicitly recorded exclusions and archived items. Verify a gate appears in both gate-oriented views and an epic appears in Epics.
- If field names, availability or workflow settings differ, record the discrepancy. A saved view name alone does not verify its layout, filters or sort.

GitHub references: [project filters](https://docs.github.com/en/issues/planning-and-tracking-with-projects/customizing-views-in-your-project/filtering-projects) and [layouts](https://docs.github.com/en/issues/planning-and-tracking-with-projects/customizing-views-in-your-project/changing-the-layout-of-a-view).
