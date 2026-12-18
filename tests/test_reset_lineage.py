"""Offline checks: python3 -B -m unittest discover -s tests -v."""

from dataclasses import replace
import unittest

from reset_lineage import Backing, FileId, PreparedReset, Run, matches_fixture


RESET = Backing("reset", FileId(1, 2), "a" * 64)
VENDOR = Backing("vendor", FileId(1, 3), "b" * 64)
SEALED = PreparedReset((RESET, VENDOR), "c" * 64)
CLI = Run("cli", "run-1", FileId(1, 4), (RESET, VENDOR), "c" * 64)
GUI = Run("gui", "run-2", FileId(1, 5), (RESET, VENDOR), "c" * 64)


class ResetLineageFixtures(unittest.TestCase):
    def test_each_run_restores_the_exact_sealed_reset(self):
        self.assertTrue(matches_fixture(SEALED, (CLI, GUI)))

    def test_flat_reset_is_a_separate_declared_fixture(self):
        flat = replace(SEALED, backing_chain=(RESET,))
        self.assertTrue(matches_fixture(flat, (
            replace(CLI, backing_chain=(RESET,)),
            replace(GUI, backing_chain=(RESET,)),
        )))

    def test_reordered_and_undeclared_backing_nodes_do_not_match(self):
        for chain in (
            (VENDOR, RESET),
            (RESET, VENDOR, Backing("extra", FileId(1, 6), "d" * 64)),
            (VENDOR,),
            (RESET,),
            (),
        ):
            with self.subTest(chain=chain):
                self.assertFalse(matches_fixture(SEALED, (
                    CLI, replace(GUI, backing_chain=chain),
                )))

    def test_same_digest_does_not_substitute_a_different_reset_file(self):
        copied_reset = replace(RESET, file_id=FileId(1, 6))
        self.assertFalse(matches_fixture(SEALED, (
            CLI, replace(GUI, backing_chain=(copied_reset, VENDOR)),
        )))

    def test_distinct_run_ids_do_not_make_a_reused_overlay_fresh(self):
        self.assertFalse(matches_fixture(SEALED, (CLI, replace(GUI, overlay=CLI.overlay))))

    def test_overlay_cannot_reuse_a_backing_file(self):
        for backing in (RESET, VENDOR):
            with self.subTest(backing=backing.role):
                self.assertFalse(matches_fixture(SEALED, (
                    CLI, replace(GUI, overlay=backing.file_id),
                )))

    def test_run_ids_and_cli_gui_kinds_must_be_distinct(self):
        self.assertFalse(matches_fixture(SEALED, (CLI, replace(GUI, run_id=CLI.run_id))))
        self.assertFalse(matches_fixture(SEALED, (CLI, replace(GUI, kind=CLI.kind))))
        self.assertFalse(matches_fixture(SEALED, (CLI,)))

    def test_inventory_must_match_post_tool_seal_for_both_runs(self):
        for bad in ("", "d" * 64):
            with self.subTest(bad=bad):
                self.assertFalse(matches_fixture(SEALED, (
                    CLI, replace(GUI, restored_inventory_sha256=bad),
                )))
                self.assertFalse(matches_fixture(SEALED, (
                    replace(CLI, restored_inventory_sha256=bad), GUI,
                )))

    def test_matching_but_malformed_seal_and_readbacks_do_not_qualify(self):
        for malformed in (
            (replace(RESET, sha256="missing"), VENDOR),
            (replace(RESET, role="other"), VENDOR),
            (RESET, replace(VENDOR, file_id=RESET.file_id)),
            (RESET, replace(VENDOR, sha256=RESET.sha256)),
        ):
            with self.subTest(malformed=malformed):
                self.assertFalse(matches_fixture(
                    replace(SEALED, backing_chain=malformed),
                    (replace(CLI, backing_chain=malformed), replace(GUI, backing_chain=malformed)),
                ))

    def test_incomplete_or_ambiguous_readback_holds(self):
        for malformed in ("", " ", None):
            with self.subTest(malformed=malformed):
                self.assertFalse(matches_fixture(SEALED, (CLI, replace(GUI, run_id=malformed))))
        self.assertFalse(matches_fixture(SEALED, (CLI, replace(GUI, backing_chain=None))))
        self.assertFalse(matches_fixture(SEALED, (CLI, replace(GUI, overlay=FileId(1, True)))))
        self.assertFalse(matches_fixture(SEALED, (CLI, replace(GUI, overlay=FileId(1, 0)))))
        bool_backing = replace(RESET, file_id=FileId(True, 2))
        self.assertFalse(matches_fixture(SEALED, (
            CLI, replace(GUI, backing_chain=(bool_backing, VENDOR)),
        )))
        self.assertFalse(matches_fixture(SEALED, (CLI, object())))


if __name__ == "__main__":
    unittest.main()
