# SCUD-TXN-007: receipt for a diagnosis and a report

Decision: [what is wrong, and what may be shown of it](../../docs/decisions/scud-txn-007.md) · Issue [#234](https://github.com/Astraive/Scud/issues/234) · **2026-12-25 UTC**

## Inputs

The revision, the machines, the images and the test are those of [SCUD-TXN-006](scud-txn-006.md#inputs). [every_root.py](../foreign-root/every_root.py) has the checks in **containers** on [the runner](https://github.com/Astraive/Scud/actions/runs/51838615847/job/160264012763) and in [the Arch VM](https://github.com/Astraive/Scud/actions/runs/51838615847/job/160264012437), a **KVM guest**. What is marked **fixture** ran in [doctor.rs](../../crates/scud-cli/tests/roots/doctor.rs) and [inspect.rs](../../crates/scud-cli/tests/roots/inspect.rs), with a stand-in for the runtime and the package managers.

## Findings

Around every call the test compared the state and start time of all containers and a SHA-256 of every record of the user. They were the same each time. The fixtures compare every file of Scud.

| Finding | Made with | Observed |
| --- | --- | --- |
| `needs-repair` | Containers: an `ldconfig` that fails during an update | Found once. `scud env rebuild` with the ID worked, and the finding was gone. |
| `root-missing` | Containers: `podman rm` | Found once beside the first one. `scud env rebuild` worked, and then `scud doctor` said `Nothing needs attention.` |
| `room-low` | Containers: records on a file system of one megabyte | The only finding there |
| `record-unreadable`, `runtime-not-ready` | Containers: the file of an operation damaged and the `podman` program taken away | Two findings about what could not be looked at, `insufficient-evidence` and exit code 7 |
| `native-lock-held` | VM: `pacman -R jq` that waits for an answer | Found with its process, and the `ps` command showed `pacman -R jq` |
| `native-lock-left` | VM: a lock file without a process | The `fuser` command found that nobody has it. The file was still there. |
| `operation-unresolved` | VM: Scud and the root killed while dpkg worked | Found once. After `scud reconcile` it was gone, and the root was `needs-repair`, which is true. |
| `needs-repair` of the host | Fixture | It stays until a later change succeeds. |
| `environment-not-ready`, `root-unknown`, `native-unreadable`, `room-unknown` | Fixture | Each once with its command |
| Other records, among them the registry | Fixture | Each is `record-unreadable`. The registry is one finding, and its command does not move it away. |

With one runtime that is silent and one record that is damaged there is never an answer without findings (`what_cannot_be_looked_at_is_a_finding_and_never_silence`).

## The report

In the containers, `marker0042` was the name of the user, the request and a part of the names of the environment, the home and the project. A script of a package printed a sentence, a path in the home and `https://marker0042@mirror.invalid/marker0042`.

| Criterion | Observed |
| --- | --- |
| 3. Without a marker | `scud inspect` had neither `marker0042` nor the sentence, as text and as JSON. It had the operation, seven planned packages, five changes, the times of its states and `needs repair`. It counted 10 names, 1 user, 1 request, 1 path, 2 addresses and 7 messages. |
| 3. The complete record | `scud history` for the same operation still had the marker and the sentence. |
| 3. The address of a mirror | Fixture: a root whose repository has the marker as user, password and path of its address, in its suite and in its keyring. The report had none of them and counted the address (`names_and_paths_are_left_out_and_counted`). |
| 3. Every other text | Fixture: a marker in every text of the operation and of its root, one after the other. It was shown from 16 kinds of place in the operation and 3 in the root, and that is the list in `a_record_shows_only_what_was_chosen`: names and versions of packages, versions of tools, times, and the system. |
| 4. With `--messages` | `W: a script may print anything, also [home] and https://[...]@mirror.invalid/[...]`, with the warning that scripts can print anything |

In the VM, the report about the interrupted operation said `outcome: not known` and named `operation-unresolved`.

## What the runs found

- `scud doctor` called the inventory of an environment unreadable as soon as somebody had used `scud list`, because it read it as Podman's and not as the package manager's. [This job](https://github.com/Astraive/Scud/actions/runs/51837570111/job/160260659293) failed because of it. It is corrected, and `nothing_is_found_where_nothing_is_wrong` now lists the packages first.
- `scud reconcile` gave up at an operation in a root that a rebuild had replaced, and that operation blocked every later change. It does not any more.

## Cleanup

As in [SCUD-TXN-006](scud-txn-006.md#cleanup). The file system of one megabyte was unmounted, `podman` and the damaged record were put back, and the lock was deleted.

## Not run

- **Checkpoints.** They are not in this revision, so neither command says anything about them.
- **A full disk of pacman or Podman.** Only the fixtures have those. The full disk of the container run had Scud's records.
- **A damaged record in the VM**, and **a physical machine.**
