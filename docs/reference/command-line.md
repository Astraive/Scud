# Scud command line

This is the contract of the read-only commands on `main`. Nothing here has been released. On a system with pacman 7, `search`, `info` and `list` read the native packages through [pacman's command line](../decisions/scud-nat-001.md). Anywhere else they end with `target-not-configured`. Nothing can install, change or remove a package yet.

## Commands

| Command | Result |
| --- | --- |
| `scud search <package>` | Matching packages from the sources of one environment. |
| `scud info <package>` | Everything known about one package. |
| `scud list` | Installed packages of one environment, and what changed. |
| `scud settings` | The settings in effect and where each one comes from. |
| `scud --version` | The version and source revision. It needs no settings or package database. |

| Option | Meaning |
| --- | --- |
| `--env <id>` | Use this environment. It takes an environment ID, never a path. |
| `--scope <system\|user>` | Look for an environment in this scope. |
| `--settings <path>` | Read this file instead of the user settings. The system settings still apply. |
| `--json` | Print one JSON result on standard output. |

A package is written `[source:][repository/]name[version]`. The version is `=`, `>=`, `<=`, `>` or `<` followed by a version in the backend's own syntax, for example `arch:jq>=1.7` or `extra/jq`. Quote `<` and `>` in a shell.

## Choosing the environment

1. The settings and flags may name an environment. Its backend has to report it, and it has to serve the source prefix if there is one.
2. If the scope disagrees with the named environment, the stronger layer counts. In the same layer it is an error.
3. Without a named environment, exactly one environment has to fit the scope and source. Scud refuses to guess between several.
4. If a backend does not answer, Scud reports that. It does not claim that an environment is missing or is the only one.

The default is system scope, which is the native host.

## Native packages

The environment `native` is the host's pacman. Its only source is `arch`, which stands for every repository that `/etc/pacman.conf` enables, whoever runs it. The repository is part of each result.

- **Search** matches names, provided names and descriptions, as pacman does. The name is taken literally. A match is a candidate, not a promise that it can be installed.
- **Info** needs exactly one package. If several repositories have the name, Scud lists them and picks none. A field that pacman does not know is `unknown`; pacman prints a missing size as zero, so zero is unknown too. Sizes are pacman's rounded text.
- **Which lists.** A repository whose `Usage` in `pacman.conf` leaves out searches is not looked through. Scud says so on standard error, leaves it out of the reported lists, and answers a request for exactly that repository with `missing-capability`.
- **Age of the package lists.** Both commands report when each list was published. They never refresh it: that would be the first half of a partial upgrade.
- **List** shows each package's version, architecture and native install reason. If pacman gives no reason, it is `unknown`, never `dependency`. If another program is changing packages or left pacman's lock file behind, Scud reports `backend-unavailable` instead of half a result.

Without a complete installed database every one of these commands ends with `backend-unavailable`, because pacman would create an empty one. pacman prints no locale-independent format for its records, so Scud runs it in the C locale and accepts only pacman 7 and replies of the expected form.

## Record of installed packages

`scud list` keeps the last complete observation in `$XDG_STATE_HOME/scud/inventory/native.json` (`~/.local/state` by default). It changes nothing of pacman's.

- The **generation** counts the different inventories that Scud has seen. The same packages keep their generation and only get a new date.
- **Changes** are the differences from the generation before. Nothing is installed through Scud yet, so every change is `external`. A package that no Scud request covers is `unmanaged`, and Scud never removes it on its own.
- If pacman cannot be read, `scud list` fails with exit code 7 and still prints the last observation, dated and marked as not current. In JSON, `current` is `false`. Without a record it prints no packages.
- If the record cannot be used, the current packages are listed all the same, with the warning `inventory-record-unusable`.
- A file in an older format is upgraded when it is next written. The old contents stay in `native.json.format-1`; copy them back to undo the upgrade. Scud does not write to a file of a newer format.

## Settings

Scud reads `/etc/scud/settings.toml`, then `$XDG_CONFIG_HOME/scud/settings.toml` (`~/.config` by default). Flags come last. A missing file is fine. A file that is unreadable, has an unknown key or uses another schema version stops the command.

```toml
schema = 1
scope = "user"
environment = "native"

[policy]
allowed_sources = ["arch"]
```

For `scope` and `environment` the strongest layer wins: flags, then user, then system, then the default. `policy.allowed_sources` works the other way: each file can only narrow it. A source is permitted when every file that has a list includes it, so a user file cannot widen the system policy.

## JSON output

`--json` prints one object that follows [`result-envelope.schema.json`](../../schemas/result-envelope.schema.json), for failures too. Progress goes to standard error. Match on `status` and on a diagnostic's `code`; `message` is for people and may change. Field names are camelCase and values are kebab-case. `versionRaw` is the backend's own text.

| Code | Meaning |
| --- | --- |
| `invalid-arguments` | Unknown command or flag, or a missing or wrong value. |
| `invalid-identifier` | `--env` is not an environment ID. |
| `invalid-selector` | The package is malformed. |
| `settings-unreadable` | A settings file cannot be read. |
| `settings-invalid` | A settings file is malformed or has an unknown key. |
| `settings-unsupported-schema` | A settings file uses another schema version. |
| `source-conflict` | The environment does not serve the requested source. |
| `scope-conflict` | The environment and the scope disagree. |
| `source-refused` | `policy.allowed_sources` excludes the source. |
| `target-not-configured` | No such environment. |
| `target-ambiguous` | More than one environment fits. |
| `package-not-found` | None of the package lists that were looked through has the package. A list that is `missing` was not. |
| `package-ambiguous` | More than one package fits. The message names them. |
| `missing-capability` | The backend cannot do this in that environment. |
| `backend-unavailable` | The package authority could not be reached. Nothing was attempted. |
| `permission-denied` | The backend refused access. |
| `verification-failed` | An artifact or signature did not verify. |
| `partial-change` | Only part of a change was made. |
| `inventory-record-unusable` | Warning: Scud's own record of installed packages could not be read or written. |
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

Any other code means that the outcome is not known. The commands above change nothing, so 3 and 6 are reserved for later ones.
