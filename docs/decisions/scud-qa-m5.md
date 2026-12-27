# SCUD-QA-M5: records, recovery and their boundaries

**Recommendation: No-go for now. Two rows of the table are not met, so criterion 2 is not, and criterion 3 is not met either.** No run lost data of the user. What is missing is small and named at the end. One job of this commit's files failed by chance, see finding C. This is a review by an independent AI agent, not by a person, and not a decision of the owner. The gate also needs M0 to M4 first. The owner approved the graphical run of M0 on [#8](https://github.com/Astraive/Scud/issues/8), and it has no result yet.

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
| Durable receipt, read again after a power cut | **Pass**: VM, VM-CUT | **Pass**: BACK-VM, REPAIR-VM | **Pass**: REPAIR-VM | Not run |
| Scud, the package manager and the root killed | **Pass**: CHROOT, FAULTS, VM-CUT | **Pass**, limit 1: ROOTS, REPAIR, BACK-VM | **Pass**, limit 1: ROOTS, REPAIR, REPAIR-VM | Not run |
| Full disk and lost network | **Pass**: FAULTS | **Pass**, limit 2: REPAIR | **Pass**, limits 2 and 3: REPAIR | Not run |
| Power cut in the middle of an update | **Pass**: VM-CUT | **Pass**: BACK-VM, REPAIR-VM | **Pass**: REPAIR-VM | Not run |
| Repair to a complete root | **Pass**: FAULTS, VM-CUT | **Pass**: REPAIR, REPAIR-VM | **Pass**: REPAIR, REPAIR-VM | Not run |
| Checkpoint without `/home` and shared directories, and rollback | Not supported. **Pass** for the refusal with its reason: BACK-VM | **Pass**: BACK, BACK-VM | **Pass**: BACK | **Pass**: BACK |
| `scud update --all`: one succeeds, one fails, one cannot start | **Not run** as asked: ALL-VM | **Not run** as asked: ALL-VM. Pass in ALL. | **Not run** as asked: ALL-VM. Pass in ALL. | Not run |
| Diagnosis, and a report without the markers | Diagnosis **Pass**: ALL-VM. Report **Not run**. | **Pass**: ALL, [fixture](../../crates/scud-cli/tests/roots/inspect.rs) | Diagnosis **Pass**: ALL. Report **Not run** with markers. | Not run |

1. dpkg and RPM were killed together with the whole root, and Scud was killed alone. The package manager alone, with Scud still listening, was only killed on Arch.
2. The disk of Podman's storage was filled, and Podman stopped first. So nobody saw what dpkg or RPM says without room.
3. A full disk under Scud's records was only tried on Arch and with Ubuntu.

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
| 2. Every mandatory row passes | **Not met**: the rows about `scud update --all` and about the report |
| 3. No finding that can lose data or call an unfinished change a success, and an issue or a deferral for each other limit | **Not met**: finding A below, and the limits have neither |
| 4. Open for missing evidence, with the smallest retest | Met by this page |

## Findings

**A. In Fedora, a removal can be settled although its last script did not finish.** DNF knows that its last transaction has an end, and not which scripts of an earlier one ran. If RPM is stopped after the package is gone, `scud repair` is blocked at first, which is right. Once any other transaction of DNF has ended, for example by hand, `request()` in [repair.rs](../../adapters/dnf/src/repair.rs) finds nothing left and closes the operation. The same script is lost if an update replaces a package, and the plan of the repair does not say so. On Arch, Scud keeps such an operation open and says why. The [limits](scud-txn-002.md#limits) name it. It was found by reading the code, not by a run.

**B. The report about an operation of the host has no test.** This reviewer ran `scud inspect` once with a fixture of a native operation that had markers in its request, messages, paths and problems, and the report showed none. That probe is not in the repository, so it is no evidence for the row.

**C. The power cut with Ubuntu does not always end the same way, and the test knows only one of the ends.** The same job [failed](https://github.com/Astraive/Scud/actions/runs/52125186566/job/161178986405) on `cbd9a235`, a commit with exactly the same files. There, the cut left every package of the root complete, where two had changed and three still had the old version. Scud said `needs-repair` with exactly these differences. `scud repair` compared the files, found nothing to finish and answered `unchanged`, as [documented](scud-txn-002.md#scud-repair), and `scud update` would have gone on. The test expects a plan at that point and stops, before the part about Fedora. So this is a gap in the test and no wrong answer of Scud. The rows above rest on the job in the first table, which passed.

## Limits without an issue

- After a power cut during a kernel update, an Arch machine may not start until somebody helps it from a rescue system. pacman alone has the same gap.
- A repair with pacman runs `post_upgrade` of a package and not `post_install`.
- A checkpoint is on the same disk and in the same Podman, so it is no backup. The host has none.
- In Ubuntu, Debian and Kali, a repair notices a file with other contents and not one that is missing altogether, because the images leave some out on purpose. That was found by reading the code.
- `scud inspect --messages` does not recognize an address without `://`.
- Not run: a real loss of power, a physical computer, aarch64, a power cut or repair with Debian and Kali.
- The author of the code and this reviewer are both AI agents of the same kind. They can share a blind spot.

## Smallest retests

| Missing | Retest |
| --- | --- |
| Three ends beside the host | In `check_with_host()` of [every_root.py](../../tests/foreign-root/every_root.py), break `ldconfig` in the Ubuntu root as `check_ends()` does before `scud update --all` as a user: Fedora succeeds, Ubuntu fails, the host cannot start. Then run ALL-VM. |
| A report about the host and Fedora | The same job: `sudo scud inspect` of the host's operation with a marker in `--request`, and `scud inspect` of Fedora's in an environment whose name is a marker. One fixture for a native operation. |
| Finding A | Keep a removal open in Fedora until its package is back or somebody settles it, as on Arch, and name scripts that do not run again in the plan. One test in REPAIR with a scriptlet that is stopped after the package is gone. |
| Finding C | In `after_power_cut()` of [repair.py](../../tests/foreign-root/repair.py), accept a root without an incomplete package: `scud repair` is `unchanged` and settles the operation, and `scud update` makes the rest. Then REPAIR-VM. |
| Limits | One issue or one recorded deferral for each line above |
