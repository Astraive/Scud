"""Offline checks: python3 -B -m unittest discover -s tests/display -v. All data is synthetic, except the
records of the rehearsals and of the approved run."""

import hashlib
import json
from pathlib import Path
import unittest

import graphics
import evidence

HERE = Path(__file__).resolve().parent
DISPLAY = json.loads((HERE / "display.json").read_text())
SESSION = {"Name": "scudlab", "Type": "x11", "Class": "user", "Seat": "seat0", "VTNr": "7", "Remote": "no",
           "Active": "yes", "Service": "scud-lab-display"}
CONTAINER = {"mountNamespace": "mnt:[7]", "owner": "galculator: /usr/bin/galculator"}
PROCESS = {"mountNamespace": "mnt:[7]", "root": "ubuntu 24.04", "executable": "/usr/bin/galculator"}
WINDOW = {"title": "galculator", "class": "Galculator", "pid": "9", "map": "IsViewable", "area": [10, 20, 30, 40]}
SHOWN = {"inside": 1200, "outside": 90}


class Target(unittest.TestCase):
    def test_it_belongs_to_the_pinned_pair_of_the_cli_run(self):
        base = (HERE.parent / "proof/target.json").read_text()
        self.assertEqual(evidence.sha256(base), DISPLAY["baseTargetId"])

    def test_the_approval_text_names_this_display_and_no_baseline_owner(self):
        text = (HERE.parents[1] / "docs/decisions/scud-display-001.md").read_text()
        fields = evidence.approval_fields({"body": text})
        self.assertEqual(fields["Target ID"], evidence.sha256((HERE / "display.json").read_text()))
        self.assertEqual((fields["Scope"], fields["Baseline owner"]), (graphics.SCOPE, "@<login>"))


class Approval(unittest.TestCase):
    """SCUD-DISPLAY-001: the graphical run has an approval of its own."""
    ISSUE = "https://api.github.com/repos/Astraive/Scud/issues/8"

    def problems(self, body, **changed):
        comment = {"issue_url": self.ISSUE, "author_association": "MEMBER", "performed_via_github_app": None, "body": body,
                   "created_at": "2026-12-24T00:00:00Z", "updated_at": "2026-12-24T00:00:00Z"} | changed
        return graphics.approval_problems(comment, self.ISSUE, "a" * 64, "refs/heads/main")

    def test_only_its_own_scope_and_target_count(self):
        body = f"Target ID: {'a' * 64}\nScope: {{}}\nBaseline owner: @someone"
        self.assertEqual(self.problems(body.format("Graphical run only")), [])
        self.assertIn("the comment does not authorize the graphical run", self.problems(body.format("CLI run only")))
        self.assertTrue(self.problems(body.format("CLI run only, Graphical run only")))
        self.assertTrue(self.problems(body.format("Graphical run only").replace("a" * 64, "b" * 64)))

    def test_every_other_rule_of_the_cli_run_holds(self):
        body = f"Target ID: {'a' * 64}\nScope: Graphical run only\nBaseline owner: @someone"
        for changed in ({"author_association": "NONE"}, {"performed_via_github_app": {}, "updated_at": "later"},
                        {"performed_via_github_app": {"slug": "app"}}, {"issue_url": "another"}):
            self.assertTrue(self.problems(body, **changed), changed)


class Session(unittest.TestCase):
    """SCUD-DISPLAY-001: only the named interactive session counts."""

    def test_the_named_session_is_accepted(self):
        self.assertEqual(graphics.session_problems(SESSION, DISPLAY["session"]), [])

    def test_a_headless_login_is_not_run(self):
        remote = SESSION | {"Type": "tty", "Seat": "", "VTNr": "0", "Remote": "yes", "Service": "sshd"}
        problems = graphics.session_problems(remote, DISPLAY["session"])
        self.assertEqual(len(problems), 5)
        self.assertEqual(graphics.result(problems, []), "Not run")
        self.assertEqual(graphics.result(graphics.session_problems({}, DISPLAY["session"]), []), "Not run")

    def test_a_personal_or_covered_session_is_another_one(self):
        for changed in ({"Name": "person"}, {"Active": "no"}, {"Service": "gdm-password"}, {"Type": "wayland"}):
            self.assertEqual(len(graphics.session_problems(SESSION | changed, DISPLAY["session"])), 1, changed)


