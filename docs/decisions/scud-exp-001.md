# SCUD-EXP-001: who wants a package, and how the host starts its programs

**Decision: Scud keeps two lists of its own. One says who asked for which installed package, the other which name on the host starts which program of which environment. A file on the host holds only the ID of its entry, so it can never start another program than the recorded one.** This covers SCUD-EXP-001 to SCUD-EXP-007 with their child tickets. The code is in `crates/scud-exports`, and in `intents.rs` and `exports.rs` of `crates/scud-cli`. The [command line reference](../reference/command-line.md#who-asked-for-a-package) has the commands, and the [receipt](../../tests/receipts/scud-exp-001.md) the observations. It was written by Claude; the review by a maintainer is still open.

## Requests

A package manager knows one bit: whether somebody asked for a package. That is not enough to answer whose request is left when one of them goes.

| Rule | Reason |
| --- | --- |
| A request is a requester, an environment and a package name. The same three again are the same request. | Repeating a command must not count twice. |
| It is recorded only when the package was found after the operation, together with the exact package, what was asked for and the time. | A failed installation wants nothing. |
| The native reason stays beside it and is never changed. A package without an operation of Scud is `installed-outside`, whoever asks for it later. | Taking the last request back must not make a package disposable that somebody installed themselves. |
| Two environments have nothing in common, not even with the same package. | Each has its own dependencies. |
| A package that vanished keeps its requests, marked with the time since when. Only a new installation, a removal through Scud or `scud release` ends that state. | Looking at packages installs none. |
| `scud release` never removes a package. `scud remove` is a plan of the package manager, which still refuses if another package needs it. | No request left is not a permission. |

`scud why` reads what needs a package from the package manager itself: `pacman -Qi`, the `Depends` and `Pre-Depends` of what dpkg has installed, or what RPM's database says that each package requires, with everything that a package provides. In Fedora a package can also require a file, whose owner RPM names, or state a condition, as in `(a if b)`, which counts only while `b` is installed. Versions in a condition are [not looked at](#limits). If any of that cannot be read, the answer is unknown and says so.

The list lies beside the operations and belongs to whoever may write those: root for the host, the user for their environments. A profile or project is only a name here. Nothing defines one yet.

## Exports

| Rule | Reason |
| --- | --- |
| An export has a random ID, a name, its files with their SHA-256, and a provider: environment, generation, source, package, architecture, version and the path of the program. | Everything that decides what starts is in one record, and none of it in the file. |
| One name has one provider. A lock is held from the claim until the files are in place, and the claim is recorded before the first one. | Of two at once, one gets it and the other one learns who has it. After a crash, the record says what is missing. |
| A new file is put in place in one step that fails if there is any other file. | Nothing that Scud did not write is ever replaced, however late it appears. |
| A file is deleted only if it still has the recorded SHA-256 and no other export has it. Whatever else is in its place stays and is named, and does not keep the export or another one from being retired. | An edited file is somebody's work. |
| An export that is made again gets its new files before the old ones go. If that fails, the old ones come back. | What worked before still works. |
| The name says where the program is from, such as `jq-ubuntu-24.04`. A name that the user's shell finds already needs `--override`. | The host's own command stays what it was, unless the user decides otherwise. |
| Only what the package installs in a directory for commands is offered, and a desktop entry only if it starts such a command. | A helper in `/usr/lib` is not meant to be started by people. |
| A link that `alternatives` makes, such as Fedora's `/usr/bin/nc`, is no command of a package, although RPM names it for each one that can be behind it. | It can lead to another package tomorrow. |

**Starting.** A command is a short script that passes its arguments to `scud launch <ID>`. Scud looks up the ID, the environment and its state, and asks the package manager whether the same package still has the same program. Only then the program is started, by its path and with its arguments as a list, without a shell. A root that needs repair is not started for the question. Whatever is missing, the exit code is 125 and the message says how to go on. **There is no search for a replacement**, although another root may have a program of the same name.

**After a change.** The provider's version and generation are brought up to date after each operation and at each start. If the program is gone, the export is disabled and keeps its name. If the package was removed through Scud, its exports are retired. If a removal fails, nothing about them changes.

**An installation and its export are two things.** If the export fails, the receipt of the installation stays as it is and the export waits as `pending`, without a claim to the name. Only the export is tried again.

## Desktop entries

Scud writes an entry of its own instead of copying the package's one.

- It takes over the name, with the environment behind it, the comment, categories, keywords and file types. Actions, D-Bus activation and conditions are left out.
- `Exec` is taken apart by the rules of the specification and put together again. One code for files or addresses is passed on. Anything that Scud does not know refuses the whole entry, and nothing in it is ever run to find out.
- **An entry without `Terminal=true` needs `--share display`.** An environment has no screen of its own, so a program that opens a window needs yours, and [somebody has to say so](#programs-with-windows). For the others, the terminal is a program of the host, which the desktop chooses. A [test](../../tests/export-session/run_export.py) opens such an entry in a graphical session of a virtual machine and looks at the screen.
- The icon has to be a square PNG of up to 1 MiB. It is copied under a name made from its content, so two entries can share it. Reusing a matching icon requires an existing export's claim in the registry; an unclaimed file stays untouched even if its bytes match. If the path was free when planned, a file appearing there before placement is refused. Otherwise the entry has `application-x-executable`, which icon themes bring themselves.
- The ID of an entry in one of the system's directories (`XDG_DATA_DIRS`) is refused, also with `--override`, and so is its form with subdirectories. The new entry would take that program out of the menu, and open all files that it opens now.
- A new entry changes no default. That is a decision of its own, in the user's `mimeapps.list`. The line of before is kept and comes back when the export goes, unless the user has changed it since. If that line names another export that is gone by then, the line which that one had replaced comes back instead.

## Programs with windows

`scud export <package> --desktop --share display` gives one export the user's screen. Nothing else of the environment changes: the root gets no mount, no variable and no permission, and an environment cannot be made with a display.

| Rule | Reason |
| --- | --- |
| The permission belongs to one export and is in its record. Making the same export again without the word takes it back. | A person decides about one program, and not about everything that an environment will ever have. |
| `scud launch` answers on a socket in the root while the program runs, and passes everything on to the X server that `DISPLAY` names. After that nobody answers there, and the socket is deleted. | Nothing in the root leads to the screen at any other time. A mount would be there for every program, and a root could not start without the server's directory. |
| Only a server of this machine counts, and it is asked before the root is started. | A screen over the network is a decision of its own. |
| The user's cookie is added on the way. The program gets only `DISPLAY`. | The cookie is a key to the whole session for as long as it lasts, and would stay in the root. |

**What this does not do.** X11 has no walls between programs. While the export runs, every program in the same root can use the socket, see the other windows, take pictures of them and read each key. **It can also type and click in them.** With a terminal of the host among them, it can run any command as you and so reach every file of yours, also those that the environment does not have. Scud says so with `display-shared` whenever such an export is made. Somebody who does not trust the program needs a [virtual machine](scud-grant-001.md#in-plain-words).

Choices that were not taken: sharing `/tmp/.X11-unix` as other tools do, because of the rule about mounts. An untrusted cookie of the X11 security extension, because programs end with errors when they ask for something that it forbids. Wayland's own socket, because a test needs another session than the pinned one; it would be the better wall and is open for later.

## Limits

- **Of the host's files, a program sees only the [directories that are shared](scud-grant-001.md) with its environment**, and those under another path. A program starts in the directory of its caller if that is in a shared one, and in `/home` otherwise. Its arguments stay as they are, so a file has to be named relative to that directory: an editor that is opened with a complete path of the host finds nothing under it.
- **A program with a window needs an X11 server on the host.** In a Wayland session that is Xwayland, which was not tested. There is no sound, no D-Bus and no portal of the desktop, so a dialog of the program shows the files of the environment.
- **A program that starts another one and ends takes the screen with it**, because the way to the screen ends with the program that the export started.
- If `scud launch` is killed itself (`SIGKILL`), the file of its socket stays in the root. Nobody answers there any more, so it leads nowhere. No test kills `scud launch`.
- An X server can hand a program a file of the graphics card, and Scud passes on whatever files the server sends. The environment has no driver for it. Acceleration was not tested.
- If an entry cannot start its program, most terminals close at once, and the message with them. `scud exports` still has the reason if the package or its program is gone.
- **A condition of a Fedora package counts by names alone.** In `(a if b < 2)`, `b` counts with every version, so `scud why` can name a package that does not need `a` now. With `(a unless b >= 2)` it can leave out one that does. DNF checks the versions itself before a removal.
- Only environments have exports. A package of the host needs none.
- The directories for icons that Scud has made stay, without a file of Scud in them.
- The record is per user. There are no exports for all users of a machine.
- `scud launch` asks dpkg or RPM before each start, which costs a fraction of a second beside the start of an idle root.
- Exports of a removed environment are retired by `scud env remove`. If its record is lost another way, they stay, start nothing and are reported by `scud exports`.
