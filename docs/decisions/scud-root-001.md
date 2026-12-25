# SCUD-ROOT-001: the record of environments

**Decision: one JSON file per owner, replaced as a whole, is the authority on Scud's environments.** It covers SCUD-ENV-001 to SCUD-ENV-004 and lives in `crates/scud-store/src/environments`. The [command line reference](../reference/command-line.md#environments-of-other-distributions) describes the behavior and the [receipt](../../tests/receipts/scud-root-001.md) has the observations.

| Question | Choice |
| --- | --- |
| Why not SQLite, now that there are several kinds of records? | The [inventory decision](scud-nat-004.md) puts it off until requests, bindings and transactions need queries across records. Environments, names and generations are always checked together and one user has few of them, so one file that a rename replaces gives the atomic step that promotion needs, without another dependency. |
| What identifies an environment? | `env-` and 128 random bits. The record never gives an ID out twice and keeps the entry of a removed or failed environment, so an old ID never means something else. |
| What is a name? | A separate table from name to ID, unique for one owner. A rename changes only that table. A name in both user and system scope has to be qualified; Scud does not guess. |
| What is a generation? | One root with everything that went into it: distribution, release, architecture, image digests, repositories and runtime. It is written once; only its state changes. A rebuilt environment gets the next number, and the old entry stays readable. |
| How is an old result kept from reaching a new root? | A target from an earlier result carries ID, owner, runtime and generation. All four have to match. `--generation` does the same for people. |
| Who owns what? | The writable root belongs to one generation, the data volume to one environment. The base image is read-only, belongs to nobody and lists its users. A record in which two environments claim one place is refused, whoever wrote it. |
| What does removal take? | The roots, unless one of them runs. Data volumes are only ever listed as kept. An image that no environment uses any more is reported and left to Podman, because other containers of the user may need it. |

## States

A generation has one of ten states. Only `ready` and `running` can be used.

| From | To |
| --- | --- |
| `provisioning` | `ready`, only together with what was found inside the root; `failed` |
| `failed` | `removed` |
| `ready` | `running`, `updating`, `archived`, `removing`; `superseded`, only together with its successor |
| `running` | `ready` |
| `updating` | `ready`, `needs-repair` |
| `needs-repair` | `ready`, `updating`, only for a [repair](scud-txn-002.md), `removing`; `superseded`, only together with its successor |
| `superseded`, `archived` | `removing` |
| `removing` | `removed` |

Whoever works on a root holds a file lock that also ends with a crash. A root that is `provisioning` or `updating` without a lock was interrupted. It already is unusable, and the next command that creates, rebuilds or removes something settles it: an unfinished root is removed and becomes `failed`, an interrupted change becomes `needs-repair`.

A [package change](scud-root-005.md) moves a root to `updating` and back. `running` stays unused: whether a root runs is [asked and not recorded](scud-root-004.md), because a record of it would be wrong after a crash. `archived` waits for the export. Both are tested in the record.

## Limits

- The record says what Scud did. If someone removes a container with Podman itself, `scud env list` still shows the environment, with its root as `missing`.
- Scud only reads the system record, `/var/lib/scud/environments`. Nothing writes it yet, because every environment belongs to a user.
- Superseded roots use disk space until the environment is removed.