class Window(unittest.TestCase):
    """SCUD-DISPLAY-002: one visible window of the guest's own process."""

    def problems(self, windows=None, process=PROCESS, container=CONTAINER, changed=SHOWN):
        windows = {"0x1": WINDOW} if windows is None else windows
        return graphics.window_problems(windows, process, container, DISPLAY["application"], "24.04", changed)

    def test_the_window_of_the_guest_is_accepted(self):
        self.assertEqual(self.problems(), [])
        self.assertEqual(graphics.result([], self.problems()), "observed")

    def test_a_registered_entry_without_a_window_is_no_pass(self):
        self.assertEqual(self.problems({}), ["0 new windows, not one"])
        self.assertEqual(graphics.result([], self.problems({})), "fail")

    def test_any_other_window_is_no_pass(self):
        for changed in (
            {"windows": {"0x1": WINDOW, "0x2": WINDOW}}, {"windows": {"0x1": WINDOW | {"map": "IsUnMapped"}}},
            {"windows": {"0x1": WINDOW | {"class": "XTerm"}}}, {"windows": {"0x1": WINDOW | {"area": None}}},
            {"process": {}}, {"process": PROCESS | {"mountNamespace": "mnt:[1]"}},
            {"process": PROCESS | {"root": "arch"}}, {"process": PROCESS | {"executable": "/usr/bin/other"}},
            {"container": CONTAINER | {"owner": "other: /usr/bin/galculator"}}, {"changed": {"inside": 0, "outside": 9}},
        ):
            self.assertTrue(self.problems(**changed), changed)

    def test_the_tools_output_is_read(self):
        listed = "_NET_CLIENT_LIST(WINDOW): window id # 0x600007, 0x800003\n"
        details = ('WM_NAME(STRING) = "galculator"\nWM_CLASS(STRING) = "galculator", "Galculator"\n'
                   "_NET_WM_PID(CARDINAL) = 9\n  Absolute upper-left X:  10\n  Absolute upper-left Y:  20\n"
                   "  Width: 30\n  Height: 40\n  Map State: IsViewable\n")
        found = graphics.windows(listed, {"0x600007": details})
        self.assertEqual(found["0x600007"], WINDOW)
        self.assertEqual(set(found["0x800003"].values()), {None})
        self.assertEqual(graphics.windows("_NET_CLIENT_LIST(WINDOW): window id # \n", {}), {})

    def test_an_end_is_observed_and_not_assumed(self):
        self.assertEqual(graphics.close_problems({}, False, [0], 0), [])
        for ended in (({"0x1": WINDOW}, False, [0], 0), ({}, True, [0], 0), ({}, False, [], 0), ({}, False, [137], 0),
                      ({}, False, [0], 5)):
            self.assertEqual(len(graphics.close_problems(*ended)), 1, ended)


class Picture(unittest.TestCase):
    def test_pixels_are_counted_inside_and_outside(self):
        before = graphics.picture(b"P6\n4 2\n255\n" + bytes(24))
        after = graphics.picture(b"P6\n4 2\n255\n" + bytes(3) + b"\1\1\1" + bytes(15) + b"\0\0\1")
        self.assertEqual(graphics.changed_pixels(before, after, [1, 0, 2, 1]), {"inside": 1, "outside": 1})
        self.assertEqual(graphics.changed_pixels(before, before, [0, 0, 4, 2]), {"inside": 0, "outside": 0})
        with self.assertRaises(ValueError):
            graphics.picture(b"P6\n4 2\n255\n" + bytes(23))


class Attribution(unittest.TestCase):
    NATIVE, GUEST = "acl x86_64 1 explicit\n", "bash amd64 1 installed\n"

    def problems(self, native=NATIVE, added="app amd64 1 installed\n", planned=("app",)):
        return graphics.guest_install_problems(self.NATIVE, native, self.GUEST, self.GUEST + added, planned)

    def test_only_planned_packages_of_the_guest_are_attributed(self):
        self.assertEqual(self.problems(), [])
        self.assertIn("acl", self.problems(native="acl x86_64 2 explicit\n")[0])
        self.assertTrue(self.problems(planned=("app", "library")))
        self.assertTrue(self.problems(added="", planned=()))


class Launchers(unittest.TestCase):
    """SCUD-DISPLAY-003: every launcher is accounted for in a fresh session."""

    def test_what_is_left_is_named(self):
        before, ours = {"/usr/share/applications/a.desktop": "1"}, "/home/scudlab/.local/share/applications/b.desktop"
        self.assertEqual(graphics.launcher_problems(before, dict(before), {ours}), [])
        self.assertEqual(graphics.launcher_problems(before, before | {ours: "2"}, {ours}),
                         [f"a launcher of this run is left: {ours}"])
        self.assertEqual(len(graphics.launcher_problems(before, {"/usr/share/applications/a.desktop": "2"}, {ours})), 1)


