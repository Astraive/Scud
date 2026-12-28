# SCUD-TXN-002 and SCUD-TXN-005: receipt for failures and repair

Decision: [failures and repair](../../docs/decisions/scud-txn-002.md) · Issues [#229](https://github.com/Astraive/Scud/issues/229), [#232](https://github.com/Astraive/Scud/issues/232) · **2026-12-26 UTC**

## Inputs

| Field | Value |
| --- | --- |
| Scud | Revision `41ac8bdfd5fec439fd6ad9adb6655e5b9813559c` |
| Arch root | [Failures and repair against pacman](https://github.com/Astraive/Scud/actions/runs/51876217890/job/160384662900): the pinned Arch root of [target.json](../arch-root/target.json) with its own pacman 7, as a **chroot** on GitHub's `ubuntu-24.04` machine. The packages that change are made by the test and signed by a key of the test. |
| Arch VM | [Power cut and repair in an Arch virtual machine](https://github.com/Astraive/Scud/actions/runs/51876217890/job/160384663137): a **KVM guest** with its own kernel and systemd, from the image and package snapshot of [target.json](../proof/target.json), updated to the snapshot of [update.json](../proof/update.json). Six of the seven packages are Arch's own, `linux` among them. |
| Runner | [Failures and repair on the runner](https://github.com/Astraive/Scud/actions/runs/51876217921/job/160384760585): **containers** in the runner's own Podman 4.9, Ubuntu 24.04 and Fedora 45 from the approved images, with the packages of their own archives |
| Roots in the VM | [Power cut and repair in an Arch VM](https://github.com/Astraive/Scud/actions/runs/51876217921/job/160384760561): the same two distributions with Podman 6.2.1 in a **KVM guest** |
| Reviewer | Self-check by the author, Claude. Independent review happens on the pull request. |

[faults.py](../arch-root/faults.py), [run_native.py](../proof/run_native.py) and [repair.py](../foreign-root/repair.py) run the real `scud` and the real package managers. What Scud says is compared with `pacman -Q`, `dpkg-query`, `apt-mark` and `rpm`, and with their own logs.

## SCUD-TXN-002: what really happened

| Criterion | Where | Observed |
| --- | --- | --- |
| 1. No room for the packages | Arch root | On a file system of 24 MB, pacman refused a package of 40 MB itself: `not-applied` with `not enough free disk space`, and pacman's log had no transaction. When the disk was filled while the packages changed, the outcome was `needs-repair` with `No space left on device`, and the receipt had the two packages that pacman had, and not the third one. A repair on the full disk was `not-applied`. With room it installed both again, and the cut file had all of its contents. |
| 1. No room in a root | Runner | Podman's storage of a second user was on a small disk, and was filled while Ubuntu and then Fedora updated. Podman could not write down its own state any more, so Scud could not look at the root: `operation-unresolved`, with Podman's `database or disk is full` on the terminal. With room, `scud reconcile` found `needs-repair`: one changed package in Ubuntu, and in Fedora five that were there in two versions, as dpkg and RPM have them. The cause is `unknown` there, because the words of dpkg and RPM were lost with the look. One repair made each environment `ready`, and the host had the same packages. |
| 1. No room for the record | Arch root and runner | Before the change: `journal-unusable`. The log of pacman, and in Ubuntu the one of APT, had no new line, and no package changed. During the change: `operation-unresolved` with `journal-unusable`, and no outcome was claimed. Another change did not start. With room, `scud reconcile` found that the 20 packages in Ubuntu were complete, which is `succeeded`. On Arch it was `needs-repair`, because nobody saw pacman's last hook end. |
| 2. The network goes away | Arch root and runner | While lists were fetched: `backend-unavailable`, and every file of the old lists had the same digest. While packages were downloaded: `backend-unavailable` with the names of the files. No transaction, no operation, the same packages, and the environment stayed `ready`. After the last file: the same approved plan ended as `succeeded`. In the roots their network device was taken down, and on Arch the test's own mirror stopped answering, once in the middle of a file. |
| 3. Power cut in a native update | Arch VM | The disk was synchronized while pacman waited in the script of the fourth of seven packages, and then QEMU was killed. After the start the operation was there without an outcome, `scud repair` was refused with `operation-unresolved`, and `scud reconcile` with `backend-busy` because of the lock. After the test had removed the lock, the outcome was `needs-repair` with exactly the four packages that `pacman -Q` had changed. |
| 3. Power cut in a root | Roots in the VM | QEMU was killed while dpkg and then RPM worked, without synchronizing anything. The operation was there without an outcome, and `scud install` was refused. `scud reconcile` answered `needs-repair`, for Ubuntu with exactly the differences that dpkg and `apt-mark` had, and for Fedora with the five packages that RPM had in two versions. `pacman -Q` of the guest was the same as before. |

## SCUD-TXN-005: the way on

| Criterion | Where | Observed |
| --- | --- | --- |
| 1. Killed between two packages, in a script, and in the last hook | Arch root | Each time one approved repair ended as `succeeded` and named the operation. `pacman -Qu` was empty and `pacman -Qk` missed no file of these packages. The interrupted script ran once more, and the interrupted hook ran to its end. The log had one run of pacman for the repair. |
| Positive scenario | Arch VM | After the power cut above, the plan of the repair had the seven packages of the first plan: four to install again and three to update, `linux` among them. It was `succeeded` with the versions of the first plan. `pacman -Qu`, `pacman -Qk` and `pacman -Qkk` had nothing to report. After a restart the guest ran the planned kernel 7.3.9-arch1-1, and `scud update` and `scud repair` were `unchanged`. |
| 2. Ubuntu | Runner, and the VM after a power cut | The root was killed while dpkg installed `build-essential` with 118 others. One repair configured what was left, `dpkg --audit` was empty, `apt-get check` passed, the environment was `ready`, no package was removed, and each had its reason. The host had the same packages. |
| 2. Fedora | Runner, and the VM after a power cut | The root was killed when RPM had five packages in two versions. The plan of one repair showed the older ones as removals and the rest of the 84 packages. After it, `dnf5 check` passed, no package was there twice, `rpm --verify` found no changed file in 83 packages, and `scud update` had nothing left to do. |
| 3. The lock was left behind | Arch root | `plan-blocked` with `lock-left-behind`, for a new plan and for one that was approved before. The lock was the same file with the same time, and pacman's database had the same digest. While a real pacman had the lock, the answer was `backend-busy`. |
| 3. A file that no package owns | Arch root | `plan-blocked` with `conflict` and the path. When the package was not downloaded yet, the preview could not know it: the approved repair downloaded it, ended as `stale-plan` with the path, and did not start pacman. The file had its contents. |
| 3. A file that is missing | Arch root and runner | `backend-unavailable` with its name, for Ubuntu without a network. No package changed. |
| 4. Repeating and interrupting | All | Each repair was followed by a second one, which was `unchanged`. On Arch, in Ubuntu and in Fedora a repair was itself interrupted or failed: `needs-repair`, and the next one named both operations and finished them. |

## Later runs, 2026-12-27

The review of the pull request found repairs that ended without a complete system, and a failure that was called "did not begin". These runs have the corrections.

| Statement | Where | Observed |
| --- | --- | --- |
| pacman loses a package during an update | [Arch root](https://github.com/Astraive/Scud/actions/runs/52097298351/job/161089830958) at `99b9603b`. `strace` refused the directory of the new record of `scud-lib` with `ENOSPC`. | The old record was deleted by then, so the package was not installed any more: `needs-repair` with `found nothing`. The plan of the repair had it as an installation, and it was there afterwards with the version of the update and still as a dependency. |
| pacman was killed in the last hook of a removal | The same job | The repair was `plan-blocked` with `incomplete`, and the operation stayed open. After the test had installed and removed the package with pacman itself, the hook had run to its end, and the repair was `unchanged` and settled the operation. |
| pacman was killed in a hook before its first package | The same job | `needs-repair` without a changed package. The repair installed the package that was asked for. |
| pacman gives up by itself | The same job | One hook did its work, and the next one failed with `AbortOnFail`. No transaction was started and no package changed, and the outcome was `needs-repair` and not `not-applied`. Without that hook the repair succeeded. |
| dpkg gives up by itself | [Runner](https://github.com/Astraive/Scud/actions/runs/52089513543/job/161064729939) at `fda41717`, Ubuntu 24.04 | The script before the removal of `nano` made a file and failed. dpkg called every package complete. The outcome was `needs-repair`, with dpkg's own message. The repair found nothing left and settled the operation. |

The review of the pull request with all of this stage found three more moments that a repair did not finish. These runs, at `20aaa786`, have the corrections.

| Statement | Where | Observed |
| --- | --- | --- |
| Wherever pacman is stopped | [Arch root](https://github.com/Astraive/Scud/actions/runs/52115358506/job/161147575734) | pacman was stopped at 19 moments: in a hook before the first package, in the scripts of each package, and in a hook after the last one, during an update in which one package replaces another, an installation with a dependency, and a removal. Each was tried alone and beside a removal of another package that was stopped in its last hook, 38 times in all. After each approved repair pacman had exactly the planned packages with their reasons, `pacman -Qu` was empty and `pacman -Qk` missed no file. |
| A package that takes the place of another | The same job | pacman removed the old package first and was stopped in the script of a third one. The new one was in the plan of the repair, and it was there afterwards as explicit, like the old one. |
| A removal that was stopped in its last hook, beside another operation | The same job | The repair finished the other operation, and `leftOpen` in its plan named the removal. The next repair was `plan-blocked`. After pacman had installed the package again, a repair settled the operation, in 9 of the runs after pacman's log had been deleted, and then the package was removed. |
| dpkg was stopped while it put new files in their places | [Runner](https://github.com/Astraive/Scud/actions/runs/52115358515/job/161147686684), Ubuntu 24.04 | `make` had the state `install reinstreq unpacked`, which the test wrote into dpkg's list. The plan installed it again and did not only configure it, and dpkg finished it. Then nine packages had nine states of dpkg, five without the flag `reinstreq` and four with it, beside a removal that was stopped in a script. One repair installed six of them again and configured the rest, `dpkg --audit` was empty, and each package had its reason. When the root was stopped during `cmake`, `libicu74` was not completely unpacked by chance, and the repair installed it again. |

The review of the [gate](https://github.com/Astraive/Scud/issues/235) found a removal in Fedora that could be closed too early, and a test that knew only one end of a power cut. These runs, at `a959fba9503dd308d1ab5732fa09bd84879985b2`, have the corrections.

| Statement | Where | Observed |
| --- | --- | --- |
| RPM was stopped in the last script of a removal | [Runner](https://github.com/Astraive/Scud/actions/runs/52166550049/job/161311501148), Fedora 45 | `ldconfig` waited in the root when `nano` was gone, and the root was stopped. The outcome was `needs-repair` with one change, and the repair was `plan-blocked` with `incomplete` and the way on. After DNF alone had installed `bash` again, the environment was `ready`, and the repair was blocked as before. Then `nano` was installed again, one repair settled the operation, and after a second removal nothing was open. The host had the same packages. |
| Power cut in a root | [Roots in the VM](https://github.com/Astraive/Scud/actions/runs/52166550049/job/161311501136) | Ubuntu had one incomplete package and two differences, and Fedora five differences. One repair finished each, with nothing left for `dpkg --audit`, `apt-get check`, `dnf5 check` and `rpm --verify`. |
| Power cut in a native update | [Arch VM](https://github.com/Astraive/Scud/actions/runs/52166549904/job/161311500503) | As in the table above. After the restart the guest ran the kernel of the plan, 7.3.9-arch1-1. |

A power cut in Ubuntu can also leave every package complete, some new and some old. That happened once, in [this job](https://github.com/Astraive/Scud/actions/runs/52125186566/job/161178986405), and the test stopped there although Scud's answers were right. The test accepts that end now: the repair is `unchanged` and settles the operation, and `scud update` makes the rest. **No run has come to that end since,** so this branch of the test has not been seen in a power cut. The same steps, without a power cut, are in every run on the runner, after dpkg was stopped in a script.

## The limits that are gone

Observed on 2026-12-28 at `2356c5e3`, unless a row says otherwise. Containers ran on GitHub's runner with Podman 4.9.3, the virtual machine with KVM.

| Case | Run | Observed |
| --- | --- | --- |
| A file of a complete package is gone, in Ubuntu | [Runner](https://github.com/Astraive/Scud/actions/runs/52303350703/job/161755458094) | `/usr/bin/nano` and `/etc/nanorc` were deleted after a removal had been stopped. `dpkg --verify` named both, and also the documentation that the image leaves out. The plan had `nano` alone, to install again. After it the program ran, and the deleted configuration file stayed away. In the same state with the program there, the plan only configured the package. After the stopped installation of `build-essential`, no complete package was in the plan. |
| A removal in Fedora beside another operation | [Runner](https://github.com/Astraive/Scud/actions/runs/52303350703/job/161755458094) | `leftOpen` in the plan had the removal, `repairs` had the installation of `cmake`, and the receipt too. `cmake` was there afterwards and `nano` was not. The removal was still open. |
| Somebody finishes that removal with DNF alone | [Runner](https://github.com/Astraive/Scud/actions/runs/52303350703/job/161755458094) | DNF's history had `nano-0:9.2-1.fc45.x86_64` with the action `Remove` and the status `Ok`. The next `scud repair` had nothing to do and settled the removal. |
| Power cut in the middle of an update, Debian 13 and Kali 2026.4 | [Arch VM](https://github.com/Astraive/Scud/actions/runs/52303350703/job/161755458418) | The operation had no outcome after the start, and nothing else could be planned. `scud reconcile` found the one difference that dpkg has too. One repair ended as planned, and the packages of the host were the same. Ubuntu and Fedora as before. |
| Debian and Kali: the root stops while dpkg works | [Runner](https://github.com/Astraive/Scud/actions/runs/52338854297/job/161876824448) at `ad1b518d` | `needs-repair` with the 9 incomplete packages of Debian and the 7 of Kali that dpkg itself had. `scud doctor` named it. One repair finished each, and no complete package was in its plan. The missing program and configuration file of `nano` ended as in Ubuntu. |
| One `scud update --all` of Debian and Kali, with an approval for Debian only | [Runner](https://github.com/Astraive/Scud/actions/runs/52338854297/job/161876824448) at `ad1b518d` | Debian `success`, Kali `rejected`, the whole `partial`, and both package managers agreed. The second command left Debian `unchanged` and updated Kali. |
| dpkg alone is killed in Ubuntu, while Scud listens | [Runner](https://github.com/Astraive/Scud/actions/runs/52338854297/job/161876824448) at `ad1b518d` | `partial` with `needs-repair` and the two packages that dpkg had left, `libc6` with `reinstreq`. One repair finished both, and the installation of `gdb` succeeded after it. |

**What the last run found:** two plans of the same request for `emacs-nw` in Fedora had the same 63 packages in another order, because DNF had listed them so. An approval of the first one was `stale-plan`. That job failed because of it, after the rows above. Scud now sorts them: `the_order_of_dnf_makes_no_other_plan` in [solve.rs](../../adapters/dnf/src/solve.rs).

## Fixtures

With a stand-in for the package managers, but Scud's real records:

| Statement | Test |
| --- | --- |
| An operation is `not-applied` only if the package manager's log has no beginning, also if somebody looks later | `a_beginning_without_an_end_is_not_called_untouched` |
| A repair asks for what is gone, gives it its old reason, is blocked if no repository has it or if only a removal is left, and believes a later complete transaction in pacman's log | `a_repair_asks_for_what_is_gone_and_never_counts_a_removal_as_finished` in [replies.rs](../../adapters/pacman/tests/replies.rs) |
| After each moment at which pacman can stop, alone and with a second open operation, the repair asks for exactly what is left. The same if somebody has removed a package since, if pacman's log is gone, begins later or has lines of a script that look like its own, and if no repository has the new package any more | `a_repair_leaves_nothing_out_wherever_pacman_stopped` in [repair/mod.rs](../../adapters/pacman/tests/repair/mod.rs), with 35 rows |
| An operation that a repair leaves open is in its plan and part of what is approved, and the next repair is about it | `an_operation_that_a_repair_does_not_finish_stays_open` in [repair/mod.rs](../../crates/scud-cli/tests/repair/mod.rs) |
| A removal in Fedora whose package was gone at the look stays open until the package is back, whatever DNF has ended since, unless that has removed the same package once more. If a script failed, the answer names it (`a_removal_names_the_script_that_failed`). A repair of other operations names it in `leftOpen`, and the plan names the scripts of a replaced package that do not run again. | `a_removal_stays_open_until_its_package_is_back`, `a_repair_finishes_the_others_and_names_what_stays_open`, `the_plan_says_which_scripts_of_an_update_do_not_run_again` in [repair.rs](../../adapters/dnf/src/repair.rs) |
| On Arch, a repair asks for no successor of a package that was still there at the look and that somebody has removed since | A row of `a_repair_leaves_nothing_out_wherever_pacman_stopped` |
| A missing file is damage unless the last of dpkg's rules that fits leaves it out | `a_missing_file_is_damage_unless_dpkg_left_it_out` in [repair.rs](../../adapters/apt/src/repair.rs) |
| A `post_install` counts as finished once pacman's own log goes on after it | `a_script_of_a_new_package_has_finished_if_pacman_went_on` in [repair.rs](../../adapters/pacman/src/repair.rs) |
| What dpkg refuses to configure is unpacked again | `dpkg_gets_what_apt_would_only_configure` in [repair.rs](../../adapters/apt/src/repair.rs) |
| dpkg has begun once its own log names a package since the start of the operation | `dpkg_has_begun_once_it_names_a_package` in [change.rs](../../adapters/apt/src/change.rs) |
| A repair names its operations, needs an approval, and leaves the records of the others as they are | [repair/mod.rs](../../crates/scud-cli/tests/repair/mod.rs) |
| `scud doctor` names `scud repair`, and the finding goes away with it | `a_root_that_needs_repair_is_finished_with_its_own_package_manager`, `a_change_of_the_host_stays_open_until_it_is_repaired`. With real packages in `every_root.py`. |

## What the runs found

- **A failure that is looked at later could be called `not-applied`.** pacman was killed and left its lock, so Scud could not read the packages at once. `scud reconcile` then believed the report of the failure and did not ask pacman's log. [This job](https://github.com/Astraive/Scud/actions/runs/51851040815/job/160303733288) failed because of it. It is corrected.
- **APT cannot install a package again that is only unpacked.** It announces that it does, downloads nothing and stops with `Internal Error, No file name for`. [This job](https://github.com/Astraive/Scud/actions/runs/51851040815/job/160303733384) failed because of it. dpkg now gets such a file from Scud, after its digest was compared.
- **A root could be called complete while APT refused to work in it.** dpkg had stopped between two packages, so each was complete, and only its last notes were not in its list. [This job](https://github.com/Astraive/Scud/actions/runs/51872892838/job/160374136606) failed because of it. Such an environment now stays `needs-repair`, and the test makes this state in every run.
- **dpkg refused to configure a package that a repair wanted to configure.** The root was stopped while dpkg replaced the files of `libicu74`, and Scud did not read the flag `reinstreq`. [This job](https://github.com/Astraive/Scud/actions/runs/52104537359/job/161113071997) failed because of it, by chance of the moment. It is corrected, and the test makes this state in every run.
- **After the power cut in the update of the kernel, the VM did not start by itself.** [GRUB said](https://github.com/Astraive/Scud/actions/runs/51854474613/job/160314753726) `file /boot/vmlinuz-linux not found`. A hook of mkinitcpio deletes the kernel before the first package, whoever starts pacman. So the test gives the guest the old kernel from outside for this one start, as a rescue system would. The start after the repair is the guest's own.

## Cleanup

The Arch root was a copy that was discarded, and the sealed one had the same digest at the end. The users, roots and small disks of the runner were thrown away with it. The changes of the VMs were in overlays that were deleted, and their image was the same afterwards.

## Not run

- **A real loss of power on a physical machine.** Killing QEMU loses what the guest has not written yet, but its disk is a file on a machine that goes on. In the native case the disk was synchronized first, so that every run has the same moment. What pacman had not written then is only in `faults.py`, as an empty record of a package.
- **A guest that is repaired from a rescue medium with `arch-chroot`.** The repairs in the Arch root ran in a chroot, but not after a power cut.
- **dpkg or RPM out of room inside a root.** The disk was that of Podman's storage, and both times Podman stopped first. So nobody saw what dpkg itself says then, and the branch of the test for that never ran. On Arch pacman itself ran out of room.
- **aarch64.**
