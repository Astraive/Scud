# SCUD-TXN-001: the history of one operation

**Decision: every operation has one record in one environment, and the record holds its history.** It covers SCUD-TXN-001 and SCUD-JOURNAL-001. The history is a part of the record that Scud already kept for each change (`crates/scud-store/src/journal.rs`), and not a second log beside it. So both are replaced in one step and cannot disagree. The states are in `crates/scud-core/src/history.rs`. The [receipt](../../tests/receipts/scud-slice-001.md) has the observations. It was written by Claude; the review by a maintainer is still open.

## The states

| State | What is known then | Who answers for it |
| --- | --- | --- |
| `planned` | Exactly this plan is to be carried out. The record also has the approval, if one was needed. | The user |
| `verified` | Every file was checked, and the plan is still the current one. | The package manager's adapter |
| `applied` | The package manager reported back, whatever it said. | The adapter |
| `reconciled` | Scud compared the installed packages with the ones before and with the plan. | This version of Scud |
| `finalized` | It is known how it ended: as planned, unchanged or not applied. Nothing is left to do. | Scud, or the adapter if the package manager was stopped before any change |
| `repair-required` | The environment is not as planned. | Scud |

```mermaid
stateDiagram-v2
    [*] --> planned
    planned --> verified
    planned --> finalized: nothing had to change
    verified --> applied
    verified --> reconciled: nobody saw the end
    applied --> reconciled
    applied --> finalized: stopped before any change
    reconciled --> finalized
    reconciled --> repair_required
```

No other order is accepted, neither in memory nor when a record is written or read. The last state always has to fit to the recorded outcome.

**What is on the disk decides what may be believed.** `planned` and `verified` are written together, synchronized and read back before the package manager is started. So after a crash, a record that ends with `verified` means that a change may have happened. `scud reconcile` then looks at the packages and goes on with `reconciled`. It never adds an `applied`, because nobody heard the report.

**Messages on the screen and the status of a command are no evidence.** They can be lost, and nothing reads them back.

## One event

| Field | Purpose |
| --- | --- |
| `transactionId` | The operation. It is also the name of the file. |
| `requestId` | What the user asked for once, from `--request` or a random one. |
| `environmentId`, `generation` | The root whose packages it is about. `generation` is null where the backend counts none. |
| `plan` | The ID of the plan, a digest of its actions, files, policy and everything that it depends on. |
| `ordinal` | Its place, counted from 1 without a gap. |
| `state`, `at`, `authority` | What was reached, when, and who answers for it. |

Each event names all of this itself. An event of another operation, request, environment, generation or plan in the same record makes the whole record invalid. As long as one record cannot be read, Scud starts no change: nobody knows what happened.

What changed is in the outcome of the record. What did not is what the digest of the inventory in the plan and the baseline show.

## Requests

- **The same request in the same environment has one operation.** Repeating the command returns what is recorded, with the status `unchanged`, and starts nothing. If the outcome is not known, the answer is `operation-unresolved`.
- **It is looked up before a source and an environment are chosen**, and again under the lock, so of several at once one carries it out. What was done already changes what Scud would choose now: the environment may need repair, or the source may have a newer version. A lookup after that choice would propose a second environment for the same request.
- **The record has the command as it was typed**, in `asked`: the package, and `--env` and `--scope` if they were given. That is compared, and never the chosen version.
- **For something else, the ID is refused**, and also for a newer generation of the environment. What was done to the old root says nothing about the new one.
- **One request can go to several environments**, if each command names its own with `--env`. Without it, the answer is that of the command that did not name one either. Each has an operation with a complete history of its own. There is no operation over several roots, and nothing says that all of them ended in the same way.

The outcome is written last, after who asked for the package and its exports are up to date. If Scud is stopped in between, the operation is unresolved, and `scud reconcile` does the rest.

## Versions

The records have format 2. Format 1 had no events. Such a record is still read, and `scud reconcile` still adds its outcome, but it stays in format 1 without a history: what happened then is not known, and Scud makes nothing up. A record with a higher format is refused.

## Limits

- **It undoes nothing.** A history shows what became of an operation. There are no checkpoints and no restoring.
- `repair-required` is the end of an operation. A [repair](scud-txn-002.md) is another one, whose record names those that it finishes, or is done with the package manager. It shows in the state of the environment.
- The times come from the clock of the machine. Only the ordinals give the order.
- Nothing protects a record from its owner. The checks find mistakes and mixed-up files, and no forgery.
- Other changes that Scud records, such as a new root, have their own [record](scud-root-001.md) and no events here.
