# Scud project fields

The table is a **field contract**, not a snapshot of a live board. Use native GitHub metadata where it exists. Do not create shadow text fields named Repository, Milestone or Assignees.

## Required planning data

| Field | Representation | Rule |
| --- | --- | --- |
| Title and Ticket ID | Issue title; optional text mirror for the ID | Match the stable bracketed ID exactly. |
| Repository, Milestone, Assignees | Native | Use the Scud issue and its actual milestone and participants. |
| Parent issue, Sub-issue progress | Native where available | Show hierarchy. Progress is not a gate decision. |
| Status | Single select | Backlog, Ready, In Progress, In Review, Blocked, Done. Verify during In Review. |
| Priority | Single select | P0, P1, P2, P3. Match the issue’s priority label. |
| Size | Single select | S, M, L, XL. Reserve XL for coordination containers. |
| Work type, Kind, Area | Separate single selects or corresponding labels | Mirror the suffixes in the [taxonomy](../issues/issue-labels.md). Keep Work type separate from the native issue type. |
| Platform | Issue labels; optional multi-select mirror | One or more affected surfaces. Never infer that a platform is supported. |
| Effort | Number, person-days | Planning estimate for this item only. Leave unknown estimates blank, not zero. |
| Phase | Optional single select | Mirror M0 through M9 from the milestone; avoid a conflicting phase assignment. |

## Evidence and scheduling

- **Target tuple:** carry the host authority and release, architecture, runtime and version, foreign userland, image digest and session in the issue. A short board summary may identify the row, but the issue must retain the complete record.
- **Gate result:** record `Pending`, `Pass` or `No-go` with a receipt link on the gate. The result is independent of Status. A failed experiment is valuable evidence but cannot be treated as a passing gate.
- **Start and Target:** use date fields for approved scheduling only. An unapproved target is blank. A planned release is not a substitute for an approved tag.
- **Blocked:** use the Status value and the explicit dependency. If an extra indicator exists, reconcile it with the blocker, not a date or inactivity heuristic.

If a field is unavailable, retain the data in the original issue and log the missing field for reconciliation. Do not invent a new field each time a sync fails. See [prioritization](../planning/prioritization.md) for estimate and critical-path rules.
