"""Exercise only the recovery harness's runc routing with fake observations."""
import contextlib
import io
import json
import subprocess
import sys
import unittest
from types import SimpleNamespace
from unittest.mock import Mock, patch

import recovery
import run_host
from lifecycle import Lab


class RuncSafetyTest(unittest.TestCase):
    def test_unapproved_default_does_not_probe_or_move_host_programs(self):
        lab = Mock()
        lab.operator.side_effect = AssertionError("host operator must not be called")
        lab.scud.side_effect = AssertionError("no probe without disposable approval")
        lab.user.side_effect = AssertionError("no probe without disposable approval")
        log = io.StringIO()
        with contextlib.redirect_stdout(log), patch.object(recovery, "Subject") as subject:
            result = recovery.check_runc(lab)
        lab.operator.assert_not_called()
        lab.scud.assert_not_called()
        lab.user.assert_not_called()
        subject.assert_not_called()
        self.assertEqual(result["verdict"], "Not run")
        self.assertIn("approved", result["reason"])
        self.assertIsNone(result["doctorExitStatus"])
        self.assertEqual(json.loads(log.getvalue()), result)

    @staticmethod
    def report(*, selected="runc 1.2.3", version="4.9.3", problems=None, status="success",
               backend="podman", cycle=None, diagnostics=None):
        return {"status": status, "diagnostics": [] if diagnostics is None else diagnostics,
                "payload": {"runtime": {
            "backend": backend, "ociRuntime": selected, "version": version, "cycle": cycle,
            "problems": [] if problems is None else problems}}}

    def observe(self, report=None, *, unreadable=False, returncode=0, output=None, missing_status=False):
        user = Mock()
        operator = Mock(side_effect=AssertionError("host operator must not be called"))
        if unreadable:
            user.side_effect = recovery.Failed("doctor failed")
        else:
            stdout = json.dumps(report) if output is None else output
            user.return_value = (SimpleNamespace(stdout=stdout) if missing_status else
                                 subprocess.CompletedProcess(["scud", "env", "doctor", "--json"],
                                                             returncode, stdout, ""))
        lab = Lab(user, operator)
        steps = Mock()
        log = io.StringIO()
        with (contextlib.redirect_stdout(log),
              patch.object(recovery, "Subject", steps.subject),
              patch.object(recovery, "there_and_back", steps.there_and_back),
              patch.object(recovery, "lost", steps.lost),
              patch.object(recovery, "retire", steps.retire)):
            result = recovery.check_runc(lab, approved_disposable=True)
        operator.assert_not_called()
        user.assert_called_once_with("scud env doctor --json")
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
                       self.report(diagnostics=[{"code": "runtime-not-rootless"}]),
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
                self.assertEqual(result["doctorExitStatus"], 0)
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

    def test_actual_lab_nonzero_doctor_status_cannot_authorize_recovery(self):
        for status in (7, -9, None, False, "0", 0.0):
            with self.subTest(status=status):
                result, steps, _ = self.observe(self.report(), returncode=status)
                self.assertEqual(result["verdict"], "Not run")
                self.assertIn("exit", result["reason"])
                self.assertEqual(result["doctorExitStatus"], status if type(status) is int else None)
                self.assertEqual(steps.mock_calls, [])
        result, steps, _ = self.observe(self.report(), missing_status=True)
        self.assertEqual(result["verdict"], "Not run")
        self.assertIsNone(result["doctorExitStatus"])
        self.assertEqual(steps.mock_calls, [])

    def test_success_status_cannot_authorize_malformed_output(self):
        for output in ("", "not json", "{", "null", "[]"):
            with self.subTest(output=output):
                result, steps, _ = self.observe(output=output)
                self.assertEqual(result["verdict"], "Not run")
                self.assertEqual(result["doctorExitStatus"], 0)
                self.assertEqual(steps.mock_calls, [])

    def test_explicit_mode_nonzero_actual_lab_returns_not_run_exit_two(self):
        user = Mock(return_value=subprocess.CompletedProcess(
            ["scud", "env", "doctor", "--json"], 7, json.dumps(self.report()), ""))
        operator = Mock(side_effect=AssertionError("host operator must not be called"))
        lab = Lab(user, operator)
        log = io.StringIO()
        with (patch.object(sys, "argv", ["run_host.py", "runc-only-disposable-approved"]),
              patch.object(run_host, "Lab", return_value=lab),
              patch.object(recovery, "Subject") as subject,
              patch.object(recovery, "there_and_back") as there_and_back,
              patch.object(recovery, "lost") as lost,
              patch.object(recovery, "retire") as retire,
              contextlib.redirect_stdout(log),
              self.assertRaises(SystemExit) as ended):
            run_host.main()
        self.assertEqual(ended.exception.code, 2)
        result = json.loads(log.getvalue())
        self.assertEqual(result["verdict"], "Not run")
        self.assertEqual(result["doctorExitStatus"], 7)
        user.assert_called_once_with("scud env doctor --json")
        for untouched in (operator, subject, there_and_back, lost, retire):
            untouched.assert_not_called()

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


    def test_unknown_or_extra_mode_refuses_before_any_host_setup(self):
        # An approval typo must never become the no-argument native suite.
        for args in (["runc-only-disposable-approve"],
                     ["runc-only-disposable-approved", "extra"],
                     ["recovery", "extra"], ["--help"], [""]):
            with self.subTest(args=args), contextlib.ExitStack() as stack:
                stack.enter_context(patch.object(sys, "argv", ["run_host.py", *args]))
                stack.enter_context(contextlib.redirect_stderr(io.StringIO()))
                names = ("Lab", "pins", "shell", "check", "check_packages", "without_ids", "few_inodes",
                         "check_distributions", "check_every_root", "add_user", "check_routing", "check_slice",
                         "check_exports", "check_fedora_exports", "check_recovery", "check_repair", "check_runc")
                fakes = [stack.enter_context(patch.object(run_host, name)) for name in names]
                with self.assertRaises(SystemExit) as ended:
                    run_host.main()
                self.assertEqual(ended.exception.code, 2)
                for fake in fakes:
                    fake.assert_not_called()

    def test_no_arguments_preserve_the_ordinary_runner_suite(self):
        from unittest.mock import call
        calls = Mock()
        lab = Mock()
        calls.shell.return_value.stdout = "kvm\n"
        with (patch.object(sys, "argv", ["run_host.py"]),
              patch.object(run_host, "Lab", return_value=lab) as lab_factory,
              patch.object(run_host, "pins", calls.pins),
              patch.object(run_host, "shell", calls.shell),
              patch.object(run_host, "check", calls.check),
              patch.object(run_host, "check_packages", calls.check_packages),
              patch.object(run_host, "without_ids", calls.without_ids),
              patch.object(run_host, "few_inodes", calls.few_inodes)):
            run_host.main()
        lab_factory.assert_called_once_with(calls.shell, calls.shell)
        self.assertEqual(calls.mock_calls, [call.pins(), call.shell("systemd-detect-virt --vm"),
                                           call.check(lab, "virtual-machine", "kvm"),
                                           call.check_packages(lab), call.without_ids(lab), call.few_inodes(lab)])



if __name__ == "__main__":
    unittest.main()
