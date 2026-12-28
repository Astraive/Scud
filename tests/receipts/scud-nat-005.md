# SCUD-NAT-005 to 007: install and removal receipt

[Decision](../../docs/decisions/scud-nat-005.md) · Issues [#32](https://github.com/Astraive/Scud/issues/32), [#35](https://github.com/Astraive/Scud/issues/35), [#42](https://github.com/Astraive/Scud/issues/42) and their children · **2026-12-23 UTC**

## Inputs

| Field | Value |
| --- | --- |
| Revision under test | `f6f2cc1b7b9933f23f3762aaf883590b06315cb4`, which has the corrections after the first review of [#216](https://github.com/Astraive/Scud/pull/216) |
| Run | [Arch root, 51232708741](https://github.com/Astraive/Scud/actions/runs/51232708741): every check passed |
| Root | [target.json](../arch-root/target.json): a pinned Arch root on a GitHub runner, **not a virtual machine**. [lifecycle.py](../arch-root/lifecycle.py) uses it with a small repository, signed by a key of the run, and for `jq` with Arch's own files. |
| Guest | The host image of [target.json](../proof/target.json): **a virtual machine with KVM**, booted with its own kernel 7.3.8-arch1-1 and systemd. [run_native.py](../proof/run_native.py) uses only Arch's own packages. |
| Solver | pacman 7.1.0.r9.g54d9411-4, package lists of 2026-12-15 |
| Stand-ins | [replies.rs](../../adapters/pacman/tests/replies.rs) replaces pacman, and [lifecycle/mod.rs](../../adapters/synthetic/tests/lifecycle/mod.rs) the whole backend, to count what is dispatched. |
| Reviewer | Self-check by the author, Claude. Independent review happens on the pull request. |

No owner had approved these targets at that time. On 27 December 2026 the owner [approved](https://github.com/Astraive/Scud/issues/35#issuecomment-8123076532) pacman and the Arch root above. That does not name the guest, whose image the approval in [#10](https://github.com/Astraive/Scud/issues/10) covers for the proof run of SCUD-LAB-001 only.

## Preparation

| Ticket | Expected | Observed |
| --- | --- | --- |
| PREP-001 | The actions match the native transaction. | Same packages, order, files and digests as `pacman -Sp`, and after the change exactly these in the database. A replacement names the package that goes and its successor. |
| PREP-001 | An open provider choice keeps the plan from being applied. | `there are 2 providers available for scud-virtual`, no actions, `plan-blocked`; its ID approves nothing. A missing dependency does the same. |
| PREP-002 | Equal inputs give one ID, whatever the order of keys. | lifecycle/mod.rs, `the_order_of_keys_does_not_change_a_plan`. The ordinary user and root got the same ID in the root and in the guest. |
| PREP-002 | A changed file voids the approval. | One other digest gives `stale-plan`: `a_plan_is_refused_once_any_input_changed` |
| PREP-003 | A cached file is not charged again, and uncertainty is visible. | One cached package of two: only the other one counts (replies.rs, `a_plan_has_exactly_what_pacman_selected`). Both cached: 0 bytes. The installed size is marked as rounded. |
| PREP-003 | An unknown restart is not shown as none. | `Restart needed: unknown`, apart from `no` and `yes`: `an_unknown_effect_differs_from_none` |
| PREP-004 | The refusal names the part that changed. | Installed packages, package lists, configuration, or the proposal |
| PREP-004 | No stale action reaches the native change. | No dispatch at all, and no transaction in pacman's log. A change after Scud's last look is caught under pacman's lock, and pacman gets no yes: replies.rs, `pacman_is_told_to_go_on_only_with_the_authorized_transaction` |
| PREP-005 | Two previews are the same, and both outputs name the same effects. | Equal in every JSON field. The text has the same actions, checks and plan ID. |
| PREP-005 | Nothing is installed, owned or started. | Contents and dates of every native file, the log and lock included, the packages with their reasons and `/etc/systemd` were equal. |
| NAT-005 | Output that is not understood ends without a plan. | Six unknown questions, counts and lines: replies.rs, `an_answer_that_is_not_understood_gives_no_plan` |

## Change

| Ticket | Expected | Observed |
| --- | --- | --- |
| APPLY-001 | An approval releases only the reviewed plan. | Another state, target generation or package needs a new one, also with `--plan`. Without a terminal and without an ID the plan is shown and the command fails. In the guest, a `y` typed before the plan was there did not count. |
| APPLY-002 | Only a completely verified set is eligible. | Changed contents, a missing signature and the signature of another file: nothing was installed. Missing evidence for one of two files: no dispatch (`only_completely_verified_files_are_eligible`). |
| APPLY-003 | The second change reports contention and works after a normal release. | While a real pacman held its lock, Scud waited two seconds and ended with `backend-busy`. The same plan worked after the release. |
| APPLY-003 | No foreign lock is touched. | Same inode and date, and the holder went on. A lock that a killed pacman left also stayed. |
| APPLY-004 | The record can be matched with the native run. | Its ID is in pacman's logged command line, once |
| APPLY-004 | Nothing starts without a readable record. | No dispatch when it cannot be stored. An unfinished write is no operation: `nothing_starts_without_a_readable_record` |
| APPLY-005 | Both packages have native reasons. | Guest: `jq` explicit, `oniguruma` dependency, with signatures by Arch's keys |
| APPLY-005 | An interrupted change stays open until it is inspected. | Scud killed, pacman killed, and the power of the guest cut while pacman ran: each record had the plan and no result, and no new change started before `scud reconcile` |
| APPLY-005 | An end that nobody saw is no success. | Scud interrupted with its whole process group, as by Ctrl-C: pacman went on and finished. Scud and pacman killed in the last hook, after pacman had logged the end: `needs-repair` both times, and the unfinished hook `zz-last.hook` is named |
| APPLY-005 | Any package that pacman can install works. | A package with the file name `Grüße, 世界`. Control: pacman in the plain C locale could not unpack it |
| APPLY-006 | The complete case has the expected versions and differences. | `succeeded` with each difference |
| APPLY-006 | A reported success without all effects needs repair. | `needs-repair`: `a_reported_success_without_the_planned_effects_needs_repair` |
| APPLY-006 | A failed transaction is judged by what it left. | A script printed pacman's own message about a held lock, and a later package failed. `needs-repair` with both changed packages, and pacman was started once |
| NAT-006 | A refused permission or stale plan changes nothing. | `permission-denied` and `stale-plan`, with equal native files |

## Removal

| Ticket | Expected | Observed |
| --- | --- | --- |
| REMOVE-001 | The preview names both packages that need the library. | `required-by` for `scud-other` and `scud-tool`. A package in `HoldPkg` is `protected`. |
| REMOVE-001 | Without that answer nothing is removed. | An unexplained failure gives no plan: replies.rs, `a_removal_that_pacman_does_not_explain_gives_no_plan` |
| REMOVE-002 | Only the named package is in the plan. | One action. `scud-own` is listed as not needed afterwards, `scud-lib` is not, and the changed configuration file is listed apart. |
| REMOVE-002 | The suggestion is not approved with it. | `scud-own` stayed; in the guest, `oniguruma` stayed |
| REMOVE-003 | The package goes and the shared dependency stays. | Nothing else in the package list was different |
| REMOVE-003 | A dependency that became explicit stops the old plan. | `stale-plan`, the installed packages changed |
| REMOVE-004 | The second request has its own receipt without a change. | Exit 3, `unchanged`, pacman not started |
| REMOVE-004 | The marker and other packages stay. | The file in the test account, `/etc/scud-tool.conf.pacsave` and every native file were the same |

## Review record

| Field | Value |
| --- | --- |
| Solver inputs | pacman's version, its effective configuration, all installed packages with reasons, and each package list, by SHA-256 in the plan |
| Plan in the guest | `1-7bc387eb-67d6875d-acabfbb1-6a779e603f3203f8c2cf9ce87f0b51d0fa78ef2fa48d55f125cf95bdca740601`: `oniguruma 6.9.10-3`, `jq 1.8.2-1` |
| Stale input | Refused before pacman is started, and again under its lock |
| Cleanup | The sealed root kept its first fingerprint and the image of the guest its digest. Both had their first packages again before they were thrown away. |

After the power cut, pacman's lock file was gone in this run, because pacman does not synchronize it. Scud's record was there. The case with a remaining lock ran in the root.

## Not run

- **A real computer:** not run. Retest when a maintainer names one.
- **The approved fixture of [#35](https://github.com/Astraive/Scud/issues/35):** nobody has approved one. Retest after an approval by an owner.
- **A coherent upgrade ([#36](https://github.com/Astraive/Scud/issues/36)):** Scud refuses partial upgrades and has no upgrade yet.
- **Proof that the last hooks finished without Scud:** pacman logs only their start, so Scud asks for a look instead.
