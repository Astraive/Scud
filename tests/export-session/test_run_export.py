"""Offline checks: python3 -B -m unittest discover -s tests/export-session -v. All data is synthetic."""

import json
import unittest

import run_export
from run_export import HERE, chain, launch_problems, processes, started

APPLICATION = json.loads((HERE / "session.json").read_text())["application"]
EXPORT, ROOT = "exp-1", "scud-env-1-g1"
CLIENT = f"/usr/bin/podman exec --user=0:0 --interactive --tty --env=SCUD_JOB=ab12 --env=TERM=xterm {ROOT} /usr/bin/micro"
RUNNING = f"""    1       0 /sbin/init
   20       1 xterm -e /usr/local/bin/scud launch {EXPORT} --
   21      20 /usr/local/bin/scud launch {EXPORT} --
   22      21 {CLIENT}
   30       1 /usr/bin/conmon --api-version 1 -c cc -u ee -r /usr/bin/crun
   31      30 /usr/bin/micro
   40       1 xterm
"""
WINDOW = {"title": "micro", "class": "XTerm", "pid": "20", "map": "IsViewable", "area": [10, 20, 30, 40]}
SEEN = {"windows": {"0x1": WINDOW}, "chain": {"job": "ab12"}, "program": "31"}
CONTAINER = {"mountNamespace": "mnt:[7]", "owner": "micro: /usr/bin/micro"}
PROCESS = {"mountNamespace": "mnt:[7]", "root": "ubuntu 24.04", "executable": "/usr/bin/micro"}


class Chain(unittest.TestCase):
    """From the window down to the job of one export."""

    def found(self, text=RUNNING, window="20", export=EXPORT, root=ROOT):
        return chain(processes(text), window, export, root, "/usr/bin/micro")

    def test_the_terminal_of_the_export_leads_to_its_job(self):
        self.assertEqual(self.found()["job"], "ab12")
        self.assertEqual(self.found()["podman"], CLIENT)

    def test_nothing_else_does(self):
        for changed in ({"window": "40"}, {"window": None}, {"export": "exp-2"}, {"root": "scud-env-2-g1"},
                        {"text": RUNNING.replace("   22      21", "   22       1")},
                        {"text": RUNNING.replace("--env=SCUD_JOB=ab12 ", "")},
                        {"text": RUNNING.replace(f"{ROOT} /usr/bin/micro", f"{ROOT} /usr/bin/sh")}):
            self.assertEqual(self.found(**changed), {}, changed)


    def test_a_program_with_its_own_window_is_found_by_its_export(self):
        running = processes(RUNNING)
        self.assertEqual(started(running, running, EXPORT, ROOT, "/usr/bin/micro")["job"], "ab12")
        self.assertEqual(started(running, running, "exp-2", ROOT, "/usr/bin/micro"), {})


class Launch(unittest.TestCase):
    def problems(self, seen=None, process=PROCESS, changed=1200):
        return launch_problems(SEEN | (seen or {}), process, CONTAINER, APPLICATION, "24.04", {"inside": changed})

    def test_the_program_in_its_window_is_accepted(self):
        self.assertEqual(self.problems(), [])

    def test_an_entry_that_opens_nothing_is_refused(self):
        self.assertIn("0 new windows, not one", self.problems({"windows": {}, "chain": {}, "program": None}, {}, 0))

    def test_a_terminal_without_the_program_is_refused(self):
        self.assertEqual(len(self.problems({"chain": {}, "program": None}, {})), 5)
        self.assertEqual(len(self.problems({"chain": {}})), 1)
        self.assertEqual(len(self.problems({"program": None})), 1)

    def test_other_windows_roots_and_an_unchanged_screen_are_refused(self):
        for changed in ({"seen": {"windows": {"0x1": WINDOW, "0x2": WINDOW}}}, {"changed": 0},
                        {"seen": {"windows": {"0x1": WINDOW | {"map": "IsUnMapped"}}}},
                        {"process": PROCESS | {"mountNamespace": "mnt:[1]"}},
                        {"process": PROCESS | {"executable": "/usr/bin/vi"}}):
            self.assertEqual(len(self.problems(**changed)), 1, changed)


class Scope(unittest.TestCase):
    def test_it_adds_to_the_pinned_session_and_says_what_it_is_not(self):
        pins = json.loads((HERE / "session.json").read_text())
        display = json.loads((HERE.parent / "display/display.json").read_text())
        self.assertFalse(set(pins["packages"]) & set(display["packages"]))
        self.assertIn("not the graphical M0 proof", run_export.__doc__)


if __name__ == "__main__":
    unittest.main()