class Rehearsals(unittest.TestCase):
    """SCUD-LAB-004: the records of two real rehearsals and of the CLI run."""
    RECEIPTS = HERE.parent / "receipts"
    A, B = json.loads((RECEIPTS / "m0-display-rehearsals.json").read_text())
    CLI = json.loads((RECEIPTS / "m0-cli-rehearsals.json").read_text())[0]

    def test_a_receipt_settles_its_own_run_only(self):
        self.assertEqual(self.A["run"]["nickname"], self.B["run"]["nickname"])
        for record in (self.A, self.B):
            self.assertEqual(evidence.discharge_problems(record["run"], record["teardown"]), [])
        for run, other in ((self.A, self.B), (self.B, self.A), (self.A, self.CLI), (self.CLI, self.B)):
            problems = evidence.discharge_problems(run["run"], other["teardown"])
            self.assertIn("runId differs or is missing", problems)
            self.assertIn("overlayId differs or is missing", problems)
            borrowed = other["teardown"] | {"runId": run["run"]["runId"]}
            self.assertTrue(evidence.discharge_problems(run["run"], borrowed))

    def test_they_say_rehearsal_and_what_they_saw_is_accepted(self):
        for record in (self.A, self.B):
            run, seen = record["run"], record["observations"]
            self.assertEqual((run["status"], run["baselineOwner"], run["baseTargetId"]),
                             ("rehearsal", None, DISPLAY["baseTargetId"]))
            self.assertEqual(run["targetId"], evidence.sha256((HERE / "display.json").read_text()))
            self.assertEqual(set(seen["nativeInventorySha256"].values()), {DISPLAY["preparedInventorySha256"]})
            self.assertEqual(graphics.session_problems(seen["session"], DISPLAY["session"]), [])
            self.assertEqual(graphics.window_problems(seen["window"], seen["process"], seen["container"],
                                                      DISPLAY["application"], "24.04", seen["changedPixels"]), [])

    def test_the_picture_is_the_one_of_the_record(self):
        picture = (self.RECEIPTS / "m0-display-window.png").read_bytes()
        self.assertEqual(hashlib.sha256(picture).hexdigest(), self.A["observations"]["screen"]["pngSha256"])


class Approved(unittest.TestCase):
    """The committed record of the approved run, as its log printed it."""
    RECORD = json.loads((Rehearsals.RECEIPTS / "m0-display-approved.json").read_text())
    RUN, SEEN = RECORD["run"], RECORD["observations"]

    def test_the_approval_is_the_documented_text_for_this_display(self):
        text = (HERE.parents[1] / "docs/decisions/scud-display-001.md").read_text()
        body = text.split("```text\n")[1].split("\n```")[0].replace("@<login>", self.RUN["baselineOwner"])
        # Equal hashes: the comment had exactly this target ID, this scope and this baseline owner.
        self.assertEqual(evidence.sha256(body), self.RUN["approvalBodySha256"])
        comment = {"issue_url": "issue", "author_association": "MEMBER", "created_at": "t", "updated_at": "t",
                   "body": body}
        self.assertEqual(
            graphics.approval_problems(comment, "issue", self.RUN["targetId"], evidence.APPROVED_REF), [])
        self.assertEqual(self.RUN["targetId"], evidence.sha256((HERE / "display.json").read_text()))
        self.assertEqual((self.RUN["status"], self.RUN["baseTargetId"]), ("approved", DISPLAY["baseTargetId"]))
        self.assertRegex(self.RUN["approval"], r"^https://github\.com/Astraive/Scud/issues/8#issuecomment-\d+$")

    def test_the_steps_are_in_the_required_order(self):
        times = [self.RUN["approvedAt"], self.RUN["preparationCutoff"], self.RUN["startedAt"],
                 self.SEEN["installedAt"], self.RECORD["teardown"]["tornDownAt"]]
        self.assertEqual(times, sorted(times))

    def test_what_it_saw_is_accepted(self):
        seen, application = self.SEEN, DISPLAY["application"]
        allocation = json.loads((HERE.parent / "proof/allocation-gui.json").read_text())
        self.assertEqual(evidence.allocation_problems(allocation, seen["sharedPaths"]), [])
        self.assertEqual({self.RUN["preparedInventorySha256"], *seen["nativeInventorySha256"].values()},
                         {DISPLAY["preparedInventorySha256"]})
        self.assertEqual(set(seen["nativeInventorySha256"]), {"beforeGuest", "afterInstall", "beforeCleanup", "afterCleanup"})
        self.assertEqual([change.split()[0] for change in seen["guestDelta"]], [application["package"], "libquadmath0"])
        self.assertEqual(graphics.session_problems(seen["session"], DISPLAY["session"]), [])
        self.assertEqual(graphics.window_problems(seen["window"], seen["process"], seen["container"], application,
                                                  "24.04", seen["changedPixels"]), [])
        self.assertEqual(graphics.close_problems({}, False, seen["close"]["exitCodes"], seen["close"]["pixelsLeft"]), [])
        self.assertIn(f" -n {seen['containerName']} ", seen["entry"]["exec"][0])
        self.assertLessEqual({seen["entry"]["path"], f"container:{seen['container']['id']}"}, set(seen["owned"]))

    def test_the_committed_picture_is_what_its_screen_showed(self):
        picture = (Rehearsals.RECEIPTS / "m0-display-window.png").read_bytes()
        self.assertEqual(hashlib.sha256(picture).hexdigest(), self.SEEN["screen"]["pngSha256"])

    def test_its_teardown_settles_no_other_run(self):
        cli = json.loads((Rehearsals.RECEIPTS / "m0-cli-approved.json").read_text())
        self.assertEqual(evidence.discharge_problems(self.RUN, self.RECORD["teardown"]), [])
        for other in (Rehearsals.A, Rehearsals.B, cli):
            for run, teardown in ((other["run"], self.RECORD["teardown"]), (self.RUN, other["teardown"])):
                problems = evidence.discharge_problems(run, teardown)
                self.assertIn("runId differs or is missing", problems)
                self.assertIn("overlayId differs or is missing", problems)


if __name__ == "__main__":
    unittest.main()
