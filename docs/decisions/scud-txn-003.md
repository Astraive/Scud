# SCUD-TXN-003 and SCUD-TXN-004: checkpoints and the way back

**Decision: before an update of an environment, Scud has Podman store the stopped root as an image, and a rollback builds the next generation from that image.** The old root is never changed back. It covers SCUD-TXN-003 and SCUD-TXN-004. The code is in `crates/scud-runtime/src/checkpoint.rs`, `crates/scud-runtime/src/environments.rs` and `crates/scud-cli/src/rollback.rs`. It was written by Claude; the review by a maintainer is still open. `tests/foreign-root/recovery.py` has the checks against a real Podman, and the [receipt](../../tests/receipts/scud-txn-003.md) what they showed.

## What a checkpoint is

`podman commit` stores the writable layer of the root. The layers of the image that the root was made from are shared and take no room again. Podman leaves out volumes and mounts, so `/home` and shared directories are never in it. Everything else is, also secrets in `/root`. The image belongs to the user, like the root itself.

The record of the environment has for each one an ID, the generation, the time, who asked for it, the complete inventory, the digest of the image and its size. The digest names the content, and a rollback only uses exactly that content with the mark of this environment. The name of the image proves nothing.

## The order of an update

1. The plan is approved, and the journal is locked.
2. Nobody else uses the root. Scud waits five seconds for another Scud that only has a short look.
3. Scud starts the root, looks at it in the way that a new root is looked at, and stops it again. The packages have to be those of the plan.
4. The record says that a checkpoint is being made. Only then Podman makes it.
5. `syncfs` writes everything to the disk. Podman does not promise that, and after a power cut its image could have empty files.
6. The record says that the checkpoint is complete.
7. The files are downloaded and checked, and everything is looked at once more. So downloaded packages are not in the image. Fedora is the exception, because its preview has downloaded them already.
8. The journal has the operation with the ID of the checkpoint. Then the package manager starts.

**Why not of a running root.** Podman can pause one, but not for every user, and it would store files that a program is just writing.

**Why only before an update.** It takes seconds and room, also for each small installation. `scud env checkpoint` is there for the rest, and the receipt of an installation says that there is none.

**If it cannot be made, nothing is updated**, unless the command says `--no-checkpoint`. That is stricter than before, when programs could run during an update.

**It is not part of the plan.** The preview shows it beside the plan, so the ID of the plan is about packages only.

## What an interruption leaves

| Scud ends | What is left | What happens |
| --- | --- | --- |
| Before step 4 | Nothing | |
| In step 4 or 5 | A record of an unfinished checkpoint, and perhaps an image | Nobody can go back to it. The next checkpoint, `scud reconcile`, `env create`, `env rebuild`, `env remove` or `rollback` removes both. Podman can go on after the kill of Scud, so Scud first asks for the state of the root, which Podman answers once it is done. |
| Between 6 and 8 | A complete checkpoint without an operation | The next update that is made removes it. |
| While a rollback builds | A generation that is `provisioning` | As with `env rebuild`: the current generation stays, and the next command removes the rest. |

In each case the environment is as usable as before, because its state does not change until step 8 is over.

## How many there are

An update that was made removes the older checkpoints that updates took. One that was refused, or stopped before any change, removes its own instead, so that the way back from the update before is not lost. If nobody knows yet how it ended, or the package manager began and changed no package, both stay until the next update that was made. A checkpoint of the user stays. One that a root was made from stays with that root, because the root is built on it, unless Podman has lost that root.

One that cannot be removed, such as when a container of the user holds it, does not keep the others. The update ends with the warning `cleanup-failed`, and the next one tries again.

## Going back

A rollback is a rebuild with another base. The new root is recorded first, built, looked at from outside and from inside, and takes the place of the old one in one step. It has the same `/home` volume, also if that is empty by now, and the same shared directories, and it is refused if one of those directories is something else now. The packages have to be exactly those of the record, with the reasons why they are installed, and the repositories have to be the ones that were approved for that root. The settings of today still have to permit the source.

- **From any state.** The old root does not have to work or to exist.
- **An open operation first.** After another root is in place, nobody can see any more how a change of the old one ended. So `scud reconcile` comes first, as long as the old root is there. If it is not, the rollback is allowed, and `scud reconcile` later closes the operation with exactly that reason. This also holds after `env rebuild` and `env remove`, which used to leave such an operation open for good.
- **Which operations are lost.** Those of the current root since the checkpoint. A root that was itself made from a checkpoint also has what was done before that one.
- **Requests and exports** are not changed. They are compared with the new root as after a rebuild.

A rollback is not in the journal. As with every other root, the generation in the environment's record has its request, its time and the checkpoint that it was made from.

## The host

Scud has no checkpoint of the host and does not act as if it had. The preview and the receipt say `native-host`, and `scud rollback` refuses such an operation with that reason. Whether the machine itself can go back is up to the system, such as Ferox, or to its administrator.

## The record

The registry of environments has format 2 since there are checkpoints. Scud reads format 1, writes format 2 with the next change, and keeps the old file as `registry.json.format-1`. An older Scud refuses format 2. With format 1 it would have dropped the checkpoints without a word and left images that belong to nobody. The journal keeps its format: `recovery` is a new field of a receipt, null in older records, and an older Scud refuses a record with a field that it does not know.

## Limits

- It is no backup. It is on the same disk and in the same Podman as the root.
- `podman image prune --all` deletes checkpoints that no root was made from. A rollback then says `checkpoint-missing`.
- What a program has converted in `/home` stays converted, and an older program may not be able to read it.
- Each update after a rollback adds a layer. Podman allows several hundred.
- The preview says how large the writable layer is. Podman needs the same room once more in `/var/tmp` while it stores it, and Scud checks for both as if they were on one disk, with 1 GiB to spare.
