# SCUD-ROOT-004: how a root is used

**Decision: a root runs only while somebody uses it, and what uses it is observed, not recorded.** It covers SCUD-LIFE-001 to SCUD-LIFE-005 and the streams, terminal and signals of a program, SCUD-STREAM-001 to SCUD-STREAM-003. It lives in `crates/scud-runtime`. The [reference](../reference/command-line.md#programs-in-an-environment) describes the behavior, and the [receipt](../../tests/receipts/scud-root-004.md) has the observations. It was written by Claude; the review by a maintainer is still open.

## What keeps a root running

| Sign | Whom it stands for | When it ends |
| --- | --- | --- |
| A shared file lock beside the record | One Scud process that uses the root | With the process, also after a crash |
| The processes that `podman top` shows, without the `sleep` that keeps the container alive | A program, also when its Scud is gone | With the program |

Whoever gives up a lock tries to get it alone. If that works and no process is left, it stops the root. While it does that, somebody who wants to use the root waits, and then starts it again.

Looking whether the root runs and starting it needs another lock, and only one process at a time has it. Podman refuses to start a container that somebody else has just started, and a root that already runs may still be in the check of what it can reach. Whoever waited for the lock finds a root whose start is finished and checked. The lock ends before the program starts, so programs run beside each other.

A removal needs all the locks alone and roots that do not run. If Podman does not answer, or with a word that Scud does not know, nothing is stopped or removed. A root that runs without any program is not removed either, because a program may be about to start in it. `scud exec <environment> -- true` stops it.

The record keeps its own state. `scud env list` shows both, because they answer different questions: `ready` means that the root was built and checked, `missing` that Podman does not have it any more.

## How a program is started

1. The name or ID leads to one environment, and `--generation` can require that it still has a certain root. The lock belongs to that root. After waiting for it, Scud reads the record again.
2. The program is looked up inside. So a missing program is told from a missing root before anything is started.
3. Podman connects the program to the streams of Scud. With `--tty`, and only then, it gets a terminal.
4. The program runs as root of the container, starts in `/home` and has it as `$HOME`, because only that outlives the root. If the caller is in a [shared directory](scud-grant-001.md), it starts at the same place in there. Scud compares the kernel's own name of the directory, without symbolic links, with the recorded shares of the root. A root keeps the directory that it was started with, so Scud also compares its device and inode in the root with the caller's, and refuses if somebody replaced it since. Any other directory changes nothing: nothing is shared for it, and the program is not told about it. It gets no variable of the caller except the type of a terminal.

## Interruptions

Podman passes no signal on to a program that it started with `podman exec`, and if Podman ends, the program goes on. So every program gets a variable with a number of its own, `SCUD_JOB`, which its children inherit. Scud sends the signal to:

- all processes with that number,
- everything that they started, which covers a program that clears the variables of its child, and
- all that it saw before and that still run, also when their parent has ended by then.

**No program of the root takes part in this.** `podman top` names the processes by their numbers on the machine, and Scud reads their parents and starting times in the machine's `/proc` and signals them from there. The kernel shows the variables of another user's process, such as a database that `su` started, only inside the user namespace of the root. So `podman unshare` runs the machine's own `grep` for that. An earlier version ran a script in the root with `podman exec --privileged`. A program that had replaced `cat` there got every capability of the namespace for a moment, and could make a directory writable that was only shared to be read.

Scud waits 5 seconds, sends `SIGTERM`, waits another 5 and sends `SIGKILL`. If Podman's client still goes on 5 seconds later, Scud ends it too, so `scud exec` always returns. That happens with a program that removed the number from itself and has no parent with it, such as `scud exec work -- env -i sleep 60`. Scud then says that something is left, and it counts as a user of the root like any other.

## Removing only what was shown

The preview of a removal prints the command that carries it out, with the ID and the generation and not with the name. If the name leads to another environment by then, that command does not reach it.

## Not decided

Programs of a graphical desktop, a user other than root inside, limits on resources, and commands for single programs in the `PATH` of the host. The last ones are SCUD-EXP-002.
