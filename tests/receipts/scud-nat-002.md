# SCUD-NAT-002: command contract receipt

[Crate layout decision](../../docs/decisions/scud-core-001.md) · [Command line reference](../../docs/reference/command-line.md) · [Issue #24](https://github.com/Astraive/Scud/issues/24)

**2026-12-22 UTC.** Covers SCUD-NAT-002 and SCUD-CORE-001 to SCUD-CORE-010. Recorded by Claude. Independent review belongs on the pull request and is not claimed here.

## Inputs

| Field | Value |
| --- | --- |
| Revision under test | `ba1e0e61b0c0a29cedcc6b9222106d1958904ca5` |
| Compiler baseline | rustc 1.97.0 (2d8144b78 2026-07-07), x86_64-unknown-linux-gnu |
| Interface revision | Result schema version 1 (`schemas/result-envelope.schema.json`, SHA-256 `1957a471b4dba7021c5cff28efd6f321c46ce5a7608df6410358f0e8517555cf`); settings schema 1 |
| Request fixture | `adapters/synthetic/tests/fixtures/lab.json`, SHA-256 `0c241becb08ea15f45ea05f5f395cd10289ce6151ca355bd871413e0ba4d0962` |
| Test authority | The synthetic adapter. No package manager, container, virtual machine or physical target took part. |
| Starting state | A clean checkout. Tests write only to their own temporary directories, which they remove. |

## Observations

Every row passed at the revision above on an Ubuntu 24.04 cloud machine without pacman, and again in [CI on the pull request](https://github.com/Astraive/Scud/actions/runs/51120549984) at the same revision. File names are relative to `adapters/synthetic/tests` unless they start with `crates` or `tests`.

| Ticket | Expected | Observed in |
| --- | --- | --- |
| CORE-001 | `scud --version` names its revision in an empty environment. An archive unpacked inside another repository says `unknown`, whether or not that repository tracks it. An incomplete or missing lock fails the build and keeps its bytes. | `tests/test_locked_build.py` |
| CORE-002 | Invalid input and an unavailable backend differ in domain, status and retry. A state outside the table ends as `failed`, never as unchanged, and raw host text is not shown. | `routing.rs`: `invalid_input_differs_from_an_unavailable_authority`, `only_an_explicit_statement_counts_as_no_changes` |
| CORE-003 | Two environments with the same display name and generation stay distinct targets. A path is refused with zero calls. | `routing.rs`: `reads_reach_the_selected_environment_only`; `command_line.rs`: `refused_requests_never_reach_the_backend`; the compile-fail example in `crates/scud-core/src/target.rs` |
| CORE-004 | `jq`, `ubuntu:jq` and a constrained selector keep separate fields. `ubuntu:jq --env native` is refused with zero calls. | `crates/scud-core/src/selector.rs`; `routing.rs`: `a_source_that_the_environment_does_not_serve_is_refused_before_dispatch` |
| CORE-005 | An override names its file and field. Schema 2 is an error even though defaults exist. | `crates/scud-core/tests/settings.rs` |
| CORE-006 | The winning scope names its layer. A user file that adds `aur` does not widen the system list, and a search there is refused with zero calls and names the system file. | `crates/scud-core/tests/settings.rs`; `command_line.rs`: `the_managed_allowlist_binds_every_request`, `settings_are_explained_with_their_origins` |
| CORE-007 | Reads reach the selected adapter. Without `apply`, even with every other capability, an apply request makes zero calls. A capability probe that fails ends as `backend-unavailable`, not as a missing capability. | `routing.rs`: `an_absent_apply_capability_refuses_dispatch_before_any_mutation`, `a_failed_capability_probe_is_not_a_missing_capability` |
| CORE-008 | A successful query and an unavailable backend validate against the schema and survive a round trip. Progress appears only on standard error. | `command_line.rs`: `json_results_match_the_recorded_ones`, `progress_stays_out_of_the_json_stream` |
| CORE-009 | Seven published statuses have seven exit codes. A status outside the table exits 1. | `crates/scud-core/src/status.rs` and `envelope.rs`; `process.rs`: `the_exit_code_follows_the_structured_status` |
| CORE-010 | The trace shows one match, no match and a failed lookup as three different results. Any apply call fails the read-only check, which prints the trace. | `routing.rs`: `the_trace_separates_no_match_from_a_failed_lookup`, `a_mutation_fails_the_read_only_check_with_its_trace` |
| NAT-002 | The command line serves help, version, one bound target and one unconfigured target without a package manager. Malformed flags fail with a typed error and zero calls. | `process.rs`, `command_line.rs` and the recorded results in `results/` |

## Not applicable or not run

- **Native authority revision and Arch test image:** not applicable. These tickets define a contract and use a synthetic backend. SCUD-NAT-001 selects the native mechanism.
- **Exit codes 3, 5 and 6 from a process:** not run. No read-only command ends with them. The mapping from a structured result is tested. Retest when a command can change something.
- **Host inventory comparison:** not applicable. No adapter here can open a package database.
- **Other architectures:** not run.

No support or release claim follows from these results.
