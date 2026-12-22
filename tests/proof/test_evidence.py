"""Offline checks: python3 -B -m unittest discover -s tests/proof -v.

Each class covers one issue's normal and boundary fixtures. Data is synthetic, except host-inventory.txt:
a capture of the prepared Arch VM made by the harness.
"""

import copy
import json
from pathlib import Path
import random
import unittest

import evidence

HERE = Path(__file__).resolve().parent
TARGET = json.loads((HERE / "target.json").read_text())
CLI = json.loads((HERE / "allocation-cli.json").read_text())
GUI = json.loads((HERE / "allocation-gui.json").read_text())
CAPTURE = (HERE / "host-inventory.txt").read_text()
NATIVE = "acl x86_64 2.3.2-1 dependency\njq x86_64 1.8.1-2 explicit\npacman x86_64 7.1.0-4 explicit\n"
GUEST = "bash amd64 5.2.21-2ubuntu4 installed\nlibc6 amd64 2.39-0ubuntu8 installed\n"
GUEST_JQ = "jq amd64 1.7.1-3 installed\nlibjq1 amd64 1.7.1-3 installed\n"


class Target(unittest.TestCase):
    """SCUD-LAB-001: a mutable tag alone leaves both experiments blocked."""

    def test_the_pinned_pair_is_accepted(self):
        self.assertEqual(evidence.target_problems(TARGET), [])

    def test_a_tag_blocks_the_guest_and_leaves_the_host_resolved(self):
        for image in ("docker.io/library/ubuntu:24.04", "ubuntu", ""):
            tagged = copy.deepcopy(TARGET)
            tagged["guest"]["image"] = image
            self.assertEqual(evidence.target_problems(tagged), ["the guest image is not pinned by digest"])

    def test_a_missing_host_digest_blocks(self):
        for key in ("imageSha256", "preparedInventorySha256"):
            unpinned = copy.deepcopy(TARGET)
            del unpinned["host"][key]
            self.assertEqual(len(evidence.target_problems(unpinned)), 1)


class Approval(unittest.TestCase):
    URL = "https://api.github.com/repos/Astraive/Scud/issues/10"
    MAIN = "refs/heads/main"

    def comment(self, **changes):
        body = "Target ID: {}\r\nScope: CLI run only\r\nBaseline owner: @someone\r\n".format("a" * 64)
        return {"issue_url": self.URL, "author_association": "MEMBER", "performed_via_github_app": None,
                "created_at": "2026-12-22T12:00:00Z", "updated_at": "2026-12-22T12:00:00Z", "body": body} | changes

    def problems(self, comment, ref=MAIN):
        return evidence.approval_problems(comment, self.URL, "a" * 64, ref)

    def test_a_member_comment_for_this_target_is_accepted(self):
        self.assertEqual(self.problems(self.comment()), [])

    def test_an_edited_comment_is_refused(self):
        # The author, association and app fields stay as they were when somebody else edits the text.
        for changes in ({"updated_at": "2026-12-22T12:05:00Z"}, {"updated_at": None}, {"created_at": None}):
            with self.subTest(changes=changes):
                self.assertEqual(self.problems(self.comment(**changes)),
                                 ["the comment was edited, or its times are missing"])

    def test_an_approved_run_starts_from_main(self):
        for ref in ("refs/heads/other", "refs/tags/main", None):
            with self.subTest(ref=ref):
                self.assertEqual(self.problems(self.comment(), ref), ["an approved run must start from main"])

    def test_a_baseline_owner_is_a_login(self):
        for name in ("<name>", "@<login>", "", "TBD", "none", "Some One", "@some one", "@-x"):
            with self.subTest(name=name):
                body = self.comment()["body"].replace("@someone", name)
                self.assertEqual(self.problems(self.comment(body=body)),
                                 ["the comment names no baseline owner by @login"])

    def test_anything_else_is_refused(self):
        body = self.comment()["body"]
        for changes in (
            {"issue_url": self.URL + "0"},
            {"author_association": "CONTRIBUTOR"},
            {"performed_via_github_app": {"slug": "some-agent"}},
            {"body": body.replace("a" * 64, "b" * 64)},
            {"body": body.replace("CLI run only", "everything")},
            {"body": "ok"},
        ):
            with self.subTest(changes=changes):
                self.assertTrue(self.problems(self.comment(**changes)))


