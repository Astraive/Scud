# SCUD-NAT-003: search and info receipt

[Command line reference](../../docs/reference/command-line.md#native-packages) · Issues [#28](https://github.com/Astraive/Scud/issues/28), [#54](https://github.com/Astraive/Scud/issues/54), [#58](https://github.com/Astraive/Scud/issues/58), [#59](https://github.com/Astraive/Scud/issues/59), [#62](https://github.com/Astraive/Scud/issues/62) · **2026-12-22 UTC**

## Inputs

| Field | Value |
| --- | --- |
| Revision under test | `782584438cc4f44c67c42915f363780e896f03e1` |
| Run | [Arch root, 51187059314](https://github.com/Astraive/Scud/actions/runs/51187059314/job/158096226000): every check passed |
| Target | [target.json](../arch-root/target.json), SHA-256 `431f84878476757ce9f69b99caa92d8db7e90bc657589fcbddd7e48d9800a32d` |
| Kind of target | **A chroot on a GitHub `ubuntu-24.04` runner**, without a network except to prepare it. Not a virtual machine, not a real host. |
| Starting state | 142 packages; the digest of `pacman -Q` is `3824c8121cb741ebbcbd4816b474e32243f4eec883d824166e30052c18e887b4` |
| Native interface | pacman 7.1.0.r9.g54d9411-4, libalpm 16.0.1 |
| Reviewer | Self-check by the author, Claude. Independent review happens on the pull request. |

Repeat with [run.py](../arch-root/run.py), as [arch-root.yml](../../.github/workflows/arch-root.yml) does. Every check runs in a throw-away copy of the sealed root. The run ends by comparing the sealed root with its first fingerprint and its package digest with the pin; both were equal.

Tests in [native.rs](../../adapters/pacman/tests/native.rs) ran in that root with the real pacman, on package lists that each test writes. [replies.rs](../../adapters/pacman/tests/replies.rs) and [command_line.rs](../../adapters/synthetic/tests/command_line.rs) use stand-ins and ran on the runner itself.

## Observations

| Ticket | Expected | Observed |
| --- | --- | --- |
| QUERY-001 | Two repositories with one name stay two results. | `one/jq 1.7.1-2 x86_64` and `two/jq 1.8.1-1 x86_64`: native.rs, `search_keeps_every_origin_and_says_what_it_read` |
| QUERY-001 | A malformed record is diagnosed, unlike an empty result. | `malformed-package-record` or `pacman-error`, against a success with no candidates: replies.rs, `a_broken_search_reply_is_not_an_empty_result`; native.rs, `a_damaged_or_missing_list_is_no_empty_result` |
| QUERY-002 | The qualified record is returned and its missing size stays unknown. | `two/jq` has `null` sizes, although pacman prints `0.00 B`: native.rs, `info_reads_one_record_and_leaves_unknown_fields_unknown` |
| QUERY-002 | An ambiguous name does not choose. | `package-ambiguous`, naming both: the same test |
| QUERY-003 | Both outputs show the same candidates; a narrow terminal changes no serialized name. | Equal for three orders and widths. Only descriptions are cut: command_line.rs, `both_outputs_name_the_same_candidates_in_any_terminal` |
| QUERY-004 | Both commands report the age of a stale list without a refresh. | `2020-01-01T00:00:00Z` for both lists, without a network |
| QUERY-004 | A write to the native state fails the check. | `strace` showed no attempt to write, lock or connect, and the fingerprint was equal. The control, `pacman -Sy`, was caught by both. |
| NAT-003 | `jq` is found by name with pacman's version and source. | `extra`, `jq`, `1.8.2-1`, `x86_64`; all 12 matches of `pacman -Ss jq` had the same repository and version |
| NAT-003 | No match, a filter and a missing capability have fixed results. | Exit 0 with no candidates, and exit 2 with `package-not-found` or `target-not-configured`. `missing-capability`: replies.rs, `nothing_can_be_applied` at this revision |
| NAT-003 | Inventory, package lists and configuration are unchanged. | Contents and modification times under `/var/lib/pacman`, `/etc/pacman.conf`, `/etc/pacman.d`, `/var/cache/pacman` and `/var/log/pacman.log` were equal |
| NAT-003 | A damaged system is not repaired or changed by a query. | Without `local/` and with it empty, search, info and list fail with `backend-unavailable` and write nothing. pacman alone creates the database: run.py, and native.rs, `no_query_creates_an_installed_database` |
| NAT-003 | A repository that pacman does not search is not called searched. | With `Usage = Sync Install` it is missing from the lists, and `info two/gojq` ends with `missing-capability`: native.rs, `a_repository_that_pacman_does_not_search_is_not_called_searched` |
| NAT-003 | The caller's language changes nothing. | Equal results with `LC_ALL=de_DE.UTF-8`, where pacman itself translates |

## Review record

| Field | Value |
| --- | --- |
| Query text | `jq`, `extra/jq`, `arch:extra/jq`, `no-such-package-anywhere` |
| Native source key | `extra/jq` |
| Visible candidates | 12 for `jq` |
| Repository state | `core` of 2026-12-14T20:58:05Z and `extra` of 2026-12-15T12:28:48Z, unchanged |

pacman's curl library opens an unused IPv6 socket when it starts. The trace therefore looks for connections.

## Not run

- **A virtual machine or a real host:** not run. The approved pair of [#10](https://github.com/Astraive/Scud/issues/10) is not needed for these criteria.
- **Repositories that require a signed package list:** not run. pacman would check the signature with GnuPG.
