# SCUD-QA-M1: native command line and inventory

**Recommendation: Pass for the scope below, once M0 is decided.** This is a review by an independent AI agent, not by a person, and not a decision of the owner. The gate only counts after M0. The [graphical run](https://github.com/Astraive/Scud/actions/runs/52139534296) of M0, which the owner approved on [#8](https://github.com/Astraive/Scud/issues/8), was made on 27 December and passed ([receipt](../../tests/receipts/scud-feas-003.md)). The gate [#9](https://github.com/Astraive/Scud/issues/9) is not decided yet.

| Field | Value |
| --- | --- |
| Reviewer | Claude, run as a separate agent. It wrote none of the code, tests or receipts that it reviewed. |
| Date | 27 December 2026 |
| Revision | `c442c6619a14845870f02e27bbc191d114f3d838` on `main`. All jobs below ran on it and passed. |
| Gate | [#68](https://github.com/Astraive/Scud/issues/68), milestone M1 |

## Targets

| Short | Job | Target |
| --- | --- | --- |
| CHROOT | [Scud against pacman](https://github.com/Astraive/Scud/actions/runs/52125357243/job/161185408103) | The throwaway Arch root of [target.json](../../tests/arch-root/target.json), SHA-256 `431f8487…`, with packages fixed to 15 December 2026 and pacman 7.1.0. A chroot on a runner. |
| VM | [Scud in an Arch virtual machine](https://github.com/Astraive/Scud/actions/runs/52125357243/job/161185408312) | A booted Arch KVM guest from [the image](../../tests/proof/target.json) of 15 December, updated to [the lists](../../tests/proof/update.json) of 20 December |
| VM-CUT | [Power cut and repair in an Arch virtual machine](https://github.com/Astraive/Scud/actions/runs/52125357243/job/161185407800) | The same guest |

The owner approved pacman and the Arch root of CHROOT on 27 December, on [#22](https://github.com/Astraive/Scud/issues/22#issuecomment-8123076005), [#23](https://github.com/Astraive/Scud/issues/23#issuecomment-8123076269) and [#35](https://github.com/Astraive/Scud/issues/35#issuecomment-8123076532). The digest in those comments is that of the file. They do not name the virtual machine or its later lists.

## Results

| Row | Evidence | Observed | Result |
| --- | --- | --- | --- |
| Search and information | CHROOT: [catalog.py](../../tests/arch-root/catalog.py), [run.py](../../tests/arch-root/run.py) | The 12 matches, versions and repositories for `jq` are those of pacman, also in a German environment. A trace shows no attempt to write, lock or connect. As a control, the same trace does show the lock of `pacman -Sy`. | Met |
| Native installation | CHROOT, VM: [lifecycle.py](../../tests/arch-root/lifecycle.py), [run_native.py](../../tests/proof/run_native.py) | An ordinary user sees the plan and may not apply it. `n`, and a `y` typed before the plan is shown, change nothing. After `y`, exactly `jq` and `oniguruma` are new, with the right reasons. A plan is void if packages or lists changed since. A file with other contents, without a signature or with that of another file stops it before a transaction. | Met |
| Native removal | CHROOT, VM | Only `jq` goes. `oniguruma` stays and is named as unneeded. A library with two users and a protected package are refused. A changed configuration file stays. | Met |
| Reconciliation | CHROOT, VM, VM-CUT | An installation, update, removal and new reason made with pacman itself each show up as external, once. Scud killed, pacman killed, both killed in the last hook, and a power cut each leave an open operation. Nothing else starts until `scud reconcile`, which claims a success only if pacman's log proves it. | Met |
| Upgrade policy | CHROOT: [updates.py](../../tests/arch-root/updates.py); VM | No part of an update is possible: every install on old packages is refused with the way on. The plan has the same files that pacman selects by itself. In VM, six packages with `linux` were updated, and the guest restarted into 7.3.9. | Met in CHROOT with packages of the test. **Limit:** Arch's own update was only seen in VM. |
| Inventory before and after, plan, process result, command safety, cleanup | All three | `pacman -Q` and digests of pacman's files before and after each step. Plan IDs, the approval and pacman's own result are in the receipts. The sealed root and the image of the guest are unchanged at the end. | Met |
| The actual disposable target | The approval above | Every required outcome has a real run in the approved Arch root. None rests on a fixture. | Met for CHROOT. **Limit:** VM is supporting evidence. |
| A named independent reviewer | This page | See the first table | Met, if the owner accepts an AI agent as reviewer |
| No claim for Ferox or another backend | The [support matrix](../reference/support-matrix.md) | It claims pacman 7 on Arch and nothing else as native | Met |

## Attempts to refute it

- `expect()` in the harnesses ends the job at the first failure, so a green job has run every check that it prints. No check of these three jobs was skipped.
- The Arch root has its controls: pacman alone does write, lock and translate where Scud does not.
- This reviewer looked for a success that was none and found no case in the logs. The nearest one is a hook that fails while pacman reports a success, and Scud says `needs-repair`.

## Limits and risks

- Not run: a physical computer, aarch64, another Arch-based distribution, any pacman other than 7.1.
- **There is no way back for the host.** Scud says so in every plan.
- **After a power cut during an update of the kernel, the machine may not start.** VM-CUT shows it: a hook of mkinitcpio deletes the old kernel before the first package. That is so with pacman alone too, and Scud needs a rescue system there. It is [documented](scud-txn-002.md#limits).
- The author of the code and this reviewer are both AI agents of the same kind. They can share a blind spot.

## Next retest

None is needed for this scope. If the owner wants VM to count as an approved target too, one sentence on #22 with the digests `ab5d5db4…` and `c416bd0b…` is enough.