class Allocation(unittest.TestCase):
    """SCUD-LAB-002: the data-sharing boundary."""

    def test_only_the_graphical_run_requests_the_named_session(self):
        self.assertEqual(evidence.allocation_problems(CLI), [])
        self.assertEqual(evidence.allocation_problems(GUI), [])
        self.assertIsNone(CLI["displaySession"])
        self.assertTrue(GUI["displaySession"])
        for wrong in (CLI | {"displaySession": "x11"}, GUI | {"displaySession": None}):
            self.assertIn("only the graphical run", evidence.allocation_problems(wrong)[0])

    def test_an_ordinary_home_disqualifies_the_target(self):
        self.assertTrue(evidence.allocation_problems(CLI | {"testHome": "/home/person"}))
        for path in ("/home/person", "/home", "/root", "/var/home/person", "/mnt/person", "/run/user/1000"):
            with self.subTest(path=path):
                self.assertEqual(evidence.allocation_problems(CLI | {"sharedPaths": [*CLI["sharedPaths"], path]}),
                                 [f"neither the synthetic home nor one of Distrobox's paths: {path}"])
        self.assertEqual(evidence.allocation_problems(CLI, ["/home/person"]), ["undeclared shared path: /home/person"])


class Identity(unittest.TestCase):
    """SCUD-LAB-004: two runs with one nickname stay separate."""

    FIRST = {"runId": "cli-1-1", "nickname": "m0-cli", "targetId": "a" * 64, "harnessRevision": "c" * 40,
             "resetSha256": "d" * 64, "overlayId": "1:2"}
    SECOND = FIRST | {"runId": "cli-2-1", "overlayId": "1:3"}

    def test_a_run_is_discharged_by_its_own_receipt_only(self):
        receipt = {key: self.FIRST[key] for key in evidence.IDENTITY} | {"verdict": "complete"}
        self.assertEqual(evidence.discharge_problems(self.FIRST, receipt), [])
        self.assertEqual(evidence.discharge_problems(self.SECOND, receipt),
                         ["runId differs or is missing", "overlayId differs or is missing"])
        # Quoting the first run's ID does not help: the rest of the identity still differs.
        self.assertEqual(evidence.discharge_problems(self.SECOND, receipt | {"runId": "cli-2-1"}),
                         ["overlayId differs or is missing"])

    def test_one_nickname_over_two_targets_gives_two_identities(self):
        other_pair = copy.deepcopy(TARGET)
        other_pair["guest"]["image"] = "docker.io/library/ubuntu@sha256:" + "0" * 64
        first, second = (self.FIRST | {"targetId": evidence.sha256(json.dumps(pair))} for pair in (TARGET, other_pair))
        self.assertEqual(first["nickname"], second["nickname"])
        self.assertNotEqual(first["targetId"], second["targetId"])
        # Everything but the target is equal, so only the target ID can refuse this receipt.
        self.assertEqual(evidence.discharge_problems(second, first | {"verdict": "complete"}),
                         ["targetId differs or is missing"])

    def test_an_incomplete_or_partial_receipt_discharges_nothing(self):
        self.assertTrue(evidence.discharge_problems(self.FIRST, self.FIRST | {"verdict": "review"}))
        self.assertTrue(evidence.discharge_problems({}, {"verdict": "complete"}))


