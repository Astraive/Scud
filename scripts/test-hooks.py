"""Exercise real Git hooks in disposable repositories without using the developer's Git config."""
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[1]
PLAIN = "chore(git): add repository hooks"
CLAUDE = "Co-authored-by: Claude <noreply@anthropic.com>"


class Hooks(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.repo = Path(tmp.name) / "test repo"
        self.repo.mkdir()
        self.env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
        self.env.update(GIT_CONFIG_GLOBAL=str(Path(tmp.name) / "global"), GIT_CONFIG_NOSYSTEM="1")
        self.git("init", "-q")
        self.git("config", "user.name", "NeerajCodz")
        self.git("config", "user.email", "84490110+NeerajCodz@users.noreply.github.com")
        for folder in (".githooks", "scripts"):
            shutil.copytree(ROOT / folder, self.repo / folder)

    def command(self, *args, fails=False):
        result = subprocess.run(args, cwd=self.repo, env=self.env, text=True,
                                stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        self.assertEqual(result.returncode != 0, fails, (args, result.stdout))
        return result.stdout.strip()

    def git(self, *args, **options):
        return self.command("git", *args, **options)

    def install(self, *args, **options):
        return self.command("sh", ".githooks/install.sh", *args, **options)

    def commit(self, message=PLAIN, **options):
        return self.git("commit", "--allow-empty", "-m", message, **options)

    def test_opt_in_and_custom_paths(self):
        self.install("--status")
        self.git("config", "--get", "core.hooksPath", fails=True)
        self.install()
        self.install()
        self.assertEqual(self.git("config", "--local", "--get", "core.hooksPath"), ".githooks")
        self.install("--uninstall")
        self.git("config", "--local", "--get", "core.hooksPath", fails=True)
        for scope in ("--global", "--local"):
            self.git("config", scope, "core.hooksPath", "custom hooks")
            self.install(fails=True)
            self.install("--uninstall")
            self.assertEqual(self.git("config", scope, "--get", "core.hooksPath"), "custom hooks")

    def test_preserve_default_executable_hook(self):
        hook = self.repo / ".git/hooks/pre-commit"
        hook.write_text("#!/bin/sh\nexit 0\n")
        hook.chmod(0o755)
        self.install(fails=True)
        self.git("config", "--local", "--get", "core.hooksPath", fails=True)

    def test_private_ledger_and_invalid_markdown(self):
        self.install()
        for name, data in (("publication-ledger.json", b"{}"), ("broken.md", b"\xff")):
            (self.repo / name).write_bytes(data)
            self.git("add", name)
            self.assertIn(name, self.commit(fails=True))
            self.git("rm", "--cached", name)

    def test_pr_titles(self):
        check = (sys.executable, "-I", "scripts/check-conventions.py", "--title")
        self.command(*check, PLAIN)
        self.command(*check, PLAIN + " [ABC-9]")
        self.command(*check, PLAIN + " [usage notes]")
        self.command(*check, PLAIN + "\nextra", fails=True)
        self.command(*check, PLAIN + " [ABC-9]\n", fails=True)

    def test_commit_messages(self):
        self.install()
        self.commit()
        self.commit("docs(lab): record results [SCUD-LAB-001]\n\nDetails.")
        for message in ("chore: no scope", "chore(git) : space", "chore(git): ",
                        "misc(git): unknown", "chore(git): [ABC-9]", PLAIN + "[ABC-9]",
                        PLAIN + " [scud-1]", PLAIN + " [SCUD-1", PLAIN + " [A-1] extra",
                        PLAIN + " []", PLAIN + " [SCUD_1]", PLAIN + " [A-1] [A-2]",
                        PLAIN + "\n\n  Co-AUTHORED-by: Someone <someone@example.org>"):
            with self.subTest(message=message):
                self.assertIn("ERROR", self.commit(message, fails=True))

    def test_only_claude_may_be_coauthor(self):
        self.install()
        for message in (PLAIN + "\n\n" + CLAUDE, PLAIN + "\n\nDetails.\n\nRefs #1\n" + CLAUDE):
            with self.subTest(message=message):
                self.commit(message)
                self.assertEqual(self.git("log", "-1", "--format=%B"), message)
        for tail in (CLAUDE + "\n" + CLAUDE, CLAUDE + "\nRefs #1", CLAUDE.replace("Claude", "Claude Model"),
                     CLAUDE.replace("anthropic.com", "example.org"), CLAUDE.lower(), "  " + CLAUDE,
                     "Co-authored-by: Someone <someone@example.org>\n" + CLAUDE):
            with self.subTest(tail=tail):
                self.assertIn(CLAUDE, self.commit(PLAIN + "\n\n" + tail, fails=True))

    def test_coauthor_above_the_comments_of_an_editor(self):
        self.install()
        self.commit(PLAIN + "\n\n" + CLAUDE)
        self.env["GIT_EDITOR"] = "true"
        (self.repo / "notes.txt").write_text("staged\n")
        self.git("add", "notes.txt")
        self.git("commit", "--amend", "--verbose")
        self.assertEqual(self.git("log", "-1", "--format=%B"), PLAIN + "\n\n" + CLAUDE)

    def test_index_not_worktree(self):
        self.install()
        data = self.repo / "example.json"
        data.write_text("{")
        self.git("add", "example.json")
        data.write_text("{}")
        self.assertIn("example.json", self.commit(fails=True))
        self.git("add", "example.json")
        data.write_text("{")
        self.commit()
        self.assertEqual(self.git("show", "HEAD:example.json"), "{}")
        self.assertEqual(data.read_text(), "{")

    def test_private_files(self):
        self.install()
        (self.repo / ".issues").mkdir()
        (self.repo / ".issues/notes.md").write_text("local")
        (self.repo / ".gitignore").write_text("/.issues/\n")
        self.commit()
        self.git("add", "-f", ".issues/notes.md")
        self.assertIn(".issues", self.commit(fails=True))

    def test_tracked_link_case_and_target_removal(self):
        self.install()
        doc = self.repo / "intro.md"
        (self.repo / "README.md").write_text("Hello\n")
        doc.write_text("[Intro](readme.md)\n")
        self.git("add", "intro.md", "README.md")
        self.assertIn("readme.md", self.commit(fails=True))
        doc.write_text("[Intro](README.md) and `[code](example.md)`\n")
        self.git("add", "intro.md")
        self.commit()
        self.git("rm", "--cached", "README.md")
        self.assertIn("README.md", self.commit(fails=True))


if __name__ == "__main__":
    unittest.main()
