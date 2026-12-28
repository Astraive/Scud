# Local Git checks

The hooks are opt-in. Review the [installer](install.sh), [pre-commit](pre-commit)
and [commit-msg](commit-msg) scripts before enabling them. From the repository
root, use Git, a POSIX shell and Python 3.12+ (`python3` or `python`):

```sh
sh .githooks/install.sh --status
sh .githooks/install.sh
sh .githooks/install.sh --uninstall
```

Installation sets only this repository's local `core.hooksPath` to `.githooks`.
Linked worktrees normally share that setting. The installer refuses to replace a
different hooks path or sideline executable hooks in Git's default directory.
Uninstall removes only the local `.githooks` setting. Neither operation deletes
hook files. Check the status again to see any inherited configuration.

## What Git checks

- **pre-commit:** checks staged whitespace and reads the proposed Git snapshot,
  not unstaged edits. Keep `.issues` and publication ledgers untracked. Only
  regular files are accepted. Markdown and JSON must be UTF-8; JSON must parse.
  Simple inline Markdown links to local files and directories must match tracked
  paths, including case. This is not a full Markdown parser: heading fragments,
  reference-style links and external sites are not checked.
- **commit-msg:** use `type(scope): message`. Use a lowercase kebab-case scope
  and one of `feat`, `fix`, `docs`, `style`, `refactor`, `perf`, `test`, `build`,
  `ci`, `chore` or `revert`. A single trailing `[TICKET-ID]` is optional.
  Use it only for real ticket work. Reserve ticket-like brackets for uppercase,
  hyphen-separated IDs. The author is the person who owns the change. The only
  co-author line allowed is `Co-authored-by: Claude <noreply@anthropic.com>`,
  written exactly so and as the last line. Any other is refused.

The checks do not stage files, rewrite messages or query GitHub. They verify
ticket syntax, not whether an issue exists. For manual checks and tests:

```sh
python3 -I scripts/check-repository.py
python3 -I scripts/check-conventions.py --title 'chore(git): add local checks'
python3 -I scripts/check-conventions.py --title 'docs(lab): record results [SCUD-LAB-001]'
python3 -I scripts/test-hooks.py -v
```

The second title is illustrative. The tests use disposable Git repositories.