class NativeInventory(unittest.TestCase):
    """SCUD-LAB-003: the native comparison."""

    def test_order_alone_gives_an_empty_delta(self):
        rows = NATIVE.splitlines()
        random.Random(1).shuffle(rows)
        self.assertEqual(evidence.inventory_delta(NATIVE, "\n".join(reversed(rows))), [])

    def test_the_calibration_holds_on_the_real_capture(self):
        self.assertEqual(evidence.sha256(CAPTURE), TARGET["host"]["preparedInventorySha256"])
        self.assertEqual(evidence.inventory_delta(CAPTURE, "\n".join(reversed(CAPTURE.splitlines()))), [])
        changed = CAPTURE.replace("\njq x86_64 1.8.2-1 ", "\njq x86_64 1.8.2-2 ")
        self.assertEqual(evidence.inventory_delta(CAPTURE, changed), ["jq (x86_64): 1.8.2-1 explicit -> 1.8.2-2 explicit"])
        self.assertTrue(evidence.guest_install_problems(CAPTURE, changed, GUEST, GUEST + GUEST_JQ, ["jq", "libjq1"]))

    def test_a_changed_version_names_its_package(self):
        changed = NATIVE.replace("2.3.2-1", "2.3.2-2")
        self.assertEqual(evidence.inventory_delta(NATIVE, changed),
                         ["acl (x86_64): 2.3.2-1 dependency -> 2.3.2-2 dependency"])

    def test_added_removed_and_reason_changes_are_named(self):
        self.assertEqual(evidence.inventory_delta(NATIVE, NATIVE + "tree x86_64 2-1 explicit\n"),
                         ["tree (x86_64): absent -> 2-1 explicit"])
        self.assertEqual(evidence.inventory_delta(NATIVE, NATIVE.replace("jq x86_64 1.8.1-2 explicit\n", "")),
                         ["jq (x86_64): 1.8.1-2 explicit -> absent"])
        self.assertTrue(evidence.inventory_delta(NATIVE, NATIVE.replace("1 dependency", "1 explicit")))

    def test_an_empty_or_contradictory_capture_is_not_a_match(self):
        for bad in ("", "acl x86_64 1 explicit\nacl x86_64 2 explicit\n"):
            with self.assertRaises(ValueError):
                evidence.inventory_delta(bad, bad)

    def test_pacman_records_become_sorted_rows(self):
        records = (
            "Name            : zlib\nVersion         : 1:1.3.1-2\nArchitecture    : x86_64\n"
            "Optional Deps   : None\nInstall Reason  : Installed as a dependency for another package\n\n"
            "Name            : distrobox\nVersion         : 1.8.2.6-1\nArchitecture    : any\n"
            "Install Reason  : Explicitly installed\n\n"
        )
        self.assertEqual(evidence.native_inventory(records),
                         "distrobox any 1.8.2.6-1 explicit\nzlib x86_64 1:1.3.1-2 dependency\n")


class GuestInstall(unittest.TestCase):
    """SCUD-PROOF-001: attribution to the guest's own package database."""

    PLANNED = ["libjq1", "jq"]

    def test_only_the_guest_gains_the_planned_packages(self):
        self.assertEqual(evidence.guest_install_problems(NATIVE, NATIVE, GUEST, GUEST + GUEST_JQ, self.PLANNED), [])

    def test_an_unrelated_native_change_invalidates_the_comparison(self):
        problems = evidence.guest_install_problems(
            NATIVE, NATIVE.replace("7.1.0-4", "7.1.0-5"), GUEST, GUEST + GUEST_JQ, self.PLANNED)
        self.assertEqual(len(problems), 1)
        self.assertIn("attribution stopped: pacman (x86_64)", problems[0])

    def test_unplanned_guest_changes_are_reported(self):
        upgraded = GUEST.replace("2ubuntu4", "2ubuntu5") + GUEST_JQ
        self.assertTrue(evidence.guest_install_problems(NATIVE, NATIVE, GUEST, upgraded, self.PLANNED))
        self.assertTrue(evidence.guest_install_problems(NATIVE, NATIVE, GUEST, GUEST, []))


class Launch(unittest.TestCase):
    """SCUD-PROOF-002: provider, not output, decides."""

    ALIAS = {"nativeOwner": "", "wrapperFor": "box", "rootSeen": "ubuntu 24.04", "value": "expected"}
    CONTROL = {"nativeOwner": "jq", "wrapperFor": "", "rootSeen": "arch 20261215", "value": "expected"}

    def test_different_providers_and_the_expected_value_are_accepted(self):
        self.assertEqual(evidence.launch_problems(self.ALIAS, self.CONTROL, "box", "24.04"), [])

    def test_an_alias_to_native_jq_fails_with_correct_output(self):
        problems = evidence.launch_problems(self.CONTROL, self.CONTROL, "box", "24.04")
        self.assertIn("the qualified alias resolves to native:jq", problems)

    def test_another_guest_an_unknown_file_or_a_wrong_value_fails(self):
        for change in ({"wrapperFor": "other"}, {"wrapperFor": ""}, {"rootSeen": "arch"}, {"value": ""}):
            with self.subTest(change=change):
                self.assertTrue(evidence.launch_problems(self.ALIAS | change, self.CONTROL, "box", "24.04"))


