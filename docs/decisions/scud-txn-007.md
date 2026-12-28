# SCUD-TXN-007: what is wrong, and what may be shown of it

**Decision: `scud doctor` only looks, and what it could not look at is a finding too. `scud inspect` shows a list of fields that was chosen, and no text with something taken out.** The code is in `crates/scud-cli/src/doctor.rs` and `inspect.rs`, and the [receipt](../../tests/receipts/scud-txn-007.md) has the observations. It was written by Claude; the review by a maintainer is still open.

## `scud doctor`

| Finding | Cause | Next command |
| --- | --- | --- |
| `operation-unresolved` | Nobody knows how an operation ended. | `scud reconcile`, for the host as root |
| `needs-repair` | A change did not end as planned. | `scud repair`, with `--env <environment>` or for the host as root |
| `environment-not-ready` | An environment is in the middle of something. | `scud reconcile` or `scud env remove <environment> --yes` |
| `root-missing` | Podman does not have the current root of an environment. | `scud env rebuild <environment>` |
| `runtime-not-ready` | Podman has a problem of its own. | `scud env doctor` |
| `root-unknown` | Podman did not say how a root is. | `podman inspect <root>` |
| `checkpoint-missing` | Podman does not have what the record calls a checkpoint. | `scud env checkpoint <environment> --remove <checkpoint>` |
| `checkpoint-unknown` | Podman did not say whether it has one. | `podman image inspect <image>` |
| `native-lock-held` | pacman's lock, and a process of pacman. | `ps` with that process |
| `native-lock-left` | pacman's lock without such a process. | `sudo fuser --verbose <lock>` |
| `native-unreadable` | pacman did not answer. | `scud list` |
| `record-unreadable` | One of Scud's own records cannot be read. | Depends on the record |
| `room-low`, `room-unknown` | The file system of packages, roots or records has little room, or cannot be measured. | What shows or frees the room |

- **One cause is one finding.** A root that is gone also has an open operation and a state that is not ready, and a new root settles all of it. One full disk that holds packages, roots and records is named once.
- **A lost checkpoint is found even if its environment is fine**, because nobody would notice before they need it. The next command makes Scud forget it. That also works if a root was made from it, once Podman has lost that root too. A checkpoint that is being made, or whose command was cut off, is no finding: any later command that changes something removes what is left of it.
- **Where a root is gone or needs repair, the message names the way back**, if Podman still has a checkpoint. The next command is one that works without it: `scud env rebuild` for a root that is gone, and [`scud repair`](scud-txn-002.md) for the other, whose message names the rebuild too.
- **It starts no root and takes no lock.** So it says nothing about the inside of a root, and that is a part of every answer. A running container would be a change, and a lock could make another Scud fail.
- **Not known is not fine.** A finding says with `examined` whether Scud could look. If one could not be looked at, the command ends with `insufficient-evidence` and exit code 7. Only if everything was looked at can the answer be that nothing needs attention. With findings and nothing unseen the exit code is 0: the command did what was asked.
- **A lock is never called stale.** Scud sees processes with the name of pacman, and another program can hold the lock. So the next command finds out whether somebody has the file open, and the message says what that means.
- **The record of environments is not to be moved away**, unlike the others. Without it Scud does not know its own roots. The finding names a command that lists them in Podman.

A change of the host that needs repair stays a finding until `scud repair` has finished it. A later change that succeeds is not enough, because it leaves alone what it is not about. `scud doctor` does not see that somebody has repaired it with pacman itself. For an environment its state decides, which `scud reconcile` brings up to date.

## `scud inspect`

A record is taken apart completely, field by field, and only what was chosen goes into the report. A new field does not compile until somebody decides about it. Searching a finished text for private parts would miss the next one.

| In the report | Left out and counted |
| --- | --- |
| Versions of Scud and of the package manager | Names of environments, of requesters and of repositories |
| The ID of the environment, its generation, scope and distribution | User numbers |
| The plan with the names and versions of packages, and the codes of what blocks it | Request IDs |
| The states with their times and what is between them | Shared directories, keyrings and configuration files |
| The outcome with every changed package, and how many steps failed | Addresses of repositories |
| The checkpoint with its size and whether it is still there, or why there is none | The directories that it leaves out |
| What `scud doctor` finds for this root now | Everything that somebody wrote for people |

A test puts a marker into every text of an operation and of its root, one after the other, and compares the places that are shown with a list.

**It is not anonymous.** The packages of a machine say something about its owner, and the ID of an environment is the same in each report. The report says that it has to be read first. Nothing is sent anywhere, and there is no file.

`--messages` adds the messages of the package manager, of its scripts and of Scud. Home directories, shared directories, the user's name and all of an address but its host are replaced. An address and a path end only at a space or at `<` and `>`, because most other signs are allowed in them, so sometimes too much is replaced. The shared directories come from the record of the environment, which stays when it is removed. If that record cannot be read, there is no `--messages`. All of this finds only what Scud knows. A script can print anything, and the output says so. `scud history` stays the complete record.

## Limits

- What the inside of a root would show, such as a damaged file or a missing package list, is not found.
- A repair of the host with pacman itself is not seen here. `scud repair` finds it in pacman's log and settles the operation without a change.
- A path with a space in it is replaced up to the space, unless it is a shared directory itself.
- An address with a password that has a raw `/`, a space or a `<` in it is not valid, and that sign ends its first part. If only digits are before a raw `/`, they look like a port: `http://alice:1234/x@mirror` becomes `http://alice:1234/[...]`, with the user's own name as `[user]`. What is behind a space or a `<` is shown.
- An address without `://` is recognized by its form: `me:password@host`, `git@host:path`, or a name with a dot and letters after the last one before a `/`, such as `mirror.example/repo?token=…`. A single name without a password, as in `mirror/repo` or `me@mirror/repo`, looks like a path and stays. A relative path whose first part has such a form, as in `linux.preset/x`, is replaced.
