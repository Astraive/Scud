# Scud pull request workflow

Start from [CONTRIBUTING.md](../../../../CONTRIBUTING.md) and the [naming conventions](../../../standards/naming-conventions.md). Keep changes focused on one observable result. Do not change host policy, publish a release or introduce unrelated automation to finish a planning ticket.

## Branch and link

1. Confirm the issue, intended outcome, assigned phase and current `main` revision. If the work is a documentation correction, name the source heading and the reason.
2. Use `codex/<kebab-case-topic>` for an automation-assisted branch. Keep commits reviewable and use `type(scope): message`, for example `docs(planning): define the feasibility evidence matrix`. Append an optional `[TICKET-ID]` only for ticket work. The only co-author line allowed is `Co-authored-by: Claude <noreply@anthropic.com>`, as the last line of a commit message that Claude helped with.
3. Open a non-draft PR to `main` when the outcome is reviewable. Link the actual issue using `Refs #<number>` and include its stable ID. Do not use a closing keyword when verification remains, the PR is partial, or the issue is a roadmap, epic or gate.
4. Describe what changed, what did not, evidence, checks not run, and compatibility or recovery effects. Never include personal paths, credentials or undisclosed vulnerability details.

## Review and merge

- Check the final head and base. Compare every criterion with the actual diff and observations. If the candidate changes, recheck the affected evidence.
- For documentation, verify local links with exact case and distinguish illustrative examples from supported commands. For metadata, compare the declarative inventory with the proposed diff. A config file is not proof of a live board update.
- For runtime changes, identify the backend and target tuple and show how the native inventory, foreign root and owned exports changed. Explain cancellation, partial results and cleanup where relevant.
- Resolve findings, satisfy applicable GitHub rules and use a normal two-parent merge commit. Never override a protection or claim unrun tests passed. Confirm the reviewed head and merge commit are on `main`.

## Finish the issue

Post a criterion-by-criterion receipt with the merged PR, revision, evidence and limitations. For research without code, link the reviewed decision and observations. Close as completed only when the whole outcome is met, then verify the saved state, dependent links and project status. Otherwise list the remaining work and keep the issue open.

A phase gate needs its own [review and signoff](acceptance-gates.md); it does not close just because the underlying PR merged. Record any later correction against the original evidence.
