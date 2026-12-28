# Scud command line

This is the contract of the commands on `main`. Nothing here has been released. On a system with pacman 7, Scud reads and changes the native packages through [pacman's command line](../decisions/scud-nat-001.md). Anywhere else the package commands end with `target-not-configured`. **It has only been tested in disposable Arch systems.** `scud env` creates and removes [environments of other distributions](#environments-of-other-distributions) and touches no package of the host.

## Commands

| Command | Result |
| --- | --- |
| `scud search <package>` | Matching packages from the sources of one environment and from every approved source. |
| `scud info <package>` | Everything known about one package. |
| `scud list` | Installed packages of one environment, and what changed. |
| `scud install <package>` | What installing a package would do. It is done once you agree. |
| `scud remove <name>` | What removing a package would do. It is done once you agree. |
| `scud sources list` | Every source, whether it may be used and how old its metadata is. |
| `scud sources refresh` | Fetches the metadata of [configured sources](#sources) and, as root, the package lists for `scud update`. pacman's own lists stay as they are. |
| `scud sources approve <id>` | What trusting a configured source means. It is trusted once you agree. |
| `scud sources disable <id>`, `enable <id>` | Takes no new packages from a source, or takes them again. Installed packages stay. |
| `scud update` | What updating every package would do. It is done once you agree. |
| `scud update --all` | The same for [all your environments and the host](#updating-every-root), one after the other. |
| `scud rollback <operation>` | What [going back](#checkpoints-and-the-way-back) to the time before an update of an environment would mean. With `--yes` it is done. |
| `scud repair` | What [finishing a change](#repairing-what-a-change-left-behind) that did not end as planned would do. It is done once you agree. |
| `scud history [<operation>]` | The recorded operations. |
| `scud inspect <operation>` | One operation [without private data](#a-report-for-somebody-else). |
| `scud doctor` | [What needs attention](#what-needs-attention), and which command leads on. It changes and starts nothing. |
| `scud reconcile` | Finds out how interrupted operations ended. It changes no package. |
| `scud exec <environment> -- <program>` | Runs a [program in an environment](#programs-in-an-environment). |
| `scud why <package>` | Who asked for an installed package, and [what else keeps it](#who-asked-for-a-package). |
| `scud release <package> --for <requester>` | Takes one request back. The package stays. |
| `scud export <package>` | A [command or desktop entry](#commands-and-desktop-entries-of-the-host) of the host for a program of an environment. |
| `scud exports [<name>]` | The exports, and what is wrong with each. |
| `scud unexport <name>` | Removes an export. The package stays. |
| `scud env <command>` | [Environments of other distributions](#environments-of-other-distributions). |
| `scud settings` | The settings in effect and where each one comes from. |
| `scud --version` | The version and source revision. It needs no settings or package database. |

| Option | Meaning |
| --- | --- |
| `--env <environment>` | Use this environment, by its name or ID, never by a path. The settings file takes only an ID. |
| `--scope <system\|user>` | Look for an environment in this scope. |
| `--settings <path>` | Read this file instead of the user settings. The system settings still apply. |
| `--json` | Print one JSON result on standard output. |

A package is written `[source:][repository/]name[version]`. The version is `=`, `>=`, `<=`, `>` or `<` followed by a version in the backend's own syntax, for example `arch:jq>=1.7` or `extra/jq`. Quote `<` and `>` in a shell.

## Choosing the environment

1. The settings and flags may name an environment. Its backend has to report it, and it has to serve the source prefix if there is one.
2. If the scope disagrees with the named environment, the stronger layer counts. In the same layer it is an error.
3. Without a named environment, exactly one environment has to fit the scope and source. If nobody set a scope and no environment in system scope has the source that you named, those in user scope count. Scud refuses to guess between several.
4. If a backend does not answer, Scud reports that. It does not claim that an environment is missing or is the only one.

The default is system scope, which is the native host.

## Native packages

The environment `native` is the host's pacman. Its only source is `arch`, which stands for every repository that `/etc/pacman.conf` enables, whoever runs it. The repository is part of each result.

- **Search** matches names, provided names and descriptions, as pacman does. The name is taken literally. A match is a candidate, not a promise that it can be installed.
- **Info** needs exactly one package. If several repositories have the name, Scud lists them and picks none. A field that pacman does not know is `unknown`; pacman prints a missing size as zero, so zero is unknown too. Sizes are pacman's rounded text.
- **Which lists.** A repository whose `Usage` in `pacman.conf` leaves out searches is not looked through. Scud says so on standard error, leaves it out of the reported lists, and answers a request for exactly that repository with `missing-capability`.
- **Age of the package lists.** Both commands report when each list was published. They never refresh it: that would be the first half of a partial upgrade.
- **List** shows each package's version, architecture and native install reason. If pacman gives no reason, it is `unknown`, never `dependency`. If another program is changing packages or left pacman's lock file behind, Scud reports `backend-busy` instead of half a result.

Without a complete installed database every one of these commands ends with `backend-unavailable`, because pacman would create an empty one. pacman prints no locale-independent format for its records, so Scud runs it untranslated, in the locale C.UTF-8, and accepts only pacman 7 and replies of the expected form.

## Sources

An environment brings its own sources, such as `arch`. Others can be configured, so that Scud finds their packages before there is an environment for them. [The reasons for these rules](../decisions/scud-cat-001.md) have their own page.

```toml
schema = 1

[[sources]]
id = "ubuntu-24.04"
ecosystem = "apt"               # or "rpm"
distribution = "ubuntu"
release = "24.04"
suite = "noble"                 # only for apt
origin = "Ubuntu"               # for rpm the CPE name, such as "cpe:/o:opensuse:leap:15.6"
arch = "amd64"                  # as the distribution writes it
repositories = ["main", "universe"]
mirrors = ["https://archive.ubuntu.com/ubuntu"]
keyring = "/usr/share/keyrings/ubuntu-archive-keyring.gpg"
timeout_seconds = 300           # the default, shared by the mirrors
max_age_days = 7                # the default

[[applications]]
id = "fd"
packages = ["arch:fd", "ubuntu-24.04:fd-find"]
```

The keyring is a binary OpenPGP keyring. An `rpm` source has one repository, and its mirror is the directory that holds `repodata`. Mirrors are tried in their order, and one that hangs uses only its share of `timeout_seconds`. An ID cannot mean two sources: if the system and user settings disagree, or an environment uses that ID for another release, repository or keyring, the command ends with `source-id-reused`.

- **Approve first.** `scud sources approve <id>` shows the release, the repositories and the fingerprints of the keys. Compare them with what the distribution publishes. On a terminal it asks. Otherwise pass the revision it shows with `--policy <revision>`. The approval counts for your user and this source, until the source or its keys change.
- **Refresh.** `scud sources refresh` fetches every source that is on, two at a time. `--source <id>` names some. A failed one keeps the metadata it had, and the result is `partial` if others worked. Repeating it is safe. Without root the lists for `scud update` are left out. With `--env`, only the lists of that environment are fetched.
- **Search.** `--source <id>` (more than one is possible), `--arch <name>` and `--installed` narrow a search, and all of them have to fit. `--limit` and `--offset` cut the result into parts after that; `total` counts all of it. With `--env`, only that environment is searched. `installed` is `null` when an environment would first have to be started to say it.
- **Old or missing metadata** is a warning beside the result. No match in a source that has no current metadata is `insufficient-evidence`: the package may well exist.
- **Versions** are compared by the rules of their own source, so `ubuntu-24.04:jq>=1.7` works and `jq>=1.7` over several package systems does not.
- **Disable.** `--dry-run` shows which installed packages came from the source and what stops working. Without it, that is recorded for your user. Nothing is uninstalled, and `enable` takes it back.
- **Applications** are groups that you have checked yourself. Search results name the group. Its ID is no package and cannot be installed.

### Installing from them

`scud install <name>` takes the native package if there is one, and the plan lists the other candidates with the reason for each. `ubuntu-24.04:jq` means exactly that source, and never falls back to another. If nothing native has the name, one source that fits is chosen, and two are a question.

A chosen package goes into the [environment](#environments-of-other-distributions) of its release and CPU, and the environment's own package manager plans and installs it. The plan has the same version, and Scud compares the file's SHA-256 with the one that the source lists. With several such environments, name one with `--env`. One that needs repair is never taken. One that can reach your directories, or that trusts other keys than the source, is only taken if you name it. The result lists every environment with the reasons against it. If the environment cannot be used or does not have that version, nothing is installed anywhere: fetch its lists with `scud sources refresh --env <environment>`. The environment prefers the corrections of its release. If a chosen package needs exactly an older library, the plan is blocked with `unsatisfied-dependency`: configure the suite with the corrections, such as `noble-updates`, as a source of its own and choose from that.

A package that changes the kernel, drivers, firmware or the boot loader is no candidate for an environment, because every root uses those of the host. Scud knows the [names](../../crates/scud-core/src/placement.rs) that the distributions give to such packages, and refuses them before it starts or solves anything.

Without such an environment the answer is an incomplete preview with `environment-required`: which environment is missing, and the size of this package alone. It has no plan ID, because no package manager has worked out the rest. If Scud has an approved image for it, the answer also has a proposal: the name, the image and its size, and what the environment could reach. On a terminal Scud asks. Otherwise `--new-env <ID>` makes exactly that environment, fetches its package lists and shows the plan of the package, which needs its own approval. Accepting it twice makes one environment. [How this is decided](../decisions/scud-cat-001.md#a-new-environment).

The metadata, approvals and a record of every attempt are in `$XDG_DATA_HOME/scud/sources` (`~/.local/share` by default).

## Changing packages

`scud install`, `scud remove` and `scud update` first show a **plan**: every package that pacman would add, change or remove, the signature policy, the cost and what is in the way. `--json` also has each file with its SHA-256, and the plan ID covers those too. [How this works](../decisions/scud-nat-005.md) with pacman has its own page. A preview changes nothing and needs no root.

| Situation | Result |
| --- | --- |
| On a terminal, as root | The plan and the question whether to apply it. Anything but `y` or `yes` is a no, and nothing typed before the question counts. |
| With `--plan <ID>`, as root | Exactly the plan with this ID is applied without a question. If it is not the current plan any more, nothing changes and the answer has the new one. |
| With `--dry-run` or `--json` | Only the plan and its ID. |
| Otherwise, without a terminal or without root | The plan and its ID, and a failure: `not-approved` or `permission-denied`. A script does not go on as if the change was made. |

Beside the plan is the **way back**. For the host there is none: Scud takes no checkpoint of it, and its recovery belongs to the system itself or to its administrator. The preview and the receipt say so. For an environment, see [checkpoints](#checkpoints-and-the-way-back).

There is no option that accepts whatever plan comes up. `--wait <seconds>` says how long to wait for another package manager, 10 by default. The time to read the plan does not count. Scud never removes pacman's lock file.

With `--request <ID>`, repeating the command is safe, for example in a script that lost the connection: the second time shows what became of the first one and starts nothing. It does not matter what Scud would choose by now: the record has the command as it was typed, and the answer is the one of the first time, also when that needs repair or when nobody knows how it ended. The ID counts for exactly this command, and only as long as the environment has the same root. After a rebuild or a removal of the environment it takes a new ID. Naming another environment with `--env` asks for another operation there, and a new environment with the name of a removed one is another one.

- **Blocked plans.** Nobody chose between several providers, a dependency is missing, packages conflict, an installed package needs the one to be removed, `HoldPkg` or `IgnorePkg` protects it, a repository does not require trusted signatures, the lock of a pacman that is gone was left behind, or the system is older than its package lists. The last one would be a partial upgrade: run `scud sources refresh` and `scud update` first.
- **Unknown is not none.** pacman does not say whether a package starts a service or needs a restart, so the plan says `unknown`.
- **Removal** takes only the named package. Dependencies that nothing else needs and changed configuration files, which pacman keeps as `.pacsave`, are listed but not part of the plan.
- **Nothing to do** ends with exit code 3, and with a receipt of its own if the plan was to be applied. A package that is installed as a dependency stays one, and Scud says so.

### Updating the system

`scud sources refresh` fetches the package lists into `/var/lib/scud/lists`. It changes nothing of pacman's and installs nothing. `scud update` then plans the update of the whole system with them, in the same steps as any other change. pacman takes over exactly these lists in the run that updates the packages, and never without it. [The reasons](../decisions/scud-nat-008.md) have their own page.

- **Never a part.** `scud update` takes no package. If one package cannot be updated, the plan is blocked, says why and changes nothing.
- **Missing or old lists.** Without fetched lists, or if pacman's own are newer, the plan is blocked with `package-lists`. Fetch them again.
- **Held back.** Packages in `IgnorePkg` stay as they are. The plan shows pacman's warning for each.
- **Configuration files.** If pacman leaves a `.pacnew` or `.pacsave` file, the result has the warning `configuration-pending`, and the receipt keeps the names. Compare and merge them yourself.
- **News.** Scud does not read Arch's news. Look there for manual steps before an update.

### Updating every root

`scud update --all` goes through your environments, by their ID, and then through the host. Each has its own plan, its own approval and its own record, and the result has one complete entry for each. [The reasons](../decisions/scud-txn-006.md) have their own page.

- **Approve each.** On a terminal each root is a question. Otherwise pass `--plan <ID>` once for each root, from the preview. A root whose plan is not named is not changed.
- **Its own way back.** Each entry names [the checkpoint](#checkpoints-and-the-way-back) that was taken of this root first, or says why there is none. `--no-checkpoint` counts for all of them. An environment in which a program runs is not updated without that option, and the others are.
- **As a user** you get your environments updated, and the entry of the host has its plan and `permission-denied`. `sudo scud update --all` updates the host. It has no environments of yours: only those of the user who runs it are in the result.
- **Not one success for all.** The command only succeeds if every root was updated or had nothing to do. If something changed and something else is not as asked, it is `partial`. `not-every-root` names the roots.
- **Interrupted.** The first `Ctrl+C` lets the change that has begun come to its end, and the rest is `not-started`, also a root that is still being planned or downloads its packages. A second one ends Scud. With `--request <ID>`, the same command goes on with the roots that are left.
- **Old lists.** Each entry has the dates of the package lists that it used. Nothing is fetched: run `scud sources refresh` first, with `--env` for an environment.
- `--env` and `--scope` do not go with it.

### Records

Each change is recorded in `/var/lib/scud/operations` before pacman starts. Its **receipt** has the plan, the approval, the evidence for each file, what pacman reported and what Scud found afterwards. What it found decides the outcome:

| Outcome | Meaning |
| --- | --- |
| `succeeded` | Exactly the planned changes were found, and Scud saw pacman end. |
| `unchanged` | Nothing had to change, and pacman was not started. |
| `not-applied` | Nothing changed. |
| `needs-repair` | Something else than the plan was found, a script, a hook or another step failed, or nothing shows that all of them have finished. |
| none | Nobody has looked yet, for example after a power failure. No other change starts in the same environment before `scud reconcile`. |

`scud history <operation>` also shows the states that it went through, with the time and who answers for each: `planned`, `verified`, `applied`, `reconciled`, and `finalized` or `repair-required`. [What they mean](../decisions/scud-txn-001.md) has its own page.

pacman logs the end of a transaction before it runs its last hooks, which for example build the image that the system boots from. If Scud was interrupted, only that log is left, so `scud reconcile` answers `needs-repair` even when every package is as planned. It names the hooks that were started.

### Repairing what a change left behind

`scud repair` finishes what an operation with the outcome `needs-repair` has left, with the package manager of the same root. With `--env <environment>` it is about an environment, otherwise about the host. [How this works](../decisions/scud-txn-002.md) has its own page.

```sh
scud reconcile         # after an interruption: what became of it
scud repair            # what a repair would do
sudo scud repair       # the same, with the question whether to do it
```

- **It is a change like any other**, with a plan, an approval and a receipt. The preview and the receipt name the operations that it finishes.
- **What it does.** On Arch and in Fedora it installs the packages of these operations again, with their scripts and hooks, and makes the rest of an interrupted update or the installation that somebody had asked for. A package that pacman lost on the way is installed again too, and so is one that was to take the place of another. In Ubuntu, Debian and Kali, dpkg knows how far it came, so only what is incomplete or damaged is done again, and `scud update` makes the rest.
- **Nothing left to do** ends with exit code 3, so repeating it is safe. A repair that is interrupted is repaired in the same way.
- **What it never does.** It removes no lock, overwrites no file, removes no package to make others fit, and repairs neither a damaged package database nor a boot loader. If something like that is in the way, nothing changes, and the answer names it and a way on.
- **pacman's lock after a power failure.** Scud blocks the plan with `lock-left-behind` and leaves the file where it is. Make sure that no package manager runs, delete it, and repeat the command.
- **An Arch machine that does not start any more.** While pacman updates the kernel, there is none in `/boot`. If the power fails then, start a rescue system, change into the installed one with `arch-chroot`, and run these commands there.
- **Repeating an interrupted installation** in Ubuntu, Debian and Kali is still up to you if its package had not had its turn: a repair completes what was begun, and says so.
- **An interrupted removal.** If the package is still there, a repair installs it again, so that it is whole. If it is gone and pacman was stopped in its last hook, or RPM in its last script, no repair can run the rest. The operation stays open, also if the repair finishes others, and the answer says how you can end it, with one more installation and removal of the package.

### A report for somebody else

`scud inspect <operation>` shows what is needed to understand an operation: versions, the plan, the states with their times, the outcome, the checkpoint and whether it is still there, and what `scud doctor` finds for this root. Names that people gave, users, paths, request IDs, addresses and everything that scripts printed are left out, and it says how many of each. The names and versions of packages stay in it, so read it before you pass it on. Scud sends nothing.

`--messages` adds the text of the package manager and its scripts. Home directories, shared directories, your name and all of an address but its host are replaced. Scripts can print anything, so this can still have something private in it. [How this is decided](../decisions/scud-txn-007.md#scud-inspect).

## What needs attention

`scud doctor` looks at Scud's records, the host's pacman, what Podman says about the current root and the checkpoints of each environment, and the room for all of them. It names each cause once, with the command that leads on. It changes nothing, takes no lock and starts no root, so it says nothing about the inside of one. [All findings](../decisions/scud-txn-007.md#scud-doctor) have their own table.

If something could not be looked at, that is a finding with `examined: false`, and the command ends with `insufficient-evidence` and exit code 7. With findings alone, the exit code is 0. It only answers that nothing needs attention if it has looked at everything.

It never tells you to delete pacman's lock without first finding out whether a program has it open.

## Record of installed packages

`scud list` keeps the last complete observation in `$XDG_STATE_HOME/scud/inventory/native.json` (`~/.local/state` by default). It changes nothing of pacman's.

- The **generation** counts the different inventories that Scud has seen. The same packages keep their generation and only get a new date.
- **Changes** are the differences from the generation before. The cause is `operation` if a recorded operation made exactly this change, and `external` otherwise. Every package is `unmanaged`: Scud never removes one on its own.
- If pacman cannot be read, `scud list` fails with exit code 7 and still prints the last observation, dated and marked as not current. In JSON, `current` is `false`. Without a record it prints no packages.
- If the record cannot be used, the current packages are listed all the same, with the warning `inventory-record-unusable`.
- A file in an older format is upgraded when it is next written. The old contents stay in `native.json.format-1`; copy them back to undo the upgrade. Scud does not write to a file of a newer format.

## Environments of other distributions

An environment is a root of another distribution in a container of the user. Scud can create, look after and remove roots of Ubuntu 24.04, [Debian 13](../decisions/scud-debian-001.md), [Fedora 45](../decisions/scud-rpm-001.md) and [Kali 2026.4](../decisions/scud-rolling-001.md) in rootless Podman, on x86_64. It can also [run programs](#programs-in-an-environment) and [change packages](#packages-in-an-environment) in them. How this works: [the runtime](../decisions/scud-runtime-001.md), [the way to a root](../decisions/scud-root-003.md) and [the record](../decisions/scud-root-001.md).

| Command | Result |
| --- | --- |
| `scud env doctor` | Whether this machine can hold environments, with everything that is missing. It changes no setting. With `--cycle` it also creates a container from an approved image, looks at it and removes it. |
| `scud env create <name> --distro ubuntu --release 24.04` | A new environment from the approved image. The others are `debian` with `13`, `fedora` with `45` and `kali` with `2026.4`. With `--share`, see [below](#what-an-environment-can-reach). |
| `scud env list` | Every environment and what its root is doing, and with `--json` also its storage and who owns that. |
| `scud env inspect <environment>` | One environment with all its generations. |
| `scud env enter <environment>` | A shell in the environment. It needs a terminal. |
| `scud env rebuild <environment>` | A new root from the approved image as the next generation. `/home` stays, and so does the old root until the environment is removed. The new root shares the same directories. With `--private` it shares none. |
| `scud env checkpoint <environment>` | Keeps the root as it is now, to [go back to it](#checkpoints-and-the-way-back) later. `--remove <id>` removes one. |
| `scud env rename <environment> <name>` | Another name. The ID stays. |
| `scud env remove <environment>` | What a removal would take away. With `--yes` it is removed. A root that somebody uses, that runs or that is paused is not. |

- An environment is named by its name or its ID, not with `--env`. `--scope` chooses between a name in user scope and the same one in system scope. Scud changes user scope only.
- `--generation <number>` makes `rebuild`, `checkpoint`, `rename` and `remove` go on only if that is still the current generation.
- `--request <id>` makes `create` and `rebuild` safe to repeat: the same ID never builds a second root. A repeated request ends with `unchanged`.
- What Scud recorded and what the runtime says right now are two things. The state `ready` is recorded; `stopped`, `running`, `paused`, `missing` and `unknown` are what Podman says about the root. Looking never starts one.
- `/home` is a Podman volume that Scud never removes together with a root. `scud env list` keeps showing it after a removal; `podman volume rm` deletes it.
- A command that was killed leaves an environment that is `provisioning` and cannot be used. The next `create`, `rebuild` or `remove` cleans it up.
- The record is `$XDG_DATA_HOME/scud/environments/registry.json` (`~/.local/share` by default). One in the older format 1 is upgraded when it is next written, and stays beside it as `registry.json.format-1`. An older Scud refuses the new format, because it would lose the checkpoints in it.

### What an environment can reach

By itself, an environment sees nothing of your files. `--share` adds one thing, and [the complete table](../decisions/scud-grant-001.md) says what each one means.

```sh
scud env create work --distro debian --release 13 --share project=/home/me/app
```

- This only shows what the environment could reach. With `--yes` it is created with exactly that.
- The directory is at `/projects/app` in the environment. Programs in it read, change and delete your files there. With `project:ro=<directory>` they only read.
- `home`, `display`, `sound`, `network` and `devices` are words that Scud knows and refuses with `share-refused` (only [one export](#commands-and-desktop-entries-of-the-host) can have the display), and so are your whole home, its hidden directories, the places of the running system such as `/run`, and a directory inside of another shared one. Nothing else is shared in their place.
- If something else is at the place of a shared directory later, such as a symbolic link, the environment does not start, with `share-refused`. Put the directory back, or use `scud env rebuild --private`.
- `scud env inspect` shows the table at any time.
- An environment is no virtual machine. Its programs run on the kernel of your machine, as you.

### Programs in an environment

`scud exec work -- jq .name` runs `jq` in the environment `work`. The program gets its arguments exactly as they are, runs as root of the environment, which is you outside, and starts in `/home`, or in the same place as you if you are in a [directory that you share](#what-an-environment-can-reach). If that directory was replaced since the root was started, the program does not start, with `directory-replaced`. It gets none of your environment variables. If the root does not run, it is started, and stopped again when nobody needs it any more. [How that is decided](../decisions/scud-root-004.md).

- Standard input, output and errors are the program's own. Scud writes nothing into them.
- The exit code is the program's own. If Scud could not start it, the code is 127 when there is no such program and 125 for every other reason, and the message names the reason. With `--json`, that message is a result on standard output. After the program has started there is none.
- The program gets a terminal only with `--tty`. Without it, and if your input is a terminal, it reads nothing and cannot wait for you.
- An interruption with `SIGINT`, `SIGTERM` or `SIGHUP` goes to the program and everything that it started. What is still there after 5 seconds gets `SIGTERM`, and after 5 more `SIGKILL`. Other programs in the same environment go on. The exit code is a failure then: 130 for `SIGINT` with Podman 6.2, but 1 with Podman 4.9. Scud returns in any case, and says on standard error if a program may have [escaped this](../decisions/scud-root-004.md#interruptions).
- If Scud itself is killed, the program goes on and keeps the root running. The next `scud exec` stops the root once it is not needed.

### Packages in an environment

`search`, `info`, `list`, `install`, `remove`, `update` and `sources refresh` do the same with `--env <environment>` as without it, but with the package manager of that environment: [APT and dpkg](../decisions/scud-root-005.md) in Ubuntu, Debian and Kali, [DNF 5 and RPM](../decisions/scud-rpm-001.md) in Fedora.

- They need no root. The records are in `$XDG_DATA_HOME/scud/operations`, and `scud history` and `scud reconcile` include them.
- A new environment has no package lists. `scud sources refresh --env <environment>` gets them, in the environment itself.
- A repository is a suite, such as `noble-updates/jq`, and in Fedora the ID of the repository, such as `updates/jq`.
- A preview of an installation or update in Fedora already downloads the packages into the cache of the environment, because DNF cannot store its plan without them. It installs nothing.
- Fedora's versions have the epoch, as in `vim-minimal=2:9.2.1514-1.fc45`. Without it, that is another version.
- A kernel, a driver, firmware or a boot loader is refused with `host-only`, because an environment runs on the [kernel of the host](../decisions/scud-grant-001.md#packages-that-belong-to-the-host).
- A plan is blocked if a repository is not one of the approved ones or the package manager is configured to look elsewhere, a package list is not the one that its release names, Kali's archive has moved on from the approved snapshot, a hold stands in the way, a package is only partly installed, or a removal would take others with it.
- A removal keeps configuration files and dependencies, and says which.
- `scud update` never removes a package. It says what it leaves alone.
- After a change that did not end well the environment is `needs-repair` and starts nothing. `scud reconcile` looks again and makes it usable once every package is complete and, in Fedora, DNF's last transaction has ended. Until then there are three ways: [`scud repair --env <environment>`](#repairing-what-a-change-left-behind) finishes the change, `scud rollback` goes back to [the checkpoint](#checkpoints-and-the-way-back) of an update, and `scud env rebuild` makes a new root, which has no packages of the old one but the same `/home`.

### Checkpoints and the way back

Before `scud update` changes an environment, Scud keeps its root as a **checkpoint**. `scud rollback` goes back to it. [How this works](../decisions/scud-txn-003.md) has its own page.

```sh
scud rollback 20261225T120000Z-1        # what it would mean
scud rollback 20261225T120000Z-1 --yes  # do it
```

- **What is in it.** The whole root with its packages and settings, also what is in `/root`. `/home` and shared directories are not in it. The preview of the update says so, and how much room it takes.
- **No program may run.** The checkpoint ends the root for a moment. If a program runs in it, there is too little room, or Scud could not use the root again as it is, nothing is updated, with `checkpoint-failed`. `scud update --no-checkpoint` goes on without a way back, and the receipt says that.
- **How many.** Of those before updates, the newest stays. One from `scud env checkpoint` stays until you remove it or the environment. One that a root was made from cannot be removed as long as Podman has that root. `scud env list` shows the room that all of them take.
- **Before other changes** Scud takes none by itself. Take one with `scud env checkpoint <environment>`, and go back to it with `scud rollback <its ID>`.
- **Going back** makes a new root from the checkpoint, as the next generation, and looks at it before it takes the place of the old one. If something is wrong, the current root stays. This also works when the environment needs repair or Podman has lost its root. An operation that nobody has looked at yet needs `scud reconcile` first.
- **What does not go back.** `/home` and shared directories stay exactly as they are, also a database there that a newer program has converted. Files elsewhere in the root that are newer than the checkpoint are only in the old root, which stays until the environment is removed. The preview names it, every package that would differ, and every later operation whose effect would be lost.
- **Exports and requests** are compared with the new root. An export whose program is gone starts nothing, and nothing is installed by itself.
- `--generation` and `--request` work as with `scud env rebuild`.
- **It is no backup.** It is on the same disk and in the same Podman. `podman image prune --all` deletes checkpoints that no root was made from. `scud doctor` finds that.

### Who asked for a package

A package manager knows only whether somebody asked for a package. Scud also keeps **who**, once for each requester, package and environment, in `intents.json` beside the operations. [The reasons](../decisions/scud-exp-001.md) have their own page.

- `scud install` records a request of `manual`. `--for profile:<name>` or `--for project:<name>` records that one instead. Asking again is still one request. Asking for a package that is there already changes only the record.
- `scud why <package>` shows the requests, the operation that installed the package, everything installed that needs it, nearest first, and its exports. A requester is always an exact name: Scud never guesses that a package belongs to a profile. If the package manager cannot say what needs it, the answer is `null` and not an empty list.
- `scud release <package> --for <requester>` takes back one request and shows what still keeps the package. It never removes anything, also when nothing is left. `--dry-run` only shows it.
- `scud remove <package>` speaks for `manual`, or for the requester that `--for` names. Its plan lists every request for the package, and is blocked as long as somebody else has one.
- A package that was removed without Scud keeps its requests, which show since when it is missing. Nothing installs it again by itself. One that was installed without Scud has no request, and Scud does not give it up.
- The plan of a removal also names the exports that go with it and the data that stays: configuration files, whose deletion would be another decision, and `/home`, for which nobody recorded an owner and which Scud therefore never offers to delete.

### Commands and desktop entries of the host

`scud export jq --env work` writes `~/.local/bin/jq-ubuntu-24.04`, which starts exactly that program of exactly that environment. Nothing is exported by itself. [How this works](../decisions/scud-exp-001.md) has its own page.

- **Which program.** The package has to be installed. This works in every environment. If it has several commands, the one with its own name is meant, or name one with `--entry`. A package without a command is `no-entry-point`. `--dry-run` shows the result and writes nothing.
- **Names.** The name says where the program is from. `--as <name>` gives another one, and one name has one program: a second request for it is refused. A file that Scud did not write is never replaced. A name that hides a command which your shell finds now needs `--override`. This holds for that user only, and `scud unexport` brings the other command back. The ID of a desktop entry in one of the directories of `XDG_DATA_DIRS` is always refused, because the new entry would replace that program in the menu and for its file types.
- **Starting.** The file calls `scud launch` with its ID and all arguments as they are, and [the rules for programs](#programs-in-an-environment) hold, with a terminal if you have one. The program starts in `/home` of the environment, or in the same place as you if you are in a [directory that you share](#what-an-environment-can-reach), and sees no other file of the host. So `jq-ubuntu-24.04 . data.json` works there, and a complete path of the host does not. Scud looks up the record each time. If the environment, the package or the program is gone, or the environment needs repair, nothing starts, the message says why, and the exit code is 125. Another program of the same name is never taken instead.
- **After changes.** An update or a rebuild keeps the export as long as the package has that program. `scud remove` and `scud env remove` retire the exports they affect. A failed removal keeps them.
- **`scud exports`** compares each file with the record and starts nothing. A missing file can be written again with `--repair`. A file that somebody changed, or replaced with a link or a directory, stays as it is, here and when its export is retired. The result then names it.
- **Together with an installation.** `scud install <package> --export` (and `--as <name>`) exports afterwards. If the name is not free, the package stays, the export waits as `pending` and the result is `partial`. `scud export <package> --as <other name>` finishes it without another installation.
- **`--desktop`** makes a menu entry from a desktop file of the package, with a PNG icon if it has one. A program that opens a window of its own needs `--share display`. All others open in a terminal of the host, so there has to be one that your desktop knows. If the window closes at once, `scud exports <name>` shows whether the program is gone, and `scud launch <ID>` in a terminal repeats the message. It passes on a file that you open with it, but under a path of the host, which the program does not have.
- **`--share display`** gives this one export your screen while its program runs, for a command as well. Without it, the desktop file of a program with a window is `desktop-entry-unsupported`. It needs an X11 server on this machine, and [under X11](../decisions/scud-exp-001.md#programs-with-windows) every program in that environment can then also see your other windows and your keys, and type and click in those windows, a terminal of yours included. So it can do whatever you can do on this machine, which the warning `display-shared` says. If there is no such server, nothing starts, with `display-unavailable`. The same request without `--share` takes the screen back. No other word is accepted here. Sound and graphics acceleration are not supported.
- **Default programs.** An entry never becomes the default for a file type by itself. `scud exports <name> --default-for <type>` shows the current choice and asks, or takes `--yes`. Retiring the entry takes back exactly that choice, unless you have made another one since. An entry that is gone never comes back as a default. If `mimeapps.list` is a link, the file behind it is changed.

The files belong to you: `~/.local/bin`, `$XDG_DATA_HOME/applications` and `$XDG_DATA_HOME/icons/hicolor`. The record is `$XDG_DATA_HOME/scud/exports`.

## Settings

Scud reads `/etc/scud/settings.toml`, then `$XDG_CONFIG_HOME/scud/settings.toml` (`~/.config` by default). Flags come last. A missing file is fine. A file that is unreadable, has an unknown key or uses another schema version stops the command.

```toml
schema = 1
scope = "user"
environment = "native"

[policy]
allowed_sources = ["arch"]
```

For `scope` and `environment` the strongest layer wins: flags, then user, then system, then the default. `policy.allowed_sources` works the other way: each file can only narrow it. A source is permitted when every file that has a list includes it, so a user file cannot widen the system policy. [`[[sources]]` and `[[applications]]`](#sources) of both files count together.

## JSON output

`--json` prints one object that follows [`result-envelope.schema.json`](../../schemas/result-envelope.schema.json), for failures too. Progress goes to standard error. Match on `status` and on a diagnostic's `code`; `message` is for people and may change. Field names are camelCase and values are kebab-case. `versionRaw` is the backend's own text.

| Code | Meaning |
| --- | --- |
| `invalid-arguments` | Unknown command or flag, or a missing or wrong value. |
| `invalid-identifier` | `--env` is neither a name nor an ID, `--for` is no requester, or `--as` cannot be a file name. |
| `invalid-selector` | The package is malformed. |
| `settings-unreadable` | A settings file cannot be read. |
| `settings-invalid` | A settings file is malformed or has an unknown key. |
| `settings-unsupported-schema` | A settings file uses another schema version. |
| `source-conflict` | The environment does not serve the requested source. |
| `scope-conflict` | The environment and the scope disagree. |
| `source-refused` | `policy.allowed_sources` excludes the source. |
| `source-id-reused` | Two definitions use one source ID. |
| `unknown-source` | No such source is configured. |
| `source-not-approved` | Nobody approved this source yet. |
| `source-policy-changed` | The source or its keys changed since the approval, or `--policy` names another revision. |
| `source-disabled` | The user disabled this source. |
| `source-signature-invalid` | No key of this source has a valid signature on the metadata. |
| `source-wrong-release` | The metadata is of another origin or release, or has only packages for other architectures. |
| `source-metadata-expired` | The metadata says itself that it is too old. |
| `source-metadata-not-yet-valid` | The metadata is dated later than this machine's clock says. |
| `source-mirror-lags` | The mirror has older metadata than Scud already had from the same release and keys. |
| `source-metadata-incomplete` | A file is not the one that the signed metadata names, or cannot be read completely. |
| `source-identity-collision` | The metadata has two different files for one package. |
| `source-unavailable` | The metadata could not be fetched, or there is none. |
| `source-timeout` | The source did not answer in its time. |
| `source-busy` | Another Scud process is fetching this source. |
| `source-record-unusable` | A file or program that Scud needs for sources cannot be used. |
| `source-metadata-old` | Warning: the result comes from metadata that a later attempt could not replace, or that is too old. |
| `insufficient-evidence` | There was no match, but a source could not say whether it has the package. From `scud doctor`: something could not be looked at. |
| `version-incomparable` | A version without a source, over several package systems. |
| `no-eligible-candidate` | Sources have the package, and none of the candidates may be used. The message has the reason for each. |
| `candidate-mismatch` | The environment's package manager would install another file than the one that the chosen source lists. |
| `environment-required` | The package needs an environment of its distribution, and none fits. The message has the reasons against each that there is. |
| `application-no-package` | The name is an application. The message names its packages. |
| `target-not-configured` | No such environment. |
| `target-ambiguous` | More than one environment fits. |
| `package-not-found` | None of the package lists that were looked through has the package. A list that is `missing` was not. |
| `package-ambiguous` | More than one package fits. The message names them. |
| `missing-capability` | The backend cannot do this in that environment. |
| `target-of-another-owner` | The environment belongs to another user or runtime. |
| `stale-generation` | Another generation is the current one now. |
| `environment-not-ready` | The state of the environment does not allow this. |
| `checkpoint-failed` | The environment could not be kept before its update, so nothing was changed. The message has the reason. |
| `checkpoint-refused` | The same for `scud env checkpoint`. |
| `no-checkpoint` | Nothing was kept before this operation. The message has the reason and what is possible instead. |
| `rollback-of-host` | The operation changed the host, which Scud cannot take back. |
| `checkpoint-gone` | There was a checkpoint, and it was removed or a newer one took its place. |
| `checkpoint-unfinished` | The command that took it was interrupted. Any later command removes it. |
| `checkpoint-missing` | The record has the checkpoint, but Podman does not. |
| `checkpoint-in-use` | A root was made from this checkpoint and needs it. |
| `root-missing` | The record has the root, but Podman does not. |
| `terminal-required` | This needs a terminal for input and output. |
| `display-unavailable` | The program of an export has your screen, and there is no X11 screen on this machine for it now, or the environment has no place for its socket. |
| `command-not-found` | The root has no such program. |
| `environment-name-taken` | The name belongs to another environment or would look like something else. |
| `environment-busy` | Another Scud command works on the environment. |
| `environment-record-unusable` | The record of environments cannot be read or written. |
| `storage-already-owned` | The record gives one storage item to two environments. |
| `request-already-used` | The request ID was used for something else, for an older generation of the environment or for one that was removed, or that request failed. Use a new ID. |
| `image-not-approved` | There is no approved image for this distribution, release and architecture. |
| `share-refused` | A share cannot be given as it was asked for. The message has every reason. Nothing was created. |
| `directory-replaced` | The directory that you are in was replaced while the environment's root runs, which still has the old one. Nothing was started. |
| `image-mismatch` | Podman has something else than the approved image. |
| `guest-mismatch` | The root is another system than the approved one, or uses other repositories. |
| `runtime-failed` | Podman ended with an error, or its settings give containers something of the host. |
| `cleanup-failed` | Warning: an unfinished root or checkpoint of an environment, or a checkpoint that an update has replaced, could not be removed yet. |
| `runtime-…`, `storage-…`, `user-namespace-unavailable`, `id-mapping-too-small`, `cgroups-unqualified`, `oci-runtime-unqualified`, `architecture-unqualified` | [What the machine lacks](../decisions/scud-runtime-001.md#what-a-machine-needs) |
| `package-not-installed` | The environment does not have the package, so nothing can keep or export it. |
| `intent-unknown` | This requester did not ask for the package there. |
| `export-unknown` | There is no such export. |
| `export-name-taken` | The name belongs to another export. The message names it. |
| `export-file-exists` | There is a file with this name that Scud did not write. |
| `export-would-shadow` | Your shell finds another command with this name, which `--override` hides, or the system has a desktop entry with this ID. |
| `export-pending` | The package is installed, and its export waits for a free name or another choice. |
| `export-disabled` | The program of the export is not there any more. Nothing was started. |
| `display-shared` | Warning: what a program of the environment can do on your screen while this export runs. |
| `export-not-on-path` | Warning: your shell does not look for commands where the export is. |
| `export-files-unusable` | The record or a file of an export cannot be read or written. |
| `no-entry-point` | The package has no such command or desktop file. |
| `entry-point-ambiguous` | The package has several. The message names them for `--entry`. |
| `desktop-entry-unsupported` | The desktop file needs something that Scud does not know or that the export did not get, such as your screen. The message says what. |
| `backend-unavailable` | The package authority could not be reached, or a file could not be downloaded. Nothing was changed. |
| `no-space-left` | There is no room for the change. Nothing was changed. |
| `package-database-damaged` | The records of some packages in the package manager's own database are incomplete. The message names them. |
| `backend-busy` | Another package manager or Scud holds the lock. Nothing was changed. |
| `permission-denied` | The backend refused access, or the change needs root. |
| `stale-plan` | The approved plan is not the current one. The message names what changed, and the payload has the current plan. |
| `environment-unfit` | The named environment is the wrong place for the package, or needs repair. The message has every reason. |
| `stale-proposal` | This is not the environment that Scud would make now. Look at the proposal again. |
| `host-only` | The package is a kernel, a driver, firmware or a part of the boot process. Those belong to the host. |
| `plan-blocked` | Something in the plan has to be settled first. |
| `not-approved` | The answer was no, or nobody could be asked. With `--all`, the plan of this root was not named. |
| `not-started` | Scud was interrupted before the change of this root began. Nothing changed there. |
| `not-every-root` | Some roots are not as asked. The message names them with their reasons. |
| `not-applied` | Nothing changed, although pacman reported a success or was started. |
| `needs-repair` | The packages are not as planned, or it is not known whether every script and hook has finished. |
| `operation-unresolved` | The outcome of an operation is not known. Run `scud reconcile`. Together with `journal-unusable`: the change was made, and only its record could not be written. |
| `unknown-operation` | There is no such operation. |
| `journal-unusable` | The record of operations cannot be read or written. Alone, it means that nothing was started. |
| `verification-failed` | An artifact or signature did not verify. |
| `partial-change` | Only part of a change was made. |
| `configuration-pending` | Warning: the change is made, and somebody has to compare configuration files. |
| `inventory-record-unusable` | Warning: one of Scud's own records could not be read or written. |
| `unknown-backend-state` | The backend reported something Scud does not know. The outcome is uncertain. |

`retry` is `never` (change the request first), `safe` (nothing was changed) or `after-reconcile` (look at the environment first).

## Exit codes

| Exit code | Status | Meaning |
| --- | --- | --- |
| 0 | `success` | The command did what was asked. A search without a match is a success. |
| 2 | `rejected` | Scud refused the request, settings or target. Nothing changed. |
| 3 | `unchanged` | The backend confirmed that nothing had to change. |
| 4 | `unauthorized` | A policy or the backend's permissions do not allow the request. |
| 5 | `verification-failed` | An artifact or signature did not verify. |
| 6 | `partial` | Some changes were made and some were not. Reconcile before retrying. |
| 7 | `failed` | The backend was unavailable, failed or reported a state Scud does not know. |

`scud exec`, `scud env enter` and exported programs have the [exit code of the program](#programs-in-an-environment) instead. Any other code means that the outcome is not known. `scud env create`, `scud env rebuild` and `scud rollback` end with 3 when an earlier command had carried out the same request.
