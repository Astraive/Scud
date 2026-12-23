# SCUD-NAT-004: installed inventory receipt

[Decision](../../docs/decisions/scud-nat-004.md) · Issues [#29](https://github.com/Astraive/Scud/issues/29), [#51](https://github.com/Astraive/Scud/issues/51), [#56](https://github.com/Astraive/Scud/issues/56), [#60](https://github.com/Astraive/Scud/issues/60), [#61](https://github.com/Astraive/Scud/issues/61), [#65](https://github.com/Astraive/Scud/issues/65) · **2026-12-22 UTC**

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

[store.rs](../../crates/scud-store/tests/store.rs) tests the record alone, on hand-written packages.

## Observations

| Ticket | Expected | Observed |
| --- | --- | --- |
| INV-001 | Two reads give the same rows with their own reasons. | store.rs, `a_repeated_observation_keeps_its_rows_and_generation`. In the root, 4 explicit and 138 dependency packages, the names of `pacman -Qqe` and `-Qqd` |
| INV-001 | An absent reason is unknown. | replies.rs, `an_absent_or_new_reason_is_unknown`; with the real pacman, native.rs, `inventory_keeps_native_versions_and_reasons` |
| INV-002 | Readers see a whole old or new inventory. | A reader during 39 writes of 500 packages never saw a mixture: store.rs, `a_reader_sees_a_whole_old_or_a_whole_new_inventory` |
| INV-002 | An incomplete read marks nothing as removed. | pacman killed after one record, and one record short: both fail (replies.rs, `an_interrupted_or_partial_inventory_is_an_error`). In the root, the record kept every byte after a failed read. |
| INV-002 | An older read does not replace a newer record. | The backend is asked only after the record is locked: command_line.rs, `the_backend_is_asked_only_after_the_record_is_locked` |
| INV-003 | Counts, target and reasons survive an upgrade and its reversal. | Format 1 to 2 and back, byte for byte, with the old revision kept: store.rs, `an_upgrade_keeps_every_row_and_can_be_undone` |
| INV-003 | A newer format is not written. | File and date unchanged: store.rs, `a_file_that_scud_does_not_understand_is_not_written` |
| INV-004 | Each change has its old and new identity. | With pacman in the root: added `scud-sample 1-1`, changed `1-1` to `2-1`, changed from explicit to dependency, removed. One generation each |
| INV-004 | An external addition is not eligible for automatic cleanup. | It is `unmanaged` and its cause is `external`. No request was created. |
| INV-005 | The last observation is dated and scoped. | `Last known, may be out of date in native: 142 packages, reported by pacman at 2026-12-22T20:05:57Z, generation 5` |
| INV-005 | An unavailable database gives no fresh empty list. | Exit 7, `backend-unavailable` and the last 142 rows with `current: false`. pacman alone created an empty database at this point. |
| NAT-004 | Identity and version match pacman. | Equal to `pacman -Q` for all packages, for root and for an ordinary user |
| NAT-004 | Repeating changes neither ownership nor native data. | After every change, two more runs left the native files and the generation alone |

## Review record

| Field | Value |
| --- | --- |
| Observation | Environment `native`, generations 1 to 5 |
| Inventory fingerprint | The digest of `pacman -Q` above, at the start and after the removal |
| Native reasons | `explicit` and `dependency` from pacman, `unknown` from a database entry with the undefined reason 2 |
| Delta | The four changes above |

## Not run

- **A virtual machine or a real host:** not run. The change was made in a throw-away copy of the root, not in a booted guest.
- **Request ownership other than `unmanaged`:** there is none yet. Retest when Scud can install something.
