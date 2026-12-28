# SCUD-EXP-001: receipt for requests, exports and scoped removal

[Decision](../../docs/decisions/scud-exp-001.md) · Issues [#168](https://github.com/Astraive/Scud/issues/168) to [#182](https://github.com/Astraive/Scud/issues/182), [#184](https://github.com/Astraive/Scud/issues/184) to [#188](https://github.com/Astraive/Scud/issues/188), [#192](https://github.com/Astraive/Scud/issues/192), [#194](https://github.com/Astraive/Scud/issues/194), [#196](https://github.com/Astraive/Scud/issues/196) to [#198](https://github.com/Astraive/Scud/issues/198), [#201](https://github.com/Astraive/Scud/issues/201) to [#205](https://github.com/Astraive/Scud/issues/205), and for the choice between two sources [#134](https://github.com/Astraive/Scud/issues/134) to [#137](https://github.com/Astraive/Scud/issues/137) and [#160](https://github.com/Astraive/Scud/issues/160) · **2026-12-23 UTC**

## Inputs

| Field | Value |
| --- | --- |
| Revision under test | `f9eb94bd9bd60e821ef892556bf537d68d435bd0` |
| Runner | [Podman 4.9.3](https://github.com/Astraive/Scud/actions/runs/51348283322/job/158637154788) on GitHub's `ubuntu-24.04` machine, itself a Microsoft virtual machine |
| Arch VM | [Podman 6.2.1](https://github.com/Astraive/Scud/actions/runs/51348283322/job/158637153674) in a **KVM guest** on such a runner, from the image and package snapshot of [target.json](../proof/target.json), with its own pacman and jq 1.8.2, desktop-file-utils and GLib |
| Roots | Two of Ubuntu 24.04 x86_64, from the approved image in [images.json](../../crates/scud-runtime/images.json), with `jq`, `htop`, `hello`, `micro` and `ne` of Ubuntu's own repositories on that day |
| Reviewer | Self-check by the author, Claude. Independent review happens on the pull request. |

[exports.py](../foreign-root/exports.py) and [routing.py](../foreign-root/routing.py) run the real `scud` on both machines, and ask Podman, dpkg, APT and pacman separately. A file `/etc/scud-marker` in each root tells the two apart, whatever versions they have. What is marked **fixture** ran in [crates/scud-cli/tests/exports](../../crates/scud-cli/tests/exports/mod.rs) or [install.rs](../../adapters/synthetic/tests/catalog/install.rs): the real command line, real files and real programs, with a stand-in for Podman and the package manager.

## Observations

| Ticket | Expected | Observed |
| --- | --- | --- |
| EXP-001, REGISTRY-001 | A name has one recorded provider. | `jq-ubuntu-24.04` has the environment, generation 1, `ubuntu:jq`, its version, `/usr/bin/jq` and the SHA-256 of its file. The same name for the other root: `export-name-taken`, and the first record stayed. |
| EXP-001 | A name of the host needs a decision. | `--as jq`: `export-would-shadow` |
| REGISTRY-002 | Only public commands are offered. | Fixture: a library has `no-entry-point`, a path in `/usr/lib` too, and two commands without a choice are `entry-point-ambiguous`. |
| REGISTRY-003 | An export follows its program and no other. | A rebuilt root had no `jq`: exit code 125, `export-disabled`, although the other root had one. After `scud install jq` the same command led to generation 2. Fixture: an update refreshed the version, and one without the program disabled the export. |
| REGISTRY-004 | Looking writes nothing. | Fixture: a missing and an edited file had different findings and ways to go on. The edited one kept its bytes through a look, a repair and the end of its export. |
| EXP-002, LAUNCH-001 | The command starts that root's program, and the host's own stays. | The marker of its own root from each of two commands, and `VERSION_ID="24.04"` on the Arch host. `command -v jq` and `jq --version` were the same before and after: the host had 1.8.2 in the VM and 1.7 on the runner. |
| LAUNCH-002 | Arguments arrive as they are. | An empty one, two spaces, `$(…)`, quotes, `--json`, a line break and `*`, all equal. A copy of a removed command's file: exit code 125, nothing started. |
| LAUNCH-004 | An idle root is started once, a broken one not at all. | The root was `stopped` before and after. Fixture: one start when idle, none when it ran already, the same provider both times, and none with `needs-repair`. |
| EXP-003 | Streams and interruptions are the program's own. | 4,000,000 bytes in and out were equal. Exit code 7 and the text on standard error came through. `SIGINT` ended it and stopped the root again, **with exit code 130 on Podman 6.2 and 1 on Podman 4.9**. Both are failures, but only the first one is the usual code. |
| STREAM-004 | Only the export is tried again. | `install hello --export --as greet` with a file `greet` there: outcome `succeeded`, result `partial`, `export-pending`. `--as greet-2` finished it without another operation. The file had the same inode, time and bytes. |
| EXP-004, XDG-001 | Two roots have two entries. | Different IDs for `htop`, each with its environment in the name. `desktop-file-validate` accepted them in the VM. Fixture: an entry of somebody else stayed, and its ID was refused. |
| XDG-002 | One file is one argument, and unknown codes are refused. | In the VM, GLib's `gio launch` with `/tmp/a  b.txt` on `micro`'s entry started `scud launch <ID> -- "/tmp/a  b.txt"`. A script took the place of the terminal and wrote that down. Fixture: `%x` and a program with a window were `desktop-entry-unsupported`. |
| XDG-003 | A shared icon stays as long as it is used. | One 128×128 PNG for both entries, still there after the first had gone. `micro` has only an SVG and got `application-x-executable`. |
| XDG-004 | A new entry is no new default. | In the VM, `gio mime text/plain` listed it beside the default `own.desktop`. Without an answer the default stayed, with `--yes` it changed, and it came back when the entry went. Fixture: the same after a "no" and with the user's file byte for byte. |
| XDG-005 | An edited entry stays. | It was reported in `keptFiles` and left alone. |
| EXP-005, INTENT-001 | Requests are counted once each. | `manual`, `profile:web` and `project:shop` on one `jq`, asked for four times. No operation of APT for the later ones. The `jq` of the other root had only its own. |
| INTENT-002 | A package from outside is never given up. | Fixture, and pacman's `jq` in the VM: `installed-outside` before, during and after the request of a profile |
| INTENT-003 | Direct and indirect reasons differ. | `libjq1` had no request and stays because of `jq`, as `apt-cache rdepends --installed` says. For `bash` in the VM the same 34 packages as pacman's `Required By`. Fixture: a backend without an answer gives `null` and the reason `unknown`. |
| INTENT-004 | A lost package keeps its request. | `ne`, removed with APT behind Scud's back: listed with `profile:web` and `missingSince`, not installed again |
| EXP-006, RETAIN-001 | One request goes, the rest stays. | After `scud release` the other requests and the command were still there. `scud remove --for manual` had to wait for `profile:web`. |
| RETAIN-002 | No request is not a permission. | Fixture: a package without a request that another one needs is `plan-blocked` by the package manager. |
| RETAIN-003 | Only the exports of the removed package go. | The preview named `jq-play` alone. After the removal it was gone, and the other root's command and the host's `jq` worked. Fixture: a failed removal kept its command, and that still started the program. |
| RETAIN-004 | Data has its own decision. | A file in `/home` was there after a rebuild and a removal. The plan lists `/home` without an owner and never offers to delete it. |
| EXP-007, COEXIST-001 | Of two claims at once, one wins. | Five races of two processes: each time one `success` and one `export-name-taken`, and the command led to the winner. Both roots kept their package. Fixture: twenty more. |
| COEXIST-002 | Nothing leads to a namesake. | As in RETAIN-003, and a copy of the removed file started nothing. |
| CAT-006, CAT-007, DUAL-001, DUAL-002 | A plain name and one with its source lead to two places. | In the VM: `jq` was `arch:extra/jq` with both of Ubuntu's named as `native-preferred`, `ubuntu-updates:jq` was Ubuntu's alone. A disabled source, two roots that fit and a root that was gone each had their own refusal, and the host was not asked instead. No preview changed the host or the root. |
| ROUTE-004 | Parts of the host are refused first. | `linux-image-generic` and `grub-pc`: `host-only-package`, which is `host-only` now, and every root was still `stopped`. `jq` was planned. |

## After the review

The review found races, an ID of the system that was taken, replaced files that kept an export alive, and defaults that led to an entry that was gone. These observations are from revision `6eb99d08`, on [the runner](https://github.com/Astraive/Scud/actions/runs/51419230530/job/158883224784) and in [the Arch VM](https://github.com/Astraive/Scud/actions/runs/51419230530/job/158883224340), where everything above was repeated too.

| Ticket | Expected | Observed |
| --- | --- | --- |
| EXP-003, COEXIST-001 | Equal requests at once are one export, and a file has a record. | Twenty rounds of three processes with the same `scud export`: always one `created` and two `unchanged`, with the file intact. Twenty rounds of `scud unexport` during `scud export`: each ended with both the file and its record, or neither. Fixture [at_once.rs](../../crates/scud-exports/tests/at_once.rs): sixty rounds of each, which fail with the code before. |
| EXP-003 | A failed write leaves what was there. | Fixture: the second file of an entry could not be written, and the first one had its old bytes again, with the old record. |
| XDG-001 | The ID of an entry of the system is not reused. | `office-calc`, `kde-chess` (from `kde/chess.desktop`) and, in the VM, `own-tool` in `/usr/local/share/applications` without `XDG_DATA_DIRS`: `export-would-shadow` also with `--override`, and no file was written. |
| EXP-006, REGISTRY-004, RETAIN-003, XDG-005 | A replaced file is reported and keeps nothing from going. | The file of `jq-linked` was a link: `unreadable-file`. `scud remove jq` retired it and `jq-ubuntu-24.04`, deleted the untouched file, and named the link in `keptFiles`. The export of `hello`, which the new root did not have either, stayed `disabled`. Fixture: the same with a directory, and with an export that could not be retired, which left one warning. |
| XDG-004 | A default can change more than once. | In the VM, by `gio mime`: another entry, then the first one again. Without the first one the other was the default, and without both the user's own. Fixture: both orders, with and without a choice of before, and a `mimeapps.list` that is a link with mode 0600 and stays both. |
| REGISTRY-002 | Only a list that cannot be read is a failure. | Fixture: the script that lists the programs of a package, with a stand-in for `dpkg-query`. A dangling path at the end is left out, and a failure of `dpkg-query` is one of the script. |

## Together with shared directories

The branch then got the change with Debian, Fedora, Kali and shared directories, and a lock for each root that starts. These observations are from revision `e014ecd4`, on [the runner](https://github.com/Astraive/Scud/actions/runs/51438849079/job/158950825573) and in [the Arch VM](https://github.com/Astraive/Scud/actions/runs/51438849079/job/158950825639), where everything above was repeated too.

| Ticket | Expected | Observed |
| --- | --- | --- |
| LAUNCH-004, COEXIST-001 | Several users of an idle root all get it. | On `65eba097` one of three equal exports had failed once in twenty rounds, because Podman refuses to start a root that somebody else has just started. Now twenty rounds of five programs at once: all ran, and the root was stopped again after each. The twenty rounds of three equal exports each had one `created` and two `unchanged`. Fixture: ten rounds of five, which fail without the lock. |
| ROUTE-004 | Parts of the host are refused by one list. | `linux-image-generic` and `grub-pc`: `host-only` before the root was started. Fedora's `kmod` and `kmod-devel` were planned. |

## Fedora beside Ubuntu and the host

The DNF adapter then learned to tell the programs of a package and what needs it. These observations are of 2026-12-25 from revision `a3271a983ddf79db6c3db8498c0c6f5bd9b18f1d`, on [the runner](https://github.com/Astraive/Scud/actions/runs/51809323311/job/160170392298) and in [the Arch VM](https://github.com/Astraive/Scud/actions/runs/51809323311/job/160170392366), a **KVM guest**. `check_fedora_exports` in [exports.py](../foreign-root/exports.py) had one root of Fedora 45 and one of Ubuntu 24.04, both with their own `jq`, on a host with a third one: 1.8.2 in the VM and 1.7 on the runner. What RPM and DNF say was asked for without Scud.

| Ticket | Expected | Observed |
| --- | --- | --- |
| LAUNCH-001, EXP-002 | Names with their source do not change what the host's name means. | `jq-fedora-45` and `jq-ubuntu-24.04` each read the marker of their own root, and the first one read `ID=fedora` and `VERSION_ID=45`. `command -v jq` and `jq --version` were the same before and after. |
| LAUNCH-001 | A name that is taken needs another choice. | `--as jq-ubuntu-24.04` for Fedora's `jq`: `export-name-taken`, and that command still led to Ubuntu. |
| EXP-001, REGISTRY-001 | The record is of RPM's package. | `fedora:jq`, `x86_64`, 1.8.2-5.fc45, `/usr/bin/jq`, with the environment and generation 1. `rpm --query` had the same version. |
| REGISTRY-002 | Only what the package brings is offered. | `oniguruma`: `no-entry-point`, also after somebody had put a program `/usr/bin/oniguruma` there. `findutils`: `entry-point-ambiguous` with `find` and `xargs`, which are all that `rpm --query --list` has in `/usr/bin`. `--entry xargs` made `xargs-fedora-45`, which worked. |
| LAUNCH-002, EXP-003 | Arguments, streams and interruptions are as with Ubuntu. | The same checks with the same results, exit code 7 and `SIGINT` included. |
| EXP-004, XDG-001, XDG-002 | A menu entry of Fedora's `htop`. | The name says `fedora 45`, the icon is the PNG of the package, and `desktop-file-validate` accepted it in the VM. There, GLib's `gio launch` started `scud launch` with exactly this export. A script took the place of the terminal. `scud unexport` left none of its files. |
| INTENT-003 | What needs a package is what the package manager says. | `scud why` had the same direct dependents as `dnf5 repoquery --installed --whatrequires`: 1 for `oniguruma`, 22 for `bash`, 130 for `glibc`, 14 for `filesystem`. DNF refused to remove `oniguruma` for the same reason. |
| REGISTRY-003, RETAIN-003, RETAIN-004 | A rebuild and a removal mean the same as with Ubuntu. | The new root had no `jq`: exit code 125, `export-disabled`, although Ubuntu's root and the host had one. After an installation the same command led to generation 2. The removal of the package took the command along, a copy of its file started nothing, the other two still worked, and the file in `/home` was there. |

In the VM, `jq-fedora-45` was `exp-b2528a624ba4d7d4ee6e1f479b5b630a` for UID 1100, in `env-0aed5fb75071fd9a0b2f33d11d5b4dd2`, with the file SHA-256 `fd5066e9aa7c071bd1fc876561df33d60018e3de39a077e28e6498633926e068`. It was called directly, without a terminal, through `scud launch`.

**A link that several packages share.** The review of this work found that RPM also lists files that a package does not install. Fedora's `nmap-ncat` and `netcat` both have `/usr/bin/nc` in that list, which is a link of `alternatives` to `/usr/bin/ncat` or `/usr/bin/netcat`. Up to `8f900b43`, Scud offered it for both, and an export of one would have started the other one's program after `alternatives` had changed. It is no command of either now. Seen on 2026-12-25 at `65a582ec` on [the runner](https://github.com/Astraive/Scud/actions/runs/51845846556/job/160287030474) and in [the Arch VM](https://github.com/Astraive/Scud/actions/runs/51845846556/job/160287030729), a **KVM guest**, with both packages installed and the link on each program in turn: `--entry nc` was `no-entry-point` for either package, and `ncat-fedora-45` started Ncat both times.

Fixture, in [entries.rs](../../adapters/dnf/src/entries.rs): conditions as in `(a if b)`, files that are required by their path, and a file without an owner, each with prepared answers of RPM. The script that lists the files of a package is one for both package managers now, and only the command in it differs.

## In a graphical session

[run_export.py](../export-session/run_export.py) opened a desktop entry of `scud export` in a real session on 2026-12-25, at revision `78871e73`, in [a disposable Arch VM](https://github.com/Astraive/Scud/actions/runs/51807318930/job/160164072980) under **KVM** on GitHub's runner. The session is the one of [the display rehearsals](../../docs/decisions/scud-display-001.md#the-session), with Xorg and Openbox, plus `xterm` 414 from the pinned Arch snapshot. [session.json](../export-session/session.json) has what was added. **This is Scud's own test and not the graphical M0 proof of [#8](https://github.com/Astraive/Scud/issues/8)**, which needs an approval and in which no Scud command takes part.

![The screen of the virtual machine: the editor micro in a terminal window on a grey desktop](export-session-window.png)

The picture is what QEMU's graphics card showed, SHA-256 `0831c7174be2cea56dabbc8ecbfed2f0a13c3347b42fe865d7d8f2086dea2011`.

| Ticket | Expected | Observed |
| --- | --- | --- |
| EXP-004, XDG-001 | One new entry, which names its source and target. | `scud export micro --desktop --env work` added `scud-91434760-micro.desktop` and no other launcher, with `Exec=/usr/local/bin/scud launch exp-bc45be3a47657fb7496ea481feac6a39 -- %F` and `X-Scud-Package=ubuntu:micro`. |
| EXP-004 | One visible window shows the program of the export. | A key of the session ran `gio launch` with the entry. One new window: `XTerm`, `IsViewable`, 484 by 316. Its terminal ran `scud launch` with the ID of the export, and Scud ran Podman with the job `9d5a3f3e3637096c`. The one process with that job was `/usr/bin/micro` of `micro` 2.0.13-1, in the mount namespace of Scud's root, which is `ubuntu 24.04`. 152,896 of the window's 152,944 pixels were not as before. |
| EXP-004 | It closes. | `Ctrl+Q`, the editor's own key, ended it. Window and process were gone, Podman recorded exit code 0, every pixel was as before, and the root was `stopped` again. |
| EXP-004 | An entry that opens nothing is no pass. | `/usr/bin/micro` was moved away in the root, and the key was pressed again. The terminal opened and closed by itself. The same check refused it: `0 new windows, not one`, no job and no process. The export was `disabled` then: `micro 2.0.13-1 has no /usr/bin/micro`. Fixture: a terminal without the program, another export, root, window or program, and a screen without a change are refused too. |
| EXP-004, XDG-005 | Only the entry goes. | `scud unexport` kept no file. After a restart of the machine, in a new session, every launcher was as before the export, one that Scud did not make included. Of the account's other files, only Scud's own records had changed. |
| EXP-004 | The host has the same packages. | Every row of `pacman -Qi` and pacman's log were as before the first command. The files of the account were as before the first command too, once the test had removed the environment, its kept home, its image and Scud's records. |

**Attempts that stopped before:** twice to measure the inventory of the prepared host, which is pinned now. Twice because the editor and the desktop were both black, so that too few pixels differed; the desktop is grey now. Once because Podman had recorded the end of one command twice, both times with 0. Twice at Scud's own state directory and at the home that `scud env remove` keeps, which the test had not named. None needed a change of Scud.

## A program with its own window

The same test opened a second entry on 2026-12-28, at revision `9ba51516`, in [a disposable Arch VM](https://github.com/Astraive/Scud/actions/runs/52312766336/job/161787244777) under **KVM**, in the same X11 session. Before that it checked the editor again, with the same picture as above. This is Scud's own test too, and not the graphical M0 proof.

![The screen of the virtual machine: the calculator galculator in a window of its own on a grey desktop](export-own-window.png)

The picture has the SHA-256 `a79beec87ae96708527a82cc64b0769fedbe46099ccca6e135c24422de5fd7a8`.

| Ticket | Expected | Observed |
| --- | --- | --- |
| GRANT-003, XDG-002 | Without a decision of the user there is no window. | `scud export galculator --desktop --env work`: `desktop-entry-unsupported`, and no file. With `--share display` it succeeded with the warning `display-shared`. The entry has `Terminal=false`. |
| EXP-004 | One visible window belongs to the program of the export. | A key ran `gio launch` with the entry. One new window: `Galculator`, `IsViewable`. It names process 20, which is the number that `/usr/bin/galculator` had in the container, in the mount namespace of Scud's root with `ubuntu 24.04`. `galculator` 2.1.4-1.2build2 has the program, and `scud launch` with the ID of the export had started it. 113,439 pixels in the window were not as before. |
| GRANT-003 | The root gets nothing of the session. | The program had `DISPLAY=:11177` and no `XAUTHORITY`. `/tmp/.X11-unix` of the root had only that socket, with mode 600. The session's display is `:0`. The one mount of the root was `/home`. |
| EXP-004 | Closing it leaves nothing. | `Alt+F4` closed the window. The exit code was 0, every pixel was as before, and `/tmp/.X11-unix` of the root was empty. |
| GRANT-003 | The user's own permission counts. | With `XAUTHORITY` leading nowhere, the same entry opened no window. |
| EXP-004, XDG-005 | Only the entries go. | `scud unexport` kept no file of either. After a restart every launcher was as before. Empty directories for icons stayed. After the removal of the environment and Scud's records, the account and the host's packages were as before the first command. |

**Attempts that stopped before:** one because the test asked the shell of the host for the sockets of the root, and one because it had not expected the empty directories for icons. None needed a change of Scud.

Fixtures: [display.rs](../../crates/scud-runtime/src/display.rs) has a stand-in for an X server: the cookie of another machine, server or kind is not taken, the server gets the user's cookie in both orders of bytes and the program never sees it, an open file and 300,000 bytes arrive, and the socket goes with the program. [desktop.rs](../../crates/scud-cli/tests/exports/desktop.rs): `--share` with any other word is `share-refused`, without a screen nothing is started, and the same request without the word takes the screen back.

**Not run:** Wayland and Xwayland, a desktop environment, Qt, a program of Fedora, Debian or Kali, a program that starts another one and ends, shared memory of a real X server, and graphics acceleration.

## Review record

The command `jq-ubuntu-24.04` in the VM:

| Field | Value |
| --- | --- |
| Alias | `jq-ubuntu-24.04`, `exp-a2befb5dba0159587b3302f18d0e8bb7`, user scope, UID 1100 |
| Provider | `ubuntu:jq` 1.7.1-3ubuntu0.24.04.4, amd64, `/usr/bin/jq` |
| Environment | `env-d1eec966c7fb3cb8c7e75da469ec298a`, generation 1, and generation 2 after a rebuild |
| File | `~/.local/bin/jq-ubuntu-24.04`, SHA-256 `39f32cab07cd472bdfd4b1869e988a942545f0ed3da7a8462dd565ce55165d17` |
| Invocation | A direct call without a terminal, by `scud launch` |
| Result | Exit code 0 with the arguments, 7 with `halt_error(7)`, 125 while the root had no `jq` |
| Requests | `manual`, `profile:web` and `project:shop`; APT's own reason `explicit` |

## Cleanup

The test removed its environments and with them all exports, and found none of their files left. In the VM, the desktop's own index files `mimeinfo.cache` and `intent.cache` stayed. The digests of the host's package database, keyrings and repository settings were the same as before.

## Not run

- A physical screen, a person in front of it, Wayland, sound, the menu of a desktop environment, and another terminal than `xterm`. Opening a file with an entry was seen with a script in the place of the terminal only.
- A physical computer.
- Starting in the caller's directory (LAUNCH-003). It is a change of its own.
