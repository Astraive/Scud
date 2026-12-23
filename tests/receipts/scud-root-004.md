# SCUD-ROOT-004: receipt for the use of a root

[Decision](../../docs/decisions/scud-root-004.md) · Issues [#86](https://github.com/Astraive/Scud/issues/86), [#87](https://github.com/Astraive/Scud/issues/87), [#88](https://github.com/Astraive/Scud/issues/88), [#89](https://github.com/Astraive/Scud/issues/89), [#90](https://github.com/Astraive/Scud/issues/90), [#91](https://github.com/Astraive/Scud/issues/91), [#190](https://github.com/Astraive/Scud/issues/190), [#191](https://github.com/Astraive/Scud/issues/191), [#199](https://github.com/Astraive/Scud/issues/199) · **2026-12-23 UTC**

## Inputs

| Field | Value |
| --- | --- |
| Revision under test | `ac8181e412bae8d2cd2e68a330dc6ef825cd4671` |
| Runner | [Podman 4.9.3](https://github.com/Astraive/Scud/actions/runs/51330672449/job/158576781720) with crun 1.14.1, overlay on ext4, on GitHub's `ubuntu-24.04` machine, itself a Microsoft virtual machine |
| Arch VM | [Podman 6.2.1](https://github.com/Astraive/Scud/actions/runs/51330672449/job/158576781293) with crun 1.31, overlay on Btrfs, Linux 7.3.8.arch1-1, in a **KVM guest** on such a runner, from the image and package snapshot of [target.json](../proof/target.json) |
| Root | Ubuntu 24.04 x86_64, image `sha256:2cdbdced2e493da98397988c0b9d4da21e8d4e4294a9bda51ee17d2df95e246a` from [images.json](../../crates/scud-runtime/images.json) |
| Reviewer | Self-check by the author, Claude. Independent review happens on the pull request. |

[lifecycle.py](../foreign-root/lifecycle.py), `programs` and `whole_life`, runs the real `scud` against the real Podman on both machines. [environments.rs](../../crates/scud-cli/tests/environments.rs) runs the command line over a stand-in, whose jobs are real processes of the test machine. The numbers below are from the runner; the VM gave the same results.

## Observations

| Ticket | Expected | Observed |
| --- | --- | --- |
| ROOT-004 | A program runs in the requested generation and returns its own exit code. | `VERSION_ID="24.04"` from inside; exit code 9 as without Scud. `--generation 2` of an environment with one generation is `stale-generation`. |
| ROOT-004 | Missing and unsupported targets only report their state. | `target-not-configured`, `root-missing`, `environment-not-ready`. None of them started anything: `a_program_that_cannot_start_is_told_from_a_root_that_is_not_there` |
| ROOT-004 | A removal is shown first and keeps the data. | The preview and the result named the same roots. The volume was the only thing left. |
| LIFE-001 | Missing and stopped are two states. | `stopped`, `running` and `missing` for three environments that are all recorded as `ready`: `looking_tells_stopped_from_missing_and_starts_nothing` |
| LIFE-001 | Looking never starts a root. | Podman's start time and state were the same after `env inspect` and `env list`. |
| LIFE-002 | A session is in the selected generation. | `/etc/hostname` in the session was the ID of that generation's container. The session's exit code 3 came back. |
| LIFE-002 | Without a terminal nothing waits. | `terminal-required`, code 125, without a call to the runtime |
| LIFE-003 | Exact arguments, own status. | `''`, `'a  b'`, `'*'`, `'$HOME'` and `--json` arrived unchanged. Exit codes 0, 1, 42 and 255: `a_program_gets_its_arguments_and_returns_its_own_code` |
| LIFE-003 | A missing program is not a missing root. | 127 with `command-not-found`; 125 with `target-not-configured` or `root-missing` |
| LIFE-004 | A root is free only after its last job. | While a job ran: `environment-not-ready`, and a second, shorter job did not stop the root. After it: stopped and removed. The same for a job whose Scud was killed with `SIGKILL`. `a_root_is_free_only_after_its_last_job` |
| LIFE-004 | Unknown state prevents a removal. | With a Podman that does not answer: `runtime-failed`, record and root unchanged: `a_root_whose_state_is_unknown_is_neither_stopped_nor_removed` |
| LIFE-005 | What Scud made disappears, the data stays visible. | Both containers `absent`; the volume in `podman volume ls` and `scud env list` |
| LIFE-005 | An old removal does not reach a new root of that name. | The command from the preview, repeated after the name went to a new environment: `stale-generation`, and the new one unchanged: `an_old_removal_does_not_reach_the_next_environment_of_that_name` |
| STREAM-001 | Bytes, errors and exit code as without Scud. | 3,000,000 bytes through a pipe with the same SHA-256, `a9a2bfe020a0…`, `trouble` on standard error and code 9, compared with the host's shell |
| STREAM-001 | No text of Scud in the data. | The same comparison: the root had to be started for it, and the data and error streams had nothing else |
| STREAM-002 | Only a request for a terminal gets one. | `tty` printed `/dev/pts/0` with `--tty`, and `not a tty` without it, also on a terminal |
| STREAM-002 | Nothing hangs on a question. | `read` on a terminal, without `--tty`: the end of input at once |
| STREAM-003 | An interrupted job and its use of the root end within the bound. | `SIGINT`: 5.6 seconds, because a shell starts its background job without it. `SIGTERM`: 0.3 seconds. A job that ignores both: 10.9 seconds, also when only Scud got the signal. |
| STREAM-003 | The same for processes of another user of the root. | `setpriv --reuid 1000 sleep 201` as the job itself: 0.3 seconds. As the child of a shell: 0.3 seconds. With an empty environment, so that only its parent leads to it: 0.4 seconds. |
| STREAM-003 | Scud returns whatever the job does. | `env --ignore-environment sleep 203`, which has neither the mark nor a parent with it: Scud returned after 10.2 seconds and said that something is left. The root went on running for it. |
| STREAM-003 | Another job goes on. | `sleep 300` in the same root was there after each of the eight |

## Review record

| Field | Value |
| --- | --- |
| Environment | `tools`, `env-` and 32 digits, generation 1, in the log of each run |
| Uses of the root | None, one job, two jobs, one job without its Scud, none |
| Lifecycle | Recorded `ready` throughout; observed `stopped` → `running` → `stopped`; `ready` → `removing` → `removed` at the end |
| Volume | Kept by the removal, then deleted by the test with `podman volume rm` |
| Streams and terminal | As above |
| Processes afterwards | Only the unrelated job, then none |
| Launcher binding | **Not applicable.** Scud makes no launchers yet (SCUD-EXP-002). A launcher will call `scud exec`, which is what was tested. |

## Not run

- **A launcher:** see above. Retest STREAM-001 to STREAM-003 through one with SCUD-EXP-002.
- **A Podman that stops answering in the middle of a real job:** only with the stand-in.
- **A terminal that is closed (`SIGHUP`):** Scud treats it like the other two signals, but no test sends it.
