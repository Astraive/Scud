# SCUD-TXN-002 and SCUD-TXN-005: failures and repair

**Decision: what became of an operation is read from the package manager's own records, and a repair is a new operation of the same package manager that does the interrupted work again.** Scud repairs nothing itself: it removes no lock, overwrites no file and edits no package database. It covers SCUD-TXN-002 and SCUD-TXN-005. The code is in `crates/scud-core/src/receipt.rs`, `crates/scud-cli/src/change.rs` and the `repair.rs` of each adapter. It was written by Claude; the review by a maintainer is still open. `tests/arch-root/faults.py`, `tests/foreign-root/repair.py` and `tests/proof/run_native.py` have the checks, and the [receipt](../../tests/receipts/scud-txn-002.md) what they showed.

## When something fails

| What fails | Answer | What is left |
| --- | --- | --- |
| The network, while package lists are fetched | `backend-unavailable` | The complete old lists |
| The network, while packages are downloaded | `backend-unavailable` with the names of the missing files, and in Fedora with what DNF says. It does not become an operation. | Every package as before, and an environment that is still `ready` |
| The network, after the download | Nothing: the change needs it no more. In Fedora the preview has downloaded the packages already. | |
| No room for the packages, before the package manager begins | `no-space-left` | Every package as before |
| No room for the packages, in the middle | `needs-repair` with the package manager's own message | What the receipt lists |
| No room for Podman's storage, in the middle | `operation-unresolved`. Podman cannot even say how the root is. | What `scud reconcile` finds once there is room |
| No room for Scud's record, before the change | `journal-unusable`. The package manager is not started. | Every package as before |
| No room for Scud's record, in the middle | `operation-unresolved` and `journal-unusable`. The package manager comes to its end. | An open operation, whose outcome `scud reconcile` finds later |
| The power, or Scud and the package manager together | An open operation | `scud reconcile` compares the packages with those of before |
| Files of a package's record in pacman's database | `package-database-damaged` with the names | Scud changes nothing on top of that. |

- **A cause is named only if the package manager named it.** Otherwise the outcome says that it is unknown why the change stopped.
- **`not-applied` needs a proof.** Every package is as before, and the package manager's own log shows no beginning. Once it has begun, an end that it did not write down is `needs-repair`, also if no package differs: a hook or a script can have done half of its work. That also counts if it gave up by itself, such as pacman after a hook that has `AbortOnFail`: the hooks before that one have done their work. In Ubuntu, Debian and Kali dpkg knows better than APT's log: it writes into its own log that it begins with a package before it runs any script. If that log has no such line since the start of the operation, nothing was done. If it has one and every package is complete and the same, dpkg has put a package back after a script that failed. The outcome is `needs-repair`, because that script may have done a part of its work.
- **Scud keeps pacman's output in a file**, whose room is reserved before pacman starts. On a full disk pacman would otherwise wait for ever for a question that Scud cannot read.

## `scud repair`

It is about every operation in one root that ended as `needs-repair` and that no later repair has finished. The preview and the receipt name them. An operation without an outcome has to go through `scud reconcile` first. Otherwise a repair is like every other change: a plan, an approval, checked files, a record, an outcome. It succeeds only if exactly the plan is found afterwards, and then the operations before it are finished. If it is interrupted itself, the next one names both.

| Root | How | Why this is enough |
| --- | --- | --- |
| Arch | `pacman -Su` with the names of all packages that the operations planned or changed | They are installed again, with every file, script and hook, and the rest of an update is made in the same transaction. So there is never a partial update. The lists are the ones that pacman has: the interrupted update brought them. A package that was installed before and is gone now is asked for too, because pacman deletes its old record before it writes the new one. It gets its old reason back. The same goes for the package that an interrupted installation was for, and for the one that takes the place of another: pacman removes all replaced packages first and installs the new ones later. |
| Ubuntu, Debian, Kali | `apt-get install --reinstall` with what is `half-installed` or damaged or has the flag `reinstreq`, and then `dpkg --configure --pending` for the rest | dpkg writes down how far it came with each package. While it replaces the files of one, and in the script before that, it sets `reinstreq`, and it configures no such package before its files were unpacked again. What it calls complete is compared with its checksums, because the images tell dpkg not to wait for the disk, and a power cut can leave an empty file in a complete package, or none at all. A missing file counts unless dpkg's own rules in that root (`path-exclude`) leave it out, as the images do with documentation. A package whose turn did not come stays as it is, unless another one needs it: these distributions allow that, and `scud update` makes the rest. |
| Fedora | One transaction of DNF that installs the changed packages again, goes on with an update, and takes away the older one of two versions | RPM does not write down which package it was working on, so all of them count. A package that is gone cannot be installed again without changing what was asked for, so its removal stays open. |

