# Scud command line

This is the contract of the read-only commands on `main`. Nothing here has been released. No native adapter exists yet: the `scud` binary parses, checks and explains requests, but `search` and `list` end with `target-not-configured`. The contract is tested against a [synthetic adapter](../decisions/scud-core-001.md).

## Commands

| Command | Result |
| --- | --- |
| `scud search <package>` | Matching packages from the sources of one environment. |
| `scud list` | Installed packages of one environment. |
| `scud settings` | The settings in effect and where each one comes from. |
| `scud --version` | The version and source revision. It needs no settings or package database. |

| Option | Meaning |
| --- | --- |
| `--env <id>` | Use this environment. It takes an environment ID, never a path. |
| `--scope <system\|user>` | Look for an environment in this scope. |
| `--settings <path>` | Read this file instead of the user settings. The system settings still apply. |
| `--json` | Print one JSON result on standard output. |

A package is written `[source:]name[version]`. The version is `=`, `>=`, `<=`, `>` or `<` followed by a version in the backend's own syntax, for example `arch:jq>=1.7`. Quote `<` and `>` in a shell.

## Choosing the environment

1. The settings and flags may name an environment. Its backend has to report it, and it has to serve the source prefix if there is one.
2. If the scope disagrees with the named environment, the stronger layer counts. In the same layer it is an error.
3. Without a named environment, exactly one environment has to fit the scope and source. Scud refuses to guess between several.
4. If a backend does not answer, Scud reports that. It does not claim that an environment is missing or is the only one.

The default is system scope, which is the native host.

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
| `missing-capability` | The backend cannot do this in that environment. |
| `backend-unavailable` | The package authority could not be reached. Nothing was attempted. |
| `permission-denied` | The backend refused access. |
| `verification-failed` | An artifact or signature did not verify. |
| `partial-change` | Only part of a change was made. |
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
