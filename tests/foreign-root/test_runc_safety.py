"""Exercise only the recovery harness's runc routing with fake observations."""
import contextlib
import io
import json
import sys
import unittest
from unittest.mock import Mock, patch

import recovery
import run_host


class RuncSafetyTest(unittest.TestCase):
    def test_unapproved_default_does_not_probe_or_move_host_programs(self):
        lab = Mock()
        lab.operator.side_effect = AssertionError("host operator must not be called")
        lab.scud.side_effect = AssertionError("no probe without disposable approval")
        log = io.StringIO()
        with contextlib.redirect_stdout(log), patch.object(recovery, "Subject") as subject:
            result = recovery.check_runc(lab)
        lab.operator.assert_not_called()
        lab.scud.assert_not_called()
        subject.assert_not_called()
        self.assertEqual(result["verdict"], "Not run")
        self.assertIn("approved", result["reason"])
        self.assertEqual(json.loads(log.getvalue()), result)

    @staticmethod
    def report(*, selected="runc 1.2.3", version="4.9.3", problems=None, status="success",
               backend="podman", cycle=None):
        return {"status": status, "payload": {"runtime": {
            "backend": backend, "ociRuntime": selected, "version": version, "cycle": cycle,
            "problems": [] if problems is None else problems}}}

    def observe(self, report=None, *, unreadable=False):
        lab = Mock()
        lab.operator.side_effect = AssertionError("host operator must not be called")
        if unreadable:
            lab.scud.side_effect = recovery.Failed("doctor failed")
        else:
            lab.scud.return_value = report
        steps = Mock()
        log = io.StringIO()
        with (contextlib.redirect_stdout(log),
              patch.object(recovery, "Subject", steps.subject),
              patch.object(recovery, "there_and_back", steps.there_and_back),
              patch.object(recovery, "lost", steps.lost),
              patch.object(recovery, "retire", steps.retire)):
            result = recovery.check_runc(lab, approved_disposable=True)
        lab.operator.assert_not_called()
        lab.scud.assert_called_once_with("doctor")
        self.assertEqual(json.loads(log.getvalue().splitlines()[-1]), result)
        return result, steps, lab

    def test_approved_but_ineligible_host_is_explicitly_not_run(self):
        for report in (self.report(selected="crun 1.14.1"),
                       self.report(selected="youki 0.5.0"),
                       self.report(selected="runc "),
                       self.report(selected=None),
                       self.report(version="5.8.0"),
                       self.report(version=None),
                       self.report(problems=[{"code": "runtime-not-rootless"}]),
                       self.report(status="rejected"),
                       self.report(backend="other"),
                       self.report(cycle={"states": ["created"]}),
                       {"status": "success", "payload": {"runtime": {}}},
                       None):
            with self.subTest(report=report):
                result, steps, _ = self.observe(report)
                self.assertEqual(result["verdict"], "Not run")
                self.assertEqual(steps.mock_calls, [])
        result, steps, _ = self.observe(unreadable=True)
        self.assertEqual(result["verdict"], "Not run")
        self.assertEqual(steps.mock_calls, [])

    def test_approved_naturally_qualified_runc_routes_existing_sequence(self):
        from unittest.mock import call
        for version in ("4.9.3", "6.2.1"):
            with self.subTest(version=version):
                result, steps, lab = self.observe(self.report(version=version))
                self.assertEqual(result["verdict"], "Pass")
                self.assertEqual(steps.mock_calls, [
                    call.subject(lab, recovery.UBUNTU),
                    call.there_and_back(steps.subject.return_value),
                    call.lost(steps.subject.return_value),
                    call.retire(steps.subject.return_value),
                ])

    def test_ordinary_recovery_never_grants_runc_disposable_approval(self):
        lab = Mock()
        with (patch.object(sys, "argv", ["run_host.py", "recovery"]),
              patch.object(run_host, "Lab", return_value=lab),
              patch.object(run_host, "check_recovery") as general,
              patch.object(run_host, "check_runc") as runc):
            run_host.main()
        general.assert_called_once_with(lab)
        runc.assert_called_once_with(lab)

    def test_explicit_mode_cannot_return_success_for_not_run(self):
        for verdict, status in (("Not run", 2), ("Pass", 0)):
            with self.subTest(verdict=verdict):
                lab = Mock()
                with (patch.object(sys, "argv", ["run_host.py", "runc-only-disposable-approved"]),
                      patch.object(run_host, "Lab", return_value=lab),
                      patch.object(run_host, "check_recovery") as general,
                      patch.object(run_host, "check_runc", return_value={"verdict": verdict}) as runc,
                      self.assertRaises(SystemExit) as ended):
                    run_host.main()
                general.assert_not_called()
                runc.assert_called_once_with(lab, approved_disposable=True)
                self.assertEqual(ended.exception.code, status)



if __name__ == "__main__":
    unittest.main()
