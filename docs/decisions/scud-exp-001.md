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
- **Only entries with `Terminal=true` are accepted.** An environment has no access to the screen, so any other program could not show its window. The terminal is a program of the host, which the desktop chooses. A [test](../../tests/export-session/run_export.py) opens such an entry in a graphical session of a virtual machine and looks at the screen.
- The icon has to be a square PNG of up to 1 MiB. It is copied under a name made from its content, so two entries can share it. Reusing a matching icon requires an existing export's claim in the registry; an unclaimed file stays untouched even if its bytes match. If the path was free when planned, a file appearing there before placement is refused. Otherwise the entry has `application-x-executable`, which icon themes bring themselves.
- The ID of an entry in one of the system's directories (`XDG_DATA_DIRS`) is refused, also with `--override`, and so is its form with subdirectories. The new entry would take that program out of the menu, and open all files that it opens now.
- A new entry changes no default. That is a decision of its own, in the user's `mimeapps.list`. The line of before is kept and comes back when the export goes, unless the user has changed it since. If that line names another export that is gone by then, the line which that one had replaced comes back instead.

## Limits

- **Of the host's files, a program sees only the [directories that are shared](scud-grant-001.md) with its environment**, and those under another path. A program starts in the directory of its caller if that is in a shared one, and in `/home` otherwise. Its arguments stay as they are, so a file has to be named relative to that directory: an editor that is opened with a complete path of the host finds nothing under it.
- **Programs with windows cannot be exported.**
- If an entry cannot start its program, most terminals close at once, and the message with them. `scud exports` still has the reason if the package or its program is gone.
- **A condition of a Fedora package counts by names alone.** In `(a if b < 2)`, `b` counts with every version, so `scud why` can name a package that does not need `a` now. With `(a unless b >= 2)` it can leave out one that does. DNF checks the versions itself before a removal.
- Only environments have exports. A package of the host needs none.
- The record is per user. There are no exports for all users of a machine.
- `scud launch` asks dpkg or RPM before each start, which costs a fraction of a second beside the start of an idle root.
- Exports of a removed environment are retired by `scud env remove`. If its record is lost another way, they stay, start nothing and are reported by `scud exports`.