- **On Arch, a later transaction in pacman's log counts.** If it was about a package of the operation and was completed, that package needs nothing more, whoever started it. So somebody who has finished the work with pacman itself only needs `scud repair` to settle the operation. If the log does not go back to the operation any more, for example because it was rotated, every transaction after Scud's look at the outcome counts. Only lines of pacman's library count, and nothing that a script printed.
- **On Arch, what somebody has removed since stays away.** A package that was still installed when Scud looked at the outcome was not lost by the operation. That needs no log.
- **If several operations are open, the last one that was about a package decides** what is left of it.
- **No success without the work.** If pacman was stopped in the last hook of a removal, or RPM in its last script, there is nothing that could be installed again. Alone, the repair is blocked then. Beside other open operations it finishes those, and `leftOpen` in its plan and a remark name the one that stays open. What ends it: install the package again, with Scud or with the package manager itself, remove it once more, and ask for the repair. With a lost log on Arch, ask for it before the removal: that needs nothing but the package. In Fedora, Scud can only do that once DNF itself has ended another transaction in the root and `scud reconcile` has seen it. Such a transaction makes the environment ready, but it settles a removal only if DNF's history says that it removed the same package. Any other one did not run those scripts. If a script had failed, the message names it, because it would fail again. In Ubuntu, Debian and Kali dpkg's own record decides: if it calls every package complete, a repair settles the operation without a change.
- **APT refuses to work on top of dpkg's own notes** of an interrupted run. They are also left if dpkg stopped between two packages and each is complete. The environment stays `needs-repair` then, and the plan of the repair has no package, only the reason. `dpkg --set-selections` without any input puts them into dpkg's list and changes no package. For a preview, Scud does the same with a copy in memory.
- **A damaged package that is only unpacked** goes to dpkg directly. APT announces that it installs such a package again, does not download it, and stops with an internal error. Scud has APT download it, compares its digest once more, and has dpkg unpack it before APT goes on.
- **Never `--fix-broken`.** APT could then remove what it likes. Every package is named, and a repair that would need more than that shows it in its plan or is blocked.
- **The reasons stay.** APT calls every package wanted that it was asked for by name, and Scud gives the dependencies their mark back.

## What a repair does not do

| Obstacle | Answer |
| --- | --- |
| pacman's lock is there and no program has it | `plan-blocked` with `lock-left-behind`. The lock stays. An administrator removes it after a look. |
| Another program has the lock | `backend-busy` |
| A file that no package owns is in the way | `plan-blocked` with `conflict` and the file. If the package has to be downloaded first, only the approved repair can find that out. It then says `stale-plan`, and the new plan names the file. |
| A file cannot be downloaded | `backend-unavailable` with its name |
| No repository has the package any more | On Arch `plan-blocked` with `incomplete` and its name, until somebody has installed it from its own source, for example with `pacman -U`. Elsewhere the plan leaves it out or is refused by the package manager. |
| pacman was stopped in the last hook of a removal, or RPM in its last script, and the package is gone | `plan-blocked` with `incomplete`, and how to run the rest. If other operations are open, they are finished, and this one stays open. |
| A damaged package database | `package-database-damaged`. Bringing it back is up to an administrator. |

In an environment there are two other ways: [`scud rollback`](scud-txn-003.md) to the checkpoint of before an update, and `scud env rebuild`. A blocked repair of an environment names both, and `scud doctor` names them beside the repair.

## Limits

- pacman runs `post_upgrade` of a package that is installed again, not `post_install`. If a package was new, has a `post_install`, and pacman's log does not show that it went on after it, the plan of the repair names the script and how to run it. Scud does not do that by itself, because it means a removal. The script may have finished all the same: pacman does not write down its end.
- A repair in Fedora marks a package that the interrupted transaction had just installed as wanted by the user, because RPM had no reason for it yet.
- In Ubuntu, Debian and Kali, a repair does not install the package that an interrupted installation was for, if its turn had not come. The plan says so.
- The scripts and hooks of the removal of a package that another one replaces are not run again, because the old package cannot come back beside the new one. The plan says so.
- On Arch, a package that the operation lost, that somebody has installed and removed again since, and whose removal is not in pacman's log any more, is offered once more. The plan shows it.
- In Fedora, DNF's next transaction that ends counts as the end of one that was stopped, except for a removal whose package is gone.
- In Fedora, DNF calls a transaction ended although a script in it has failed. So a removal that somebody has repeated with DNF alone counts as finished then too. A removal with Scud whose script fails is open itself, and stays so until the script works or the environment is rebuilt or rolled back. Nothing else is blocked by that.
- In Ubuntu, Debian and Kali, a rule of dpkg with a set of characters, such as `[a-z]`, is not understood, and then no missing file counts as damage. No approved image has one.
- A removal that was stopped before the package was gone is not made by a repair: the package is installed again, so that it is whole. The plan says so on Arch.
- pacman's log has the end of a transaction before the last hooks. If somebody has finished the work with pacman itself and stopped it in those hooks, a repair does not notice that.
- Who asked for the package of an interrupted installation is recorded when the installation is repeated, not by the repair.
- A changed configuration file is not damage, and no repair touches it.
- pacman does not wait for the disk. After a power cut an unpacked file can be empty although its package counts as installed. A repair installs all packages of the operation again, but it cannot know about packages that another program has changed shortly before.
- **After a power failure during an update of the kernel, an Arch machine may not start.** A hook of mkinitcpio deletes the old kernel from `/boot` before the first package, and the last hook brings the new one. That is so with pacman alone too. Scud cannot run on a machine that does not start: it needs a rescue system first, with the old kernel or with `arch-chroot`. The repair then runs the hook that brings the kernel of the plan.
- Scud repairs neither the boot loader nor its configuration.
