# SCUD-TXN-006: one command for every root

**Decision: `scud update --all` is one update after the other and nothing over them.** Each environment and the host have a plan, an approval, a record and an end of their own. The command only goes through them and adds up. The code is in `crates/scud-cli/src/roots.rs`, and the [receipt](../../tests/receipts/scud-txn-006.md) has the observations. It was written by Claude; the review by a maintainer is still open.

## Why there is no common transaction

Package managers of several distributions cannot commit together, and an update that was made cannot be taken back everywhere. A command that promised all or none would have to lie about one of them. So it promises only what each root can keep, and says what became of each.

## Order and result

- First the environments of the user who runs the command, by their ID, then the host. The ID is random, so the order means nothing. It is only always the same.
- Every one of them is in the result, also one that is not ready, that this user may not change, or that was not reached. An environment that was removed, or whose creation failed, is none.
- An entry is the complete result that `scud update` has for this root alone. So there is no second format, and a program that reads one can read the other.
- The plan has the dates of the package lists that it was made from. A root with old lists says that nothing is left to do, and this shows how much that means. The dates are not part of the plan's ID: the digests of the lists are.
- **A root is let go before the next one has its turn.** Its container stops and its locks end, so a long update of the host holds no environment.

| The roots | Status of the command |
| --- | --- |
| All had nothing to do | `unchanged` |
| All were updated or had nothing to do | `success` |
| One is not as asked, and something changed or may have changed | `partial` |
| The package manager worked in one, and its record could not be written | `partial`, because something may have changed |
| One is not as asked, and nothing changed | The gravest reason, such as `failed` before `rejected` |

What an earlier run of the same request changed counts as changed. Every status that is no success comes with `not-every-root`, which names the roots.

## Approval

An approval counts for one plan of one root. On a terminal each root is a question of its own. Otherwise `--plan` is given once for each root. There is no ID for all plans together: it would be an approval of whatever the roots have in common, and one changed root would make it worthless for the others. An approved plan that belongs to no root gets the warning `stale-plan`, but only if every root has shown its plan: as long as one has not, for example because it is `not-started`, nobody knows whether the plan is its own.

Every root that could be planned has its plan or receipt in the result, also if its checkpoint, a download or a lock then stood in the way.

A root whose plan is not named is not changed, with `not-approved` and its plan. A named plan that no root has is a warning, because nobody can say for which root it was meant.

## The way back

Each environment has [its own checkpoint](scud-txn-003.md) before its update, and each entry names it. There is none of all roots together, and `scud rollback` takes back one operation in one root. The entry of the host says that Scud has none there.

- The way back is shown wherever somebody has yet to approve a plan: in a preview, in a question, and in the entry of a root that was not updated because nobody approved it.
- `--no-checkpoint` counts for all environments of the command. For only one of them, there is `scud update --env <environment> --no-checkpoint`.
- A root whose checkpoint cannot be made, for example because a program runs in it, is not updated and has `checkpoint-failed`. The others have their turn.

## The host and the user

`scud update --all` as a user updates the environments and shows the plan of the host with `permission-denied`. `sudo scud update --all` updates the host. It has no environments of the user, because root has records of its own, and the result says whose environments it is about. Scud does not look up who called `sudo`: that would run rootless containers of a person with the rights of root. One command that does both would need a privileged service, which does not exist.

## Failures and interruptions

- A root that fails does not stop the others. An operation without a known outcome blocks its own root only. Before, it blocked every environment of the user.
- An operation in a root that a rebuild replaced blocks nothing any more. Nobody can find out how it ended, and `scud reconcile` [closes it with that reason](scud-txn-003.md#going-back).
- The first `SIGINT`, `SIGTERM` or `SIGHUP` lets the change that has begun come to its end. The other roots are `not-started`. So is a root that is still being planned, waits for another Scud, or has its checkpoint taken or its packages downloaded: Scud looks once more right before it writes the record with which a change begins, and removes a checkpoint that nobody needs. It ends the step that it is in, says at once on standard error that it was interrupted, and a second signal ends it, as before. A key on the terminal reaches every process of the terminal, so the programs that Scud runs in a container are in a group of their own.
- With `--request`, the same command answers for the roots that were done and goes on with the others. This follows from [one operation for each request and environment](scud-txn-001.md#requests).

## Limits

- One root after the other. Nothing here saves time.
- It fetches no package lists. A root without them has a blocked plan that names the command.
- A host without pacman has no entry, because Scud knows nothing about its packages.
