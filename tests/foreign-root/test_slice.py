"""Synthetic observations only: no shell, package manager, VM or provider runs."""
import shlex
import unittest
from subprocess import CompletedProcess

from exports import Host
from lifecycle import Failed, Lab
from slice import Slice, changed

HASH_A = "a" * 64
HASH_Z = "f" * 64
ROW_A = f"{HASH_A}  /a"
ROW_Z = f"{HASH_Z}  /z"
PACMAN_ROW = "jq 1.8.2-1"
APT_ROW = "jq:amd64 1.7.1 ii "
ROOT = "test-root"
WRAPPER_START = f"podman start {ROOT} > /dev/null && podman exec {ROOT} sh -c "
WRAPPER_END = f"; code=$?; podman stop --time 0 {ROOT} > /dev/null; exit $code"


class Observations:
    def __init__(self, fails=None):
        self.fails = fails
        self.last_path = "/a"
        self.reverse = False

    def operator(self, command):
        return self.run("host", command)

    def user(self, script):
        # Decode exactly Host.inside's command; return inert process results.
        if not (script.startswith(WRAPPER_START) and script.endswith(WRAPPER_END)):
            raise AssertionError(script)
        command, = shlex.split(script[len(WRAPPER_START):-len(WRAPPER_END)])
        return self.run("play", command)

    def run(self, authority, command):
        pacman = "pacman" in command
        if "pacman -Q;" in command or ("dpkg-query" in command and "; apt-mark" in command):
            # A successful final command masks an earlier failure in the old command.
            prefix = "explicit " if pacman else "manual "
            row = PACMAN_ROW if pacman else APT_ROW
            reasons = "" if self.fails == (authority, "empty-reasons") else prefix + "jq\n"
            return CompletedProcess([], 0, row + "\n" + reasons, "")
        if "find " in command:
            status = 0 if "| " in command else (42 if self.fails == (authority, "repositories") else 0)
            if self.fails == (authority, "malformed-hash"):
                return CompletedProcess([], 0, "bad row\n", "")
            a = f"{HASH_A}  {self.last_path}" if authority == "play" else ROW_A
            rows = [ROW_Z, a]
            if self.reverse or "| " in command:
                rows.reverse()
            return CompletedProcess([], status, "\n".join(rows) + "\n", "partial hash" if status else "")
        if command in ("pacman -Q", "pacman -Qqe", "apt-mark showmanual") or "dpkg-query" in command:
            kind = "reasons" if command in ("pacman -Qqe", "apt-mark showmanual") else "packages"
            status = 41 if self.fails == (authority, kind) else 0
            rows = "jq\n" if kind == "reasons" else (PACMAN_ROW if pacman else APT_ROW) + "\n"
            if self.fails == (authority, "empty-reasons") and kind == "reasons":
                rows = ""
            return CompletedProcess([], status, rows, "partial inventory" if status else "")
        raise AssertionError(command)


def fixture(fails=None, native=True):
    observations = Observations(fails)
    subject = object.__new__(Slice)
    subject.native = native
    subject.lab = Lab(observations.user, observations.operator)
    subject.roots = {"play": ROOT}
    return subject, observations


class TestSliceObservations(unittest.TestCase):
    def test_success_snapshot(self):
        subject, observations = fixture()
        state = subject.now()
        self.assertEqual(state["host", "packages"], [PACMAN_ROW, "explicit jq"])
        self.assertEqual(state["play", "packages"], [APT_ROW, "manual jq"])
        for authority in ("host", "play"):
            self.assertEqual(state[authority, "repositories"], [ROW_A, ROW_Z])
        observations.reverse = True
        self.assertEqual(subject.now(), state, "traversal order alone is not drift")

    def test_failed_observation(self):
        for authority in ("host", "play"):
            for kind in ("packages", "reasons", "repositories"):
                with self.subTest(authority=authority, kind=kind):
                    subject, _ = fixture((authority, kind))
                    with self.assertRaises(Failed):
                        subject.now()

    def test_malformed_hash(self):
        for authority in ("host", "play"):
            with self.subTest(authority=authority):
                subject, _ = fixture((authority, "malformed-hash"))
                with self.assertRaisesRegex(Failed, "malformed repository hash row"):
                    subject.now()

    def test_empty_manual_reasons(self):
        subject, _ = fixture(("play", "empty-reasons"))
        self.assertEqual(subject.now()["play", "packages"], [APT_ROW])

    def test_failed_apt_host(self):
        subject, _ = fixture(("host", "packages"), native=False)
        with self.assertRaises(Failed):
            subject.now()

    def test_trailing_filename_space_is_drift(self):
        subject, observations = fixture()
        before = subject.now()
        observations.last_path = "/a "
        after = subject.now()
        self.assertEqual(after["play", "repositories"], [ROW_A + " ", ROW_Z])
        self.assertEqual(changed(before, after), {"play repositories"})
        observations.reverse = True
        self.assertEqual(subject.now(), after, "whitespace survives either traversal order")


class TestRawObservation(unittest.TestCase):
    def test_lab_default_strips_but_raw_preserves(self):
        output = "  bytes \n"
        lab = Lab(lambda _: CompletedProcess([], 0, output, ""), None)
        self.assertEqual(lab.text("inert"), "bytes")
        self.assertEqual(lab.raw_text("inert"), output)

    def test_inside_default_strips_but_raw_preserves(self):
        subject, _ = fixture()
        self.assertEqual(Host.inside(subject, "play", "apt-mark showmanual"), "jq")
        self.assertEqual(Host.inside(subject, "play", "apt-mark showmanual", raw=True), "jq\n")

    def test_raw_and_default_both_reject_failure(self):
        subject, _ = fixture(("play", "reasons"))
        for raw in (False, True):
            with self.subTest(raw=raw):
                with self.assertRaisesRegex(Failed, "partial inventory"):
                    Host.inside(subject, "play", "apt-mark showmanual", raw=raw)
        lab = Lab(lambda _: CompletedProcess([], 41, "partial\n", "failure"), None)
        for read in (lab.text, lab.raw_text):
            with self.assertRaisesRegex(Failed, "failure"):
                read("inert")


if __name__ == "__main__":
    unittest.main()
