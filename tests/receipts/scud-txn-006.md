# SCUD-TXN-006: receipt for one command for every root

Decision: [one command for every root](../../docs/decisions/scud-txn-006.md) · Issue [#233](https://github.com/Astraive/Scud/issues/233) · **2026-12-25 UTC**

## Inputs

| Field | Value |
| --- | --- |
| Scud | Revision `dfe6c2d9b723ee624ff900a8a5242c7b91516e3a` |
| Runner | [Every root on the runner](https://github.com/Astraive/Scud/actions/runs/51850201029/job/160301070445): **containers** on GitHub's `ubuntu-24.04` machine with its own Podman (the exact version is not in the log), as a user made for the test. Scud has no adapter for that host, so there is no entry of a host. |
| Arch VM | [Every root in an Arch VM](https://github.com/Astraive/Scud/actions/runs/51850201029/job/160301070289): a **KVM guest** with Podman 6.2.1, crun 1.31 and Linux 7.3.8, from the image and package snapshot of [target.json](../proof/target.json), and the containers in it |
| Roots | Ubuntu 24.04 and Fedora 45, x86_64, from the approved images in [images.json](../../crates/scud-runtime/images.json) |
| Lists | Ubuntu's `noble` of 2024-04-25 with `noble-updates` of 2026-12-25T05:30:12Z, Fedora's `updates` of 2026-12-25T00:24:10Z |
| Older packages | `libjq1` 1.7.1-3build1 and `vim-minimal` 2:9.2.1129-1.fc45, installed by their version from those lists |
| Reviewer | Self-check by the author, Claude. Independent review happens on the pull request. |

[every_root.py](../foreign-root/every_root.py) runs the real `scud`, and reads the packages with `dpkg-query`, `rpm` and `pacman`. What is marked **fixture** ran in [the tests of all roots](../../crates/scud-cli/tests/roots/mod.rs), with a stand-in for the runtime and the package managers.

## Observations

| Criterion | Where | Observed |
| --- | --- | --- |
| 1. Three ends | Containers | The project that `lost` shares was moved away, and `ldconfig` of `broken-marker0042` was replaced by a script that fails. One command with three plans gave `fine` as `success`, `broken-marker0042` as `partial` with `needs-repair` and `lost` as `failed` with `backend-unavailable`. The whole was `partial` with exit code 6. RPM listed exactly the 2 changes of its entry and dpkg exactly the 5 of its own. The packages of `lost` were the same as before, and no root was left running. |
| 1. Plans and dates | Containers | The preview had the three roots in the order of their IDs, each with its plan and the dates above. The dates were those that the package managers' own files have. |
| 2. A user and the host | VM | The user got `ubuntu` and `fedora` updated. The last entry was the host with its plan for `jq`, the dates of its lists, `requiresRoot` and `permission-denied`, exit code 6. A SHA-256 over every file of pacman's packages and lists, Scud's records of the system, the lock and `pacman -Q` was the same before and after. |
| 2. Root and the host | VM | `sudo scud update --all` with the plan from that entry updated `jq`, and said that it is about user 0. |
| 3. Killed between two roots | Containers | Scud was killed with `SIGKILL` after its line `2 of 2`. The first root had the newer package and the second one the old one. The same command with the same request was `unchanged` for the first and `success` for the second, with one operation more in the history. |
| 4. Nothing left | Containers and VM | Then every root was `unchanged`, and so was the whole, with exit code 3. In the VM these were the two roots and the host. |
| 4. One that could not be asked | VM | With pacman's lock there and `--wait 0`, the two roots were `unchanged`, the host was `failed` with `backend-busy`, and the whole was `failed` with exit code 7. |
| Interruption before a change | [Containers](https://github.com/Astraive/Scud/actions/runs/52089507368/job/161064709825) at `1c6490de`, 2026-12-27 | `SIGINT` went to Scud's whole group of processes while Podman took the checkpoint of the first root. Scud said at once that it was interrupted. Both roots were `not-started` with their old packages, the history had no new operation, and Podman had no new checkpoint. |
| Interruption | Containers | `SIGINT` went to Scud's whole group of processes while the first root changed. That change came to its end as `success`, the second root was `not-started` with its old package, and the whole was `partial`. |
| The way back | Containers and VM | The preview had a checkpoint for each environment and `native-host` for the host. Afterwards the entry of each updated environment named the one checkpoint that Podman had of it, `lost` had none, and the receipt of the host said `native-host`. |
| Without a checkpoint | Containers | While `sleep` ran in one root, its entry was `failed` with `checkpoint-failed`, which named `sleep`, and its package was the old one. The preview with `--no-checkpoint` named a command with the same option. With it the root was updated, its entry said `declined`, and it had no new checkpoint. |
| A hold | Containers | With `apt-mark hold libjq1` the plan had 6 other actions, and a remark that names `libjq1`. |
| An operation without an end | VM | Scud and the root were killed while dpkg worked. After that, `ubuntu` was `rejected` with `plan-blocked`, and `fedora` and the host still answered. |

## Three ends beside the host, 2026-12-27

The review of the [gate](https://github.com/Astraive/Scud/issues/235) asked for the three ends in one run with a host. [Every root in an Arch VM](https://github.com/Astraive/Scud/actions/runs/52166550049/job/161311501090) made it at `a959fba9503dd308d1ab5732fa09bd84879985b2`: a **KVM guest** with Podman 6.2.1 and pacman 7.1.0, and roots with Ubuntu 24.04 and Fedora 45.

| Step | Observed |
| --- | --- |
| A user updates all three. `ldconfig` in the Ubuntu root fails. | Fedora was `success`, Ubuntu `partial` with `needs-repair`, and the host `unauthorized` with `permission-denied` and its plan for `jq`. The whole was `partial` with exit code 6. RPM listed exactly the 2 changes of its entry and dpkg exactly the 5 of its own. pacman's packages, lists and lock were the same, and Podman had one checkpoint for each environment. |
| `sudo scud update --all` with the plan of that entry | The host was `success`: `jq` 1.0-1 became 1.8.2-1. |
| The way on | `scud doctor` had one finding, with `scud repair` for the Ubuntu root. After `ldconfig` was back, one repair and one update gave it the newer package, and then all three were `unchanged`. |

The host could not start because a user may not change it. A host that breaks in the middle of the same command was not run.

## Fixtures

| Statement | Test |
| --- | --- |
| Every combination of the ends of three roots has the right status for the whole | `envelope.rs` in `scud-core`, 1,728 combinations |
| Only a root whose plan is named is changed; a plan of no root is a warning; `--env` and `--scope` do not go with `--all` | `only_a_named_plan_is_carried_out` |
| After an interruption the rest is `not-started`, and no approved plan is called outdated; before the first turn nothing has changed | `an_interruption_leaves_the_rest_not_started` |
| An interruption at each of the moments at which Scud looks for one leaves every root either updated or `not-started`, and no checkpoint that nobody needs | `an_interruption_before_a_change_begins_leaves_that_root_too` |
| Scud looks for an interruption right before it writes the record with which a change begins, and once more before it starts the package manager. Without either look the test fails | `the_last_looks_before_a_change_are_both_there` |
| An interruption ends the wait for another Scud that has the lock. No operation is recorded, and the entry has the plan. | `an_interruption_ends_the_wait_for_another_scud`, with the real program and a signal in [process.rs](../../adapters/synthetic/tests/process.rs) |
| A root whose checkpoint fails after the approval still has its plan, and nothing calls that plan outdated | `each_root_shows_its_way_back_and_loses_it_only_on_demand` |
| On a terminal each root is a question of its own, and Ctrl+C at a question ends the command in order | `on_a_terminal_each_root_is_a_question_of_its_own`; the second one with the real program on a terminal in [process.rs](../../adapters/synthetic/tests/process.rs) |
| An environment that is not finished, a host that does not answer and a registry that cannot be read are each an entry and no success | `everything_is_up_to_date_only_if_every_root_says_so`, `a_record_of_environments_that_cannot_be_read_is_no_success` |
| Each root shows its way back in a preview, a refusal and a receipt. A program that runs stops every environment, and `--no-checkpoint` none. Each operation leads back to its own checkpoint. | `each_root_shows_its_way_back_and_loses_it_only_on_demand` |
| A root is let go before the next one has its turn | `a_root_is_let_go_before_the_next_one_has_its_turn` |

## What went wrong before

| Job | What failed | Cause |
| --- | --- | --- |
| [Runner](https://github.com/Astraive/Scud/actions/runs/51836365966/job/160256806857) | After the diagnosis, before the interruptions | The test wanted to make a package old that was old already. |
| [Runner](https://github.com/Astraive/Scud/actions/runs/51837570111/job/160260659293) | `scud doctor` after `scud list` | An error in Scud, see [SCUD-TXN-007](scud-txn-007.md#what-the-runs-found) |
| [VM](https://github.com/Astraive/Scud/actions/runs/51846899991/job/160290440367) | Before any check | Arch's archive did not answer, so Podman could not be installed in the VM. |

The review of the pull request found three more: an interruption was only noticed between two roots, a plan that was approved and could not be carried out was called outdated, and a record that could not be written after a change looked like a refusal. The first two have the tests above. The third one is corrected too, and its test, with a full disk, comes with SCUD-TXN-002.

On 27 December, at `f84f7f77`, [the VM job](https://github.com/Astraive/Scud/actions/runs/52159524762/job/161288936496) stopped before the first update, because `jq` could not be installed on the host. The test hid pacman's message, so the cause is not proven. Twenty minutes earlier [another job](https://github.com/Astraive/Scud/actions/runs/52159524767/job/161288936116) could not get packages from Arch's archive. The test shows the message now.

## Cleanup

The test user, its roots and its records were only on the runner, which is thrown away. The changes of the VM were in an overlay that was deleted, and its image was the same afterwards.

## Not run

- **An update that was available without the test's help.** The older packages were installed by the test. For the host, the test changed the version in pacman's own record of `jq` to 1.0-1, because its repository is fixed to one day.
- **Debian and Kali** in the same command. They have the adapter of Ubuntu.
- **aarch64** and **a physical machine.**
