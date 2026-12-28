# SCUD-TXN-007: receipt for a diagnosis and a report

Decision: [what is wrong, and what may be shown of it](../../docs/decisions/scud-txn-007.md) · Issue [#234](https://github.com/Astraive/Scud/issues/234) · **2026-12-25 UTC**

## Inputs

The revision, the machines, the images and the test are those of [SCUD-TXN-006](scud-txn-006.md#inputs). [every_root.py](../foreign-root/every_root.py) has the checks in **containers** on [the runner](https://github.com/Astraive/Scud/actions/runs/51850201029/job/160301070445) and in [the Arch VM](https://github.com/Astraive/Scud/actions/runs/51850201029/job/160301070289), a **KVM guest**. What is marked **fixture** ran in [doctor.rs](../../crates/scud-cli/tests/roots/doctor.rs) and [inspect.rs](../../crates/scud-cli/tests/roots/inspect.rs), with a stand-in for the runtime and the package managers.

## Findings

Around every call the test compared the state and start time of all containers and a SHA-256 of every record of the user. They were the same each time. The fixtures compare every file of Scud.

| Finding | Made with | Observed |
| --- | --- | --- |
| `needs-repair` | Containers: an `ldconfig` that fails during an update | Found once. `scud env rebuild` with the ID worked, and the finding was gone. |
| `root-missing` | Containers: `podman rm` | Found once beside the first one. `scud env rebuild` worked, and then `scud doctor` said `Nothing needs attention.` |
| `checkpoint-missing` | Containers: `podman image rm` of the checkpoint of a root that is fine | Found beside the other two, with that root. `scud env checkpoint` with `--remove` worked, and the finding was gone. |
| `room-low` | Containers: records on a file system of one megabyte | The only finding there |
| `record-unreadable`, `runtime-not-ready` | Containers: the file of an operation damaged and the `podman` program taken away | Two findings about what could not be looked at, `insufficient-evidence` and exit code 7 |
| `native-lock-held` | VM: `pacman -R jq` that waits for an answer | Found with its process, and the `ps` command showed `pacman -R jq` |
| `native-lock-left` | VM: a lock file without a process | The `fuser` command found that nobody has it. The file was still there. |
| `operation-unresolved` | VM: Scud and the root killed while dpkg worked | Found once. After `scud reconcile` it was gone, and the root was `needs-repair`, which is true. |
| `needs-repair` of the host | Fixture | It stays until a later change succeeds. |
| `environment-not-ready`, `root-unknown`, `checkpoint-unknown`, `native-unreadable`, `room-unknown` | Fixture | Each once with its command |
| Other records, among them the registry | Fixture | Each is `record-unreadable`. The registry is one finding, and its command does not move it away. |

The message about the root that needs repair named `scud rollback` with its checkpoint. In the VM, going back to it left nothing to find. **Fixture:** a root and the checkpoint that it was made from are both gone. Each is one finding, and the two commands settle both (`a_root_and_the_checkpoint_that_it_was_made_from_can_both_be_gone`). A checkpoint that was cut off while it was made is no finding.

With one runtime that is silent and one record that is damaged there is never an answer without findings (`what_cannot_be_looked_at_is_a_finding_and_never_silence`).

## The report

In the containers, `marker0042` was the name of the user, the request and a part of the names of the environment, the home and the project. A script of a package printed a sentence, a path in the home and `https://marker0042@mirror.invalid/marker0042`.

| Criterion | Observed |
| --- | --- |
| 3. Without a marker | `scud inspect` had neither `marker0042` nor the sentence, as text and as JSON. It had the operation, seven planned packages, five changes, the times of its states and `needs repair`. It counted 10 names, 1 user, 1 request, 1 path, 2 addresses and 7 messages. |
| 3. The complete record | `scud history` for the same operation still had the marker and the sentence. |
| 3. The address of a mirror | Fixture: a root whose repository has the marker as user, password and path of its address, in its suite and in its keyring. The report had none of them and counted the address (`names_and_paths_are_left_out_and_counted`). |
| 3. Every other text | Fixture: a marker in every text of the operation and of its root, one after the other. It was shown from 17 kinds of place in the operation and 3 in the root, and that is the list in `a_record_shows_only_what_was_chosen`: names and versions of packages, versions of tools, times, the system and the ID that Scud gave the checkpoint. |
| 4. With `--messages` | `W: a script may print anything, also [home] and https://[...]@mirror.invalid/[...]`, with the warning that scripts can print anything |

Fixture: `known_private_text_is_replaced_and_nothing_else` has addresses with a comma, a semicolon, brackets and an apostrophe in them, with a user and a password, and with the number of a host. Nothing but the host is left of any. After `scud env remove`, the shared directories of the messages were still replaced, and with a registry that cannot be read `--messages` was refused (`free_text_is_shown_only_on_demand_and_without_what_is_known`).

**The host and Fedora, 2026-12-27.** In [the VM](https://github.com/Astraive/Scud/actions/runs/52166550049/job/161311501090), at `a959fba9503dd308d1ab5732fa09bd84879985b2`, `marker0042` was the request of both operations and a part of the name of the Fedora environment. `scud history` had it in both complete records. As text and as JSON, `scud inspect` had neither the marker nor a path in `/home`, and still had the operation, the packages, the versions and `succeeded`. For Fedora it counted 4 names, 1 user, 1 request, 1 path, 3 addresses and 1 message, and for the host 4 names, 1 user and 1 request. Fixture: an operation of the host with the marker in its name, authority, remarks, blockers, leftovers, messages, failed steps, new configuration and problems. The report had none of them, and what it had from the record is the list in `an_operation_of_the_host_shows_no_more_than_one_of_an_environment`.

**The checkpoint.** In the containers, the report had its ID, its 57 MiB and `which is still there`. After Podman had lost that of another root, the report about its operation said `missing` and named `checkpoint-missing`, and after Scud had forgotten it, `removed`. In the VM it was still there after the operation was cut off. Fixture: all four answers, and an operation with `--no-checkpoint`, in `a_checkpoint_is_shown_with_what_became_of_it`.

In the VM, the report about the interrupted operation said `outcome: not known` and named `operation-unresolved`.

## What the runs found

- `scud doctor` called the inventory of an environment unreadable as soon as somebody had used `scud list`, because it read it as Podman's and not as the package manager's. [This job](https://github.com/Astraive/Scud/actions/runs/51837570111/job/160260659293) failed because of it. It is corrected, and `nothing_is_found_where_nothing_is_wrong` now lists the packages first.
- An operation in a root that a rebuild had replaced blocked every later change. It blocks nothing any more, and `scud reconcile` [closes it](scud-txn-003.md).
- The review of the pull request found that an address ended at signs that are allowed in it, so passwords and paths after them were shown, and that the shared directories of a removed environment were not known. Both are corrected.

## Cleanup

As in [SCUD-TXN-006](scud-txn-006.md#cleanup). The file system of one megabyte was unmounted, `podman` and the damaged record were put back, and the lock was deleted.

## Not run

- **`podman image prune --all`** itself. The test removed one image by its name, which leaves the same.
- **A full disk of pacman or Podman.** Only the fixtures have those. The full disk of the container run had Scud's records.
- **A damaged record in the VM**, and **a physical machine.**
