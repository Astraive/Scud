# SCUD-QA-M5: records, recovery and their boundaries

**Recommendation: No-go for now.** At `c442c661`, two rows of the table were not met, so criterion 2 was not, and criterion 3 was not met either. No run lost data of the user. One job of this commit's files failed by chance, see finding C. **[Since then](#after-the-review)** the two rows and the findings A to C were corrected in [#244](https://github.com/Astraive/Scud/pull/244), which was merged on 28 December. All jobs passed again on `main` at `33924f9d`, in one run of each workflow: [Arch root](https://github.com/Astraive/Scud/actions/runs/52298704728) and [Foreign roots](https://github.com/Astraive/Scud/actions/runs/52298704729). What [#248](https://github.com/Astraive/Scud/pull/248) added was merged on the same day, see [below](#debian-kali-and-fewer-limits). Criterion 3 is still not met: the limits that stay have no issues, and [one of them](#limits-without-an-issue) can call an unfinished change a success. This is a review by an independent AI agent, not by a person, and not a decision of the owner. The gate also needs M1 to M4 first. M0 was [decided as passed](scud-qa-m0.md) on 28 December 2026. This gate and M1 to M4 are not decided yet.

| Field | Value |
| --- | --- |
| Reviewer | Claude, run as a separate agent. It wrote none of the code, tests or receipts that it reviewed. |
| Date | 27 December 2026 |
| Revision | `c442c6619a14845870f02e27bbc191d114f3d838` on `main`. All jobs below ran on it and passed. |
| Gate | [#235](https://github.com/Astraive/Scud/issues/235), milestone M5 |

## Targets

| Short | Job | Target |
| --- | --- | --- |
| CHROOT | [Scud against pacman](https://github.com/Astraive/Scud/actions/runs/52125357243/job/161185408103) | The Arch root of [target.json](../../tests/arch-root/target.json) |
| FAULTS | [Failures and repair against pacman](https://github.com/Astraive/Scud/actions/runs/52125357243/job/161185408676) | The same root |
| VM | [Scud in an Arch virtual machine](https://github.com/Astraive/Scud/actions/runs/52125357243/job/161185408312) | Arch KVM guest |
| VM-CUT | [Power cut and repair in an Arch virtual machine](https://github.com/Astraive/Scud/actions/runs/52125357243/job/161185407800) | Arch KVM guest |
| ROOTS | [Podman 4.9 on the runner](https://github.com/Astraive/Scud/actions/runs/52125357305/job/161204722651), [Debian, Fedora and Kali on the runner](https://github.com/Astraive/Scud/actions/runs/52125357305/job/161204722507), [Podman 6.2 in an Arch VM](https://github.com/Astraive/Scud/actions/runs/52125357305/job/161204722667) | Containers on the runner, and in the VM |
| BACK, BACK-VM | [Recovery on the runner](https://github.com/Astraive/Scud/actions/runs/52125357305/job/161204722690), [Recovery in an Arch VM](https://github.com/Astraive/Scud/actions/runs/52125357305/job/161204722633) | Containers on the runner, and in the VM |
| REPAIR, REPAIR-VM | [Failures and repair on the runner](https://github.com/Astraive/Scud/actions/runs/52125357305/job/161204722536), [Power cut and repair in an Arch VM](https://github.com/Astraive/Scud/actions/runs/52125357305/job/161204722705) | Containers on the runner, and in the VM |
| ALL, ALL-VM | [Every root on the runner](https://github.com/Astraive/Scud/actions/runs/52125357305/job/161204722775), [Every root in an Arch VM](https://github.com/Astraive/Scud/actions/runs/52125357305/job/161204722784) | Containers on the runner, and in the VM with the host's pacman |

Every power cut is a killed QEMU process.

## Results by row and target

| Required outcome | Arch host | Ubuntu 24.04 | Fedora 45 | Debian 13, Kali 2026.4 |
| --- | --- | --- | --- | --- |
| Durable receipt, read again after a power cut | **Pass**: VM, VM-CUT | **Pass**: BACK-VM, REPAIR-VM | **Pass**: REPAIR-VM | Not run at `c442c661`. **Pass** at `9a5804c0`: [CUT-VM](#debian-kali-and-fewer-limits) |
| Scud, the package manager and the root killed | **Pass**: CHROOT, FAULTS, VM-CUT | **Pass**, limit 1: ROOTS, REPAIR, BACK-VM | **Pass**, limit 1: ROOTS, REPAIR, REPAIR-VM | Not run at `c442c661`. **Pass** at `9a5804c0`, limit 1: [OTHERS](#debian-kali-and-fewer-limits) |
| Full disk and lost network | **Pass**: FAULTS | **Pass**, limit 2: REPAIR | **Pass**, limits 2 and 3: REPAIR | Not run |
| Power cut in the middle of an update | **Pass**: VM-CUT | **Pass**: BACK-VM, REPAIR-VM | **Pass**: REPAIR-VM | Not run at `c442c661`. **Pass** at `9a5804c0`: [CUT-VM](#debian-kali-and-fewer-limits) |
| Repair to a complete root | **Pass**: FAULTS, VM-CUT | **Pass**: REPAIR, REPAIR-VM | **Pass**: REPAIR, REPAIR-VM | Not run at `c442c661`. **Pass** at `9a5804c0`: [OTHERS and CUT-VM](#debian-kali-and-fewer-limits) |
| Checkpoint without `/home` and shared directories, and rollback | Not supported. **Pass** for the refusal with its reason: BACK-VM | **Pass**: BACK, BACK-VM | **Pass**: BACK | **Pass**: BACK |
| `scud update --all`: one succeeds, one fails, one cannot start | **Not run** as asked at `c442c661`. **Pass** at `a959fba9`: [ALL-VM again](#after-the-review) | **Not run** as asked at `c442c661`, pass in ALL. **Pass** at `a959fba9`: [ALL-VM again](#after-the-review) | **Not run** as asked at `c442c661`, pass in ALL. **Pass** at `a959fba9`: [ALL-VM again](#after-the-review) | **Not run** as asked. At `9a5804c0` one succeeded and the other was not approved: [OTHERS](#debian-kali-and-fewer-limits) |
| Diagnosis, and a report without the markers | Diagnosis **Pass**: ALL-VM. Report **Not run** at `c442c661`, **Pass** at `a959fba9`: [ALL-VM again](#after-the-review) and a fixture | **Pass**: ALL, [fixture](../../crates/scud-cli/tests/roots/inspect.rs) | Diagnosis **Pass**: ALL. Report with markers **Not run** at `c442c661`, **Pass** at `a959fba9`: [ALL-VM again](#after-the-review) | Diagnosis **Pass** at `9a5804c0`: [OTHERS](#debian-kali-and-fewer-limits). Report **Not run** |

1. dpkg and RPM were killed together with the whole root, and Scud was killed alone. At `c442c661` the package manager alone, with Scud still listening, was only killed on Arch. At `9a5804c0` also dpkg in Ubuntu and DNF in Fedora. In Debian and Kali only the whole root was stopped.
2. The disk of Podman's storage was filled, and Podman stopped first. So nobody saw what dpkg or RPM says without room.
3. At `c442c661` a full disk under Scud's records was only tried on Arch and with Ubuntu, at `9a5804c0` also with Fedora.

## What was observed

- **Records.** After the power cuts the operation was there with its plan and without an outcome, nothing else could start, and `scud reconcile` found the packages that the package manager itself had changed.
- **Failures.** On Arch, a disk that filled up during the change gave `needs-repair` with the two packages that pacman had changed. With the disk of the records full, no package manager was started. A network that went away during a download changed nothing.
- **Repair on Arch.** pacman was stopped at 19 moments, alone and beside an unfinished removal. Each time one approved repair left `pacman -Qu` empty and no file missing. In VM-CUT the kernel of the plan ran after the restart.
- **Repair in roots.** After one approved repair `dpkg --audit` and `apt-get check`, or `dnf5 check` and `rpm --verify`, found nothing. The host had the same packages.
- **Way back.** After an update and a rollback the package manager of all four roots listed exactly the packages of before. `/home` and the shared directory had also what was newer. A kill during the checkpoint or the rollback left the environment as it was.
- **Every root.** In ALL, Fedora succeeded, one Ubuntu failed in the middle, a second one could not start, and the whole was `partial`. In ALL-VM two roots succeeded and the host needed root.

## Results by criterion

| Criterion | Result |
| --- | --- |
| 1. A result for each cell, from runs of one commit, with each inventory before and after | Met by this page and the jobs above. The [receipts](../../tests/receipts/scud-txn-002.md) of the author name older commits. |
| 2. Every mandatory row passes | **Not met** at `c442c661`: the rows about `scud update --all` and about the report. Met at `a959fba9`, and on `main` at `33924f9d`. |
| 3. No finding that can lose data or call an unfinished change a success, and an issue or a deferral for each other limit | **Not met.** Finding A was corrected in #244. The [limits below](#limits-without-an-issue) have neither an issue nor a deferral, and the first one can call an unfinished change a success. |
| 4. Open for missing evidence, with the smallest retest | Met by this page |

## Findings

**A. In Fedora, a removal could be settled although its last script did not finish.** Corrected in #244. DNF knows that its last transaction has an end, and not which scripts of an earlier one ran. If RPM was stopped after the package was gone, `scud repair` was blocked at first, which was right. Once any other transaction of DNF had ended, for example by hand, `request()` in [repair.rs](../../adapters/dnf/src/repair.rs) found nothing left and closed the operation. The same script was lost if an update replaced a package, and the plan of the repair did not say so. On Arch, Scud kept such an operation open and said why. It was found by reading the code, not by a run.

**B. The report about an operation of the host had no test.** Corrected in #244. This reviewer ran `scud inspect` once with a fixture of a native operation that had markers in its request, messages, paths and problems, and the report showed none. That probe was not in the repository, so it was no evidence for the row.

**C. The power cut with Ubuntu does not always end the same way, and the test knew only one of the ends.** Corrected in #244. The same job [failed](https://github.com/Astraive/Scud/actions/runs/52125186566/job/161178986405) on `cbd9a235`, a commit with exactly the same files. There, the cut left every package of the root complete, where two had changed and three still had the old version. Scud said `needs-repair` with exactly these differences. `scud repair` compared the files, found nothing to finish and answered `unchanged`, as [documented](scud-txn-002.md#scud-repair), and `scud update` would have gone on. The test expected a plan at that point and stopped, before the part about Fedora. So this was a gap in the test and no wrong answer of Scud. The rows above rest on the job in the first table, which passed.

## After the review

[#244](https://github.com/Astraive/Scud/pull/244) was made for what this page found, and was merged on 28 December. All jobs of the first table passed at its commit `a959fba9503dd308d1ab5732fa09bd84879985b2`, in the runs [Arch root](https://github.com/Astraive/Scud/actions/runs/52166549904) and [Foreign roots](https://github.com/Astraive/Scud/actions/runs/52166550049). The code after that commit is the same. This section was written by the agent that finished #244. The reviewer of #242, another agent, compared it with the logs of the jobs and confirmed it.

| Was missing | Job at `a959fba9` | Observed | Now |
| --- | --- | --- | --- |
| Three ends beside the host | [Every root in an Arch VM](https://github.com/Astraive/Scud/actions/runs/52166550049/job/161311501090) | One `scud update --all` of a user: Fedora `success`, Ubuntu `partial` with `needs-repair`, the host `unauthorized` because it needs root. The whole was `partial` with exit code 6. dpkg and RPM listed exactly the changes of their entries, and pacman's packages were the same. One repair and one update finished Ubuntu. | Met |
| A report about the host and Fedora | The same job, and a fixture of the host in [Rust workspace](https://github.com/Astraive/Scud/actions/runs/52166549896/job/161311500341) | The marker was in both complete records and in neither report, as text and as JSON | Met |
| Finding A | [Failures and repair on the runner](https://github.com/Astraive/Scud/actions/runs/52166550049/job/161311501148) | RPM was stopped in the last script of a removal in Fedora. Another transaction of DNF ended, and the removal stayed open. It was settled after the package had been installed again. The plan names scripts of a replaced package that do not run again. That is a fixture. | Corrected |
| Finding B | As for the report | The fixture is in the repository | Corrected |
| Finding C | [Power cut and repair in an Arch VM](https://github.com/Astraive/Scud/actions/runs/52166550049/job/161311501136) | The test accepts both ends. This run had the usual one, with one incomplete package. **The other one has not come up again in a power cut**, only its steps in the job for finding A. | Corrected, with that limit |
| An issue or a deferral for each limit | None | Nothing is filed | **Not met** |

### Debian, Kali and fewer limits

[#248](https://github.com/Astraive/Scud/pull/248) was made for the cells and limits that were left, and was merged on 28 December as `cab5884d`, with the same files as its last commit `9a5804c0`. All jobs of both workflows passed at that commit: [Arch root](https://github.com/Astraive/Scud/actions/runs/52359283967) and [Foreign roots](https://github.com/Astraive/Scud/actions/runs/52359283943). This section was written by the agent that finished #248, and not by the reviewer of this page. The reviewer of #248, another agent, found no blocker.

| Short | Job at `9a5804c0` | Observed |
| --- | --- | --- |
| OTHERS | [Repair of Debian and Kali and more failures on the runner](https://github.com/Astraive/Scud/actions/runs/52359283943/job/161946755264) | Both roots were stopped while dpkg worked. Each was `needs-repair` with exactly the packages that dpkg itself called incomplete, `scud doctor` named it, and one repair finished it. One `scud update --all` with an approval for Debian only: Debian `success`, Kali `rejected`, the whole `partial`. dpkg alone was killed in Ubuntu and DNF alone in Fedora, and one repair finished each. With the disk of Scud's records full, nothing was started in Fedora. |
| CUT-VM | [Power cut and repair in an Arch VM](https://github.com/Astraive/Scud/actions/runs/52359283943/job/161946755057) | The power cut in the middle of an update, now with Debian and Kali too. After the restart the operation was there without an outcome, and nothing else could start. One repair ended as planned. |
| REPAIR | [Failures and repair on the runner](https://github.com/Astraive/Scud/actions/runs/52359283943/job/161946755080) | A missing file of a complete package was found in Ubuntu, and what the image leaves out was not. A removal in Fedora that DNF alone had repeated and finished was settled. |

The [receipt](../../tests/receipts/scud-txn-002.md#the-limits-that-are-gone) has the details. `scud repair` on Arch now names a `post_install` that may not have run, and `scud inspect --messages` recognizes most addresses without `://`.

## Limits without an issue

- **On Arch, a repair does not notice that somebody finished the work with pacman itself and stopped it in the last hooks.** pacman writes the end of a transaction into its log before those hooks, and of a hook only the start. `scud repair` then has nothing to do and settles the operation, although a hook did not finish. So an unfinished change can count as a success, which criterion 3 rules out. It was found by reading the code, not by a run. Whoever decides this gate has to answer it, by a correction or with reasons.

- After a power cut during a kernel update, an Arch machine may not start until somebody helps it from a rescue system. pacman alone has the same gap.
- A repair with pacman runs `post_upgrade` of a package and not `post_install`. Its plan names such a script and how to run it.
- DNF calls a transaction ended although a script in it has failed. So a removal in Fedora that somebody has repeated with DNF alone counts as finished then too.
- A checkpoint is on the same disk and in the same Podman, so it is no backup. The host has none.
- In Ubuntu, Debian and Kali, a rule of dpkg with a set of characters, such as `[a-z]`, is not understood, and then a repair notices no missing file. No approved image has one.
- `scud inspect --messages` shows an address with a single name as its host, such as `me:password@mirror/repo`. [#249](https://github.com/Astraive/Scud/pull/249) was made to hide that password.
- Not run: a real loss of power, a physical computer, aarch64, a full disk or a lost network with Debian and Kali, dpkg or RPM without room, and a `scud update --all` with Debian and Kali in which one fails in the middle.
- The [limits of the repair](scud-txn-002.md#limits) have more, which its plan names or which do not depend on Scud.
- The author of the code and this reviewer are both AI agents of the same kind. They can share a blind spot.

## Smallest retests

The first four were made for #244, see above. They passed once more on `main` at `33924f9d`, after its merge: [every root in an Arch VM](https://github.com/Astraive/Scud/actions/runs/52298704729/job/161739886067), [failures and repair on the runner](https://github.com/Astraive/Scud/actions/runs/52298704729/job/161739886274), [power cut and repair in an Arch VM](https://github.com/Astraive/Scud/actions/runs/52298704729/job/161739886139). In that power cut Ubuntu had the usual end again.

| Missing | Retest |
| --- | --- |
| Three ends beside the host | In `check_with_host()` of [every_root.py](../../tests/foreign-root/every_root.py), break `ldconfig` in the Ubuntu root as `check_ends()` does before `scud update --all` as a user: Fedora succeeds, Ubuntu fails, the host cannot start. Then run ALL-VM. |
| A report about the host and Fedora | The same job: `sudo scud inspect` of the host's operation with a marker in `--request`, and `scud inspect` of Fedora's in an environment whose name is a marker. One fixture for a native operation. |
| Finding A | Keep a removal open in Fedora until its package is back or somebody settles it, as on Arch, and name scripts that do not run again in the plan. One test in REPAIR with a scriptlet that is stopped after the package is gone. |
| Finding C | In `after_power_cut()` of [repair.py](../../tests/foreign-root/repair.py), accept a root without an incomplete package: `scud repair` is `unchanged` and settles the operation, and `scud update` makes the rest. Then REPAIR-VM. |
| Limits | One issue or one recorded deferral for each line above, and an answer to the first one |
| `main` after the last merge | Arch root and Foreign roots, which start there by themselves |
