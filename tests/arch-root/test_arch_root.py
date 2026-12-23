"""Offline checks of the harness itself. run.py uses it on the real root."""
import copy
import json
from pathlib import Path
import tempfile
import unittest

import arch_root


class Target(unittest.TestCase):
    def test_the_target_is_pinned(self):
        arch_root.load()

    def test_a_rolling_or_unpinned_input_is_refused(self):
        pinned = json.loads(arch_root.TARGET.read_text())
        for change in (
            {"packageSnapshot": "https://geo.mirror.pkgbuild.com"},
            {"packageSnapshot": "https://archive.archlinux.org/repos/last"},
            {"packageLists": {}},
            {"packageLists": {"core": None}},
            {"bootstrap": {"url": pinned["bootstrap"]["url"]}},
            {"installedSha256": None},
        ):
            with self.subTest(change), self.assertRaises(arch_root.Refused):
                arch_root.check_target(copy.deepcopy(pinned) | change)


class Observations(unittest.TestCase):
    def test_a_changed_native_file_changes_the_fingerprint(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            sync = root / "var/lib/pacman/sync"
            sync.mkdir(parents=True)
            (sync / "core.db").write_text("old")
            before = arch_root.fingerprint(root)
            self.assertEqual(arch_root.fingerprint(root), before)
            (sync / "core.db").write_text("new")
            self.assertNotEqual(arch_root.fingerprint(root), before)

    def test_reads_are_told_from_writes(self):
        reads = [
            '12 openat(AT_FDCWD, "/etc/pacman.conf", O_RDONLY|O_CLOEXEC) = 3',
            '12 openat(AT_FDCWD, "/dev/null", O_RDWR|O_CLOEXEC) = 4',
        ]
        attempts = [
            '12 openat(AT_FDCWD, "/var/lib/pacman/db.lck", O_WRONLY|O_CREAT|O_EXCL, 000) = -1 EACCES',
            '12 mkdir("/var/lib/pacman/local/", 0755) = 0',
            "12 connect(5, {sa_family=AF_INET, sin_port=htons(443)}, 16) = -1 ENETUNREACH",
        ]
        self.assertEqual(arch_root.writes("\n".join(reads + attempts)), attempts)


if __name__ == "__main__":
    unittest.main()
