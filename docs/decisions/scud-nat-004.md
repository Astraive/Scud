# SCUD-NAT-004: the record of installed packages

**Decision: one JSON file per environment and user, replaced as a whole.** It covers SCUD-INV-001 to SCUD-INV-005 and lives in `crates/scud-store`. The [command line reference](../reference/command-line.md#record-of-installed-packages) describes the behavior and the [receipt](../../tests/receipts/scud-nat-004.md) has the observations.

| Question | Choice |
| --- | --- |
| SQLite, as the [architecture](../architecture/package-management-architecture.md#17-state-caches-and-storage) proposes, or files? | Files, for now. There is one kind of record, always read and written whole. A rename gives readers the old or the new one without another dependency. Requests, bindings and transactions will need queries across records; that is the time for SQLite. |
| What is a generation? | A count of the different inventories that Scud has seen in one environment. pacman has no counter of its own, so its target reports none. Environment and generation together identify an observation. |
| What does it keep? | The last generation, with what changed since the one before. It is not a history. |
| What if two reads overlap? | A process locks the record before it asks pacman and dates the read afterwards, so an older read never replaces a newer one. |
| When is a package the same one? | When its name and architecture are the same. A new version or reason is a change. A new architecture is a removal and an addition. |
| Who owns a package? | Nobody in Scud yet: every package is `unmanaged`, also one that Scud installed, which means that no automatic cleanup may take it. A change that a recorded operation made has the cause `operation` instead of `external`. Reconciling keeps the ownership of known packages and never creates a request. |
| How does a format change? | Reading accepts older formats without writing. The next write keeps the old contents beside the file and names the format and revision that they came from. A newer format is refused. |

Format 1 is the first shape of this file, before changes and ownership were added. No released Scud wrote it. It exists as a hand-written fixture that proves the upgrade and its reversal.

Each user has a separate record of the same system. A home directory shared by two machines would mix them up, because nothing in the record identifies the machine.
