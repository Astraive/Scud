# Scud Changelog

## Unreleased

- Established the repository and published the initial design documentation.
- Added a [walkthrough](docs/try-scud.md), and the README says what works and what does not.
- Recorded the approved command-line run of the proof with existing tools: an Arch host started the `jq` of an Ubuntu guest, and its own packages stayed the same. No Scud command took part.
- Recorded the approved graphical run of the same proof: a calculator of the Ubuntu guest opened one window in a session of the Arch host and closed normally. The host was a virtual machine without a physical screen, and no Scud command took part.
- An independent AI agent decided the [M0 gate](docs/decisions/scud-qa-m0.md) as passed: existing tools can start commands and windows of another distribution while the host keeps its own packages. This is no claim about Scud.
- Added the Rust workspace with a read-only `scud` command line, versioned settings and JSON results.
- Added `scud search`, `scud info` and `scud list` for the native packages of an Arch system, read through pacman 7 without changing anything. `scud list` keeps a dated record and shows what changed outside Scud.
- Added `scud env`, which checks whether a machine can hold environments of other distributions, and creates, rebuilds, renames and removes Ubuntu 24.04 environments in rootless Podman 4.9 or 6.2.
- Added `scud install` and `scud remove` for native packages. They show pacman's exact plan, apply it only after an approval of that plan, and check the result. After an interruption they never claim a success that nobody saw. `scud history` and `scud reconcile` show and settle recorded operations.
- Added `scud sources refresh` and `scud update`. An update is one plan for the whole system, from package lists that are kept apart from pacman's until pacman makes the update. A part of an update is always refused.
- Added `scud exec` and `scud env enter`, which run programs in an environment with their own streams, exit code and signals. The root runs only as long as somebody uses it.
- Added packages in environments: with `--env`, the package commands use the environment's own APT and dpkg, apply exactly the plan that was shown, and never touch the host's packages.
- Added Debian 13, Fedora 45 and Kali 2026.4 environments. Each uses only its own distribution's repositories and keys. Fedora's packages are changed through its own DNF 5 and RPM.
- Added `scud env create --share project=<directory>`. It first shows everything that the environment could reach. A whole home, a display, sound and devices are refused.
- Kernels, drivers, firmware and boot loaders are refused in environments, because they belong to the host.
- Added sources of other distributions. After an approval of their keys, `scud sources refresh` fetches the signed package lists of Debian-style and RPM repositories. `scud search` and `scud info` then show their packages beside the native ones, each with its own source, version and age. `scud install` keeps native packages first, never replaces an explicit source, installs a chosen package with the package manager of the environment that has its distribution, and shows what is missing if there is none.
- Each recorded operation has a history of its states. `--request <ID>` makes a change repeatable: the second time shows what became of the first.
- A change that is repeated with `--request` after its environment was removed ends with `request-already-used` and says that it takes a new request ID, also with the old name or ID after `--env`. It was `target-not-configured`.
- A package list that APT's option `APT::Sources::With` adds under a name, or as its own value, makes a root unapproved as well.
- Programs of an environment start in the directory of the caller if it is in a shared one.
- An installation from a configured source compares every environment with what the package needs and gives the reasons. If none fits, it proposes a new one, which `--new-env` or a yes makes.
- Added a record of who asked for a package. `scud why` shows every request and everything else that keeps a package, and `scud release` takes one request back without removing anything.
- Added `scud export`, which makes a command or a menu entry on the host for one program of one environment. It never replaces a file, a command or a menu entry of somebody else, and never starts another program than the recorded one. `scud exports` shows what is wrong with each, and removing the package or the environment removes them.
- `scud export` and `scud why` work for Fedora environments too, with what RPM says about the files and the requirements of each package.
- Fedora's image comes from Fedora's own registry now, with the same digest. The copy on `quay.io` is deleted after a day, so no new Fedora environment could be made.
- An approved plan for a Fedora environment is no longer refused as out of date only because DNF listed its repositories in another order.
- Added `scud update --all`, which updates all environments of the user and then the host. Each has its own plan, approval and record, and the command only succeeds if every one of them did. An interruption lets the change that has begun come to its end.
- Plans have the dates of the package lists that they were made from.
- An operation without a known outcome blocks changes in its own environment only.
- Added `scud doctor`, which names what needs attention, also a checkpoint that Podman has lost, and the command that leads on, and says so if it could not look at something. It changes and starts nothing.
- Added `scud inspect`, which shows one operation and what became of its checkpoint, without names, paths, addresses and other private data, for somebody else to read.
- `scud update` keeps the root of an environment as a checkpoint before it changes anything, and `scud rollback <operation>` goes back to it in a new root. With `--all`, each environment has its own, and `--no-checkpoint` counts for all of them. `/home` and shared directories are not in it and stay as they are. `scud env checkpoint` takes one at any other time. For the host Scud has none and says so.
- `scud env doctor` reports a Podman that starts containers with something other than `crun` or `runc`, because no root was tested with it.
- **Changed:** `scud update` of an environment is refused while a program runs in it, because the checkpoint needs a root at rest. `--no-checkpoint` updates as before, without a way back.
- The record of environments has a new format. The old file is kept as `registry.json.format-1`, and an older Scud refuses the new one.
- `scud reconcile` can close an operation whose environment was rebuilt or removed before anybody looked at it, and until then it blocks nothing.
- Added `scud repair`, which finishes what an interrupted or failed change left behind, for the host with pacman and for an environment with its own package manager. It shows its plan first, names the operations that it finishes and those that stay open, and never removes a lock, overwrites a file or forces anything. `scud doctor` names it as the way on.
- In Fedora, a removal whose last script nobody saw finish stays open until its package is back, as on Arch, and the plan of a repair names scripts that do not run again.
- A full disk, a lost network and a power failure end with what really happened: the message has the cause if the package manager named one, a missing download changes nothing, and a change whose record cannot be written stays open until `scud reconcile` has looked.
- **Changed:** a change that pacman had begun is `needs-repair` if nobody saw its end, also if no package differs yet. It used to be `not-applied` while a hook before the first package was running, or when such a hook made pacman give up. The same goes for dpkg after a script that failed.
- `scud export --share display` gives one command or menu entry the user's X11 screen while its program runs, so that programs with windows can be exported. The environment itself gets nothing, and Scud says what X11 lets every program in it see and do meanwhile, which includes typing and clicking in your other windows.
- `scud repair` installs a package again if one of its files is missing altogether in Ubuntu, Debian or Kali, and still ignores what the image left out on purpose. In Fedora, a removal that somebody has repeated and finished with DNF alone is no open operation any more, and an answer names the script that has failed. On Arch, the plan names a `post_install` that may not have run.
- An approved plan for a Fedora environment is no longer refused as out of date only because DNF listed the same packages in another order.
- `scud inspect --messages` also replaces the user and the path of addresses without `://`, such as `git@host:path`.

No software releases have shipped.
