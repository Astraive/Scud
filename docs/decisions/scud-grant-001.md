# SCUD-GRANT-001: what an environment can reach

**Decision: an environment gets nothing of yours unless you name it. The only thing that Scud can add is a directory of a project. Everything else is refused, with what to do instead.** It covers SCUD-GRANT-001 to SCUD-GRANT-003. The code is in `crates/scud-core/src/access.rs`, `placement.rs` and `crates/scud-runtime/src/share.rs`. The [receipt](../../tests/receipts/scud-grant-001.md) has the observations. It was written by Claude; the review by a maintainer is still open.

## In plain words

An environment has its **own packages**. Installing something in it changes nothing on your system, and the other way round. That is one question.

What its programs can **reach** is another one. They run as you, on the kernel of your machine. Without a share they see their own files, a `/home` of their own and the network. With a share they also read, change and delete what is in that directory, exactly as you could.

**An environment is not a virtual machine.** A virtual machine has a kernel of its own, and a program has to break out of the virtual hardware. Here the kernel is the same, so a hole in it is a way out. Do not run a program in an environment because you do not trust it; use a virtual machine for that. This is true for both modes below.

## The two modes, resource by resource

| Resource | Private, the default | With `--share project=<directory>` | What a desktop profile would add | Scud today |
| --- | --- | --- | --- | --- |
| Home | A volume of its own at `/home` | The same | Your files, keys, passwords and browser data | Refused |
| Project | Nothing | This directory at `/projects/<name>`, to change or with `project:ro=` only to read | The same | **Can be shared** |
| Display | None | None | Windows on your screen. With X11 also every key that you press, pictures of other windows, and typing and clicking in them, so everything that you can do | Refused for an environment. [One export](scud-exp-001.md#programs-with-windows) can have it while its program runs. |
| Sound | None | None | Speaker and microphone | Refused |
| Network | Its own, which leads to the Internet and your local network. Nothing reaches it from outside. | The same | The host's own, with services that listen only on `localhost` | Refused |
| Devices | Only the likes of `/dev/null` | The same | Graphics card, USB, cameras | Refused |

The desktop column describes what such a mode would expose, so that nobody takes it for a small addition. It does not exist. The display is the one thing of it that an export can get, for one program and only as long as that runs, with everything that the column says about X11.

## Requested, approved, effective

1. **Requested:** `--share`, once for each resource. One word names one thing. There is no word for everything.
2. **Approved:** without `--yes`, `scud env create` only shows the complete table of what the environment could reach, and builds nothing. With `--yes` it builds exactly that. A command without `--share` needs no `--yes`, because it adds nothing.
3. **Effective:** Podman's report of the mounts is compared with the request when the root is created. The mounts themselves are compared whenever it starts. One more stops the root, and so does another directory in the place of a shared one. `scud env inspect` shows the table at any time.

| Request | What happens |
| --- | --- |
| A directory of yours | It is shared, at the place that symbolic links lead to |
| One that does not exist, is not yours or is no directory | Refused |
| Your home or a directory above it | Refused, because it has your keys |
| A hidden directory of your home, also through a link | Refused, for the same reason. Your home is the one that the machine has for you, and also the one in `HOME`. |
| `XDG_RUNTIME_DIR` or anything in `/run`, `/proc`, `/sys` or `/dev` | Refused. The sockets there lead to your display, your sound and, through D-Bus or Podman, to programs on the host. |
| A directory in another shared one or above it, whichever environment has that | Refused, see [below](#a-directory-stays-the-one-that-was-meant). Two environments can share the same directory. |
| A directory with something else mounted in it | Refused, with the place of the mount |
| Scud's own records | Refused. A program that changes them would decide what Scud does next. |
| Home, display, sound, network, devices | Refused, with the alternative |
| Something that was there and is gone when the root is rebuilt | Refused. `scud env rebuild --private` builds one without shares. |

A refusal is `share-refused` and builds nothing. **A request that cannot be met never becomes a wider one.**

## A directory stays the one that was meant

Podman follows symbolic links again at every start. If `~/code` and `~/code/app` were both shared, a program that can write in the first one could put a link to `~/.ssh` in the place of `app`, and the next start would share that. Three things stand against it:

1. Shared directories are never one inside the other, in all environments of the user together. So no program can replace one.
2. Before each start, the way to each directory must have no symbolic link. Otherwise nothing starts.
3. After each start, `/projects/<name>` must be the directory that was found before it, by the kernel's numbers for the device and the file. Otherwise the root is stopped at once.

The numbers are not kept from one start to the next, because some file systems give a device another number after a reboot. You can delete a project and clone it again at the same place. The rules above are about the place.

## What sharing does to the files

- A program that runs as another user of the root, such as a database, leaves files in the project that belong to one of your subordinate IDs, for example 100999. You cannot change or delete them directly; `podman unshare rm` or `podman unshare chown` can.
- With SELinux, a program in the root cannot read a shared directory that has no label for containers. Scud changes no labels, so there the directory looks forbidden. This was not tested.

## Packages that belong to the host

A root is never booted, so a kernel, a driver, firmware or a boot loader in it would do nothing, or look as if it did. Scud refuses these by name with `host-only`, says which of the four it is, and does so before the root is even started. If another package needs one, the plan is blocked with the same word.

The names are a list for the five distributions in `placement.rs`. A utility with a similar name, such as `kmod`, its library `kmod-libs` in Fedora, or the headers of the kernel, goes on to the usual search. A driver with a name that is not in the list can be installed; it has no effect on the host, because an environment cannot load modules.

## Test matrix

| Boundary | What it is | Where it is tested |
| --- | --- | --- |
| Rootless environment, private | The default | `tests/foreign-root` with real Podman, on a runner and in an Arch virtual machine |
| Rootless environment with a project | One optional addition | The same, `shares` in [lifecycle.py](../../tests/foreign-root/lifecycle.py) |
| Display of one export | An addition to one program | The [session of a virtual machine](../../tests/export-session/run_export.py), and fixtures for the refusals |
| Sound, network, devices | Not supported | The refusal is tested, nothing else |
| Virtual machine | Another kind of target, which Scud does not have | Not tested. That the tests themselves run in one says nothing about it. |

## Not decided

How a program with windows could be kept from the other windows, a network without the local network, and changing the shares of an environment without a new root.
