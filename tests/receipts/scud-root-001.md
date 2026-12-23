# SCUD-ROOT-001: receipt for the record of environments

[Decision](../../docs/decisions/scud-root-001.md) · Issues [#74](https://github.com/Astraive/Scud/issues/74), [#75](https://github.com/Astraive/Scud/issues/75), [#76](https://github.com/Astraive/Scud/issues/76), [#77](https://github.com/Astraive/Scud/issues/77), [#78](https://github.com/Astraive/Scud/issues/78) · **2026-12-23 UTC**

## Inputs

| Field | Value |
| --- | --- |
| Revision under test | `b066837fb2c09838927ca3ee18170c782c65cb1f` |
| Fixture run | [Rust workspace, job 158381593132](https://github.com/Astraive/Scud/actions/runs/51272856956/job/158381593132): every test passed |
| Runner | [Podman 4.9.3](https://github.com/Astraive/Scud/actions/runs/51272856952/job/158381592860) with crun 1.14.1, overlay on ext4, on GitHub's `ubuntu-24.04` machine, itself a Microsoft virtual machine |
| Arch VM | [Podman 6.2.1](https://github.com/Astraive/Scud/actions/runs/51272856952/job/158381592520) with crun 1.31, overlay on Btrfs, Linux 7.3.8.arch1-1, in a **KVM guest** on such a runner, from the image and package snapshot of [target.json](../proof/target.json), SHA-256 `ab5d5db47a3d5b869e40ad6523baa19bfe99a8e8b3c640715f7bd53e6bf4da3e` |
| Reviewer | Self-check by the author, Claude. Independent review happens on the pull request. |

[environments.rs](../../crates/scud-store/tests/environments.rs) tests the record alone, on synthetic roots and without a runtime. [environments.rs](../../crates/scud-cli/tests/environments.rs) runs the command line over a stand-in for the runtime. [lifecycle.py](../foreign-root/lifecycle.py) compares the real `scud` with the real Podman, on the runner and in the VM.

## Observations

| Ticket | Expected | Observed |
| --- | --- | --- |
| ROOT-001 | Roots with the same name in two scopes round-trip, and another scope or authority is refused. | `a_moved_name_never_moves_an_id`; `another_owner_or_runtime_is_refused` for a target, a whole file and one entry in it: [environments.rs](../../crates/scud-store/tests/environments.rs). Every JSON result is also read back and compared: [environments.rs](../../crates/scud-cli/tests/environments.rs). |
| ROOT-001 | A replaced generation does not lend its identity. | `stale-generation` for `rebuild`, `rename` and `remove`, without one call to the runtime: [environments.rs](../../crates/scud-cli/tests/environments.rs), `an_environment_lives_from_creation_to_removal`. The same with Podman, whose containers stayed as they were: [lifecycle.py](../foreign-root/lifecycle.py). |
| ROOT-001 | The record keeps root, image and persistent data apart. | `scud env list --json` names `base-image` without an owner, and `root` and `data-volume` with one: the same test |
| ENV-001 | After a rename and a reuse of the old name, earlier records lead to the first ID. | They do, for the same owner and for another one: `a_moved_name_never_moves_an_id` |
| ENV-001 | A name in two scopes has to be qualified. | `target-ambiguous`, naming both IDs. `--scope` or an ID decides. Nothing was changed: [environments.rs](../../crates/scud-cli/tests/environments.rs), `a_name_in_two_scopes_has_to_be_qualified` |
| ENV-002 | Old and new manifests stay readable. | The first generation's entry is equal except for its state, `superseded`: `an_old_generation_stays_readable_and_reaches_nothing_new`, and with Podman |
| ENV-002 | An old token cannot reach the replacement. | `StaleGeneration`; the file is byte for byte the same: the same test |
| ENV-003 | Every writable place has one owner. | Two roots on one image, each with its own root and volume. A file that gives one volume to both is refused: `every_writable_place_has_one_owner_and_data_is_never_retired` |
| ENV-003 | Data is never part of a retirement. | The list of what is removed had only the root, and both volumes stayed: the same test. With Podman the volume was the only thing left after a removal, and a file in it survived a rebuild. |
| ENV-004 | An interrupted change makes a root unavailable. | It is unavailable at once, before anyone settles it, and `needs-repair` afterwards: `an_interrupted_change_makes_a_root_unavailable` |
| ENV-004 | A name does not make a failed root ready. | `NotReady` under its first name and after two renames, and a later promotion is refused: `a_failed_root_is_not_ready_under_any_name` |

## Review record

The two steps of one creation on the runner, as `scud env create dev --json` printed them:

| Field | Allocation | Promotion |
| --- | --- | --- |
| Environment | `env-` and 32 digits, the same in both | |
| Owner | User scope, UID 1001 | The same |
| Name | none → `dev` | `dev` |
| State of generation 1 | none → `provisioning` | `provisioning` → `ready` |
| Current generation | none | none → 1 |
| Registry revision | 0 → 1 | 1 → 2 |

A rebuild moved the current generation from 1 to 2. A rename changed the name and the revision and nothing else.

## Cleanup

The fixtures live in temporary directories. On the real machines no container or volume with Scud's mark was left, and the host's package database, repositories and keyrings had the same digest as before.

## Not run

- **`running`, `updating` and `archived` with a real root:** not run, because no command uses them yet. Retest with SCUD-EXEC and package changes. The fixture drives them through the record's own interface.
- **A system-scope record of a real administrator:** not run. The fixture writes one.