class Cleanup(unittest.TestCase):
    """SCUD-LAB-005 and SCUD-PROOF-003: owned leftovers and unowned files."""

    BASE = {"/h/preserved": "1", "command:jq": "/usr/bin/jq"}
    OWNED = {"container:1", "/h/bin/ubuntu-jq", "command:ubuntu-jq"}

    def test_the_baseline_and_nothing_else_is_complete(self):
        self.assertEqual(evidence.cleanup_review(self.BASE, dict(self.BASE), self.OWNED)["verdict"], "complete")

    def test_an_orphaned_wrapper_is_incomplete(self):
        after = self.BASE | {"/h/bin/ubuntu-jq": "2", "command:ubuntu-jq": "/h/bin/ubuntu-jq"}
        review = evidence.cleanup_review(self.BASE, after, self.OWNED)
        self.assertEqual(review["verdict"], "incomplete")
        self.assertEqual(review["ownedRemaining"], ["/h/bin/ubuntu-jq", "command:ubuntu-jq"])

    def test_an_unowned_residual_or_a_lost_marker_asks_for_review(self):
        residual = evidence.cleanup_review(self.BASE, self.BASE | {"/h/other": "3"}, self.OWNED)
        self.assertEqual((residual["verdict"], residual["unownedChanges"]), ("review", ["/h/other"]))
        lost = evidence.cleanup_review(self.BASE, {"command:jq": "/usr/bin/jq"}, self.OWNED)
        self.assertEqual((lost["verdict"], lost["unownedChanges"]), ("review", ["/h/preserved"]))



class Rehearsals(unittest.TestCase):
    """The committed records of real runs, and the approval text that quotes their target."""

    ROOT = HERE.parents[1]
    RECORDS = json.loads((ROOT / "tests/receipts/m0-cli-rehearsals.json").read_text())
    TARGET_ID = evidence.sha256((HERE / "target.json").read_text())

    def test_two_real_runs_of_one_pair_stay_distinct(self):
        first, second = self.RECORDS
        self.assertEqual(first["run"]["nickname"], second["run"]["nickname"])
        for record in self.RECORDS:
            self.assertEqual(record["run"]["targetId"], self.TARGET_ID)
            self.assertEqual(evidence.discharge_problems(record["run"], record["teardown"]), [])
        self.assertEqual(
            evidence.discharge_problems(second["run"], first["teardown"]),
            [f"{key} differs or is missing" for key in ("runId", "harnessRevision", "resetSha256", "overlayId")])

    def test_records_say_rehearsal_and_kept_the_pinned_native_inventory(self):
        for record in self.RECORDS:
            self.assertEqual(record["run"]["status"], "rehearsal")
            self.assertEqual(set(record["observations"]["nativeInventorySha256"].values()),
                             {TARGET["host"]["preparedInventorySha256"]})

    def test_the_approval_text_names_this_target_and_no_baseline_owner(self):
        text = (self.ROOT / "docs/decisions/scud-lab-001-approval.md").read_text()
        for value in (
            TARGET["host"]["imageSha256"], TARGET["host"]["imageSigner"], *TARGET["host"]["tools"].values(),
            TARGET["host"]["preparedInventorySha256"], TARGET["guest"]["image"], TARGET["guest"]["indexDigest"],
        ):
            self.assertIn(value, text)
        comment = {"issue_url": "issue", "author_association": "MEMBER", "created_at": "t", "updated_at": "t",
                   "body": text.split("```")[1]}
        self.assertEqual(evidence.approval_problems(comment, "issue", self.TARGET_ID, evidence.APPROVED_REF),
                         ["the comment names no baseline owner by @login"])


if __name__ == "__main__":
    unittest.main()
