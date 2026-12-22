"""Build the committed revision with its locked inputs, and refuse to build without them."""

import os
from pathlib import Path
import re
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parent.parent
BUILD = ("cargo", "build", "--locked", "--package", "scud-cli")


class LockedBuild(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.checkout = Path(scratch.name) / "scud"
        subprocess.run(("git", "clone", "--quiet", ROOT, self.checkout), check=True)
        self.lock = self.checkout / "Cargo.lock"

    def build(self):
        env = {name: value for name, value in os.environ.items()
               if name not in ("CARGO_TARGET_DIR", "SCUD_REVISION")}
        return subprocess.run(BUILD, cwd=self.checkout, env=env, text=True,
                              stdout=subprocess.PIPE, stderr=subprocess.STDOUT)

    def test_a_clean_checkout_builds_a_binary_that_names_its_revision(self):
        before = self.lock.read_bytes()
        result = self.build()
        self.assertEqual(result.returncode, 0, result.stdout)
        self.assertEqual(self.lock.read_bytes(), before)
        head = subprocess.check_output(("git", "rev-parse", "HEAD"), cwd=self.checkout, text=True)
        # An empty environment has no settings, no package manager and no database to find.
        version = subprocess.run((self.checkout / "target/debug/scud", "--version"), env={},
                                 text=True, stdout=subprocess.PIPE, check=True).stdout
        self.assertEqual(version, f"scud 0.0.0 (revision {head[:12]})\n")

    def test_a_missing_locked_input_fails_without_changing_the_lock(self):
        text = self.lock.read_text()
        incomplete, removed = re.subn(r'\[\[package\]\]\nname = "toml"\n.*?\n\n', "", text, flags=re.S)
        self.assertEqual(removed, 1)
        self.lock.write_text(incomplete)
        result = self.build()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("--locked", result.stdout)
        self.assertEqual(self.lock.read_text(), incomplete)

    def test_a_missing_lock_is_not_generated(self):
        self.lock.unlink()
        result = self.build()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("--locked", result.stdout)
        self.assertFalse(self.lock.exists())


if __name__ == "__main__":
    unittest.main()
