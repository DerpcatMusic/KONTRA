import json
import unittest

from au_validation import crash_summary, validation


class AuValidationTests(unittest.TestCase):
    def test_logic_can_report_a_crash_after_the_success_marker(self):
        text = "* * PASS\nAU VALIDATION SUCCEEDED.\nvalidation result: crashed validation"
        self.assertEqual(validation(text)["verdict"], "success_marker_then_crash")
        passed = "AU VALIDATION SUCCEEDED."
        self.assertEqual(validation(passed, -6)["verdict"], "success_marker_then_crash")
        for status in (134, 139):
            self.assertEqual(validation(passed, status)["verdict"], "success_marker_then_crash")
        self.assertEqual(validation(passed, 1)["verdict"], "success_marker_then_failure")
        self.assertEqual(validation(passed, timed_out=True)["verdict"], "success_marker_then_timeout")
        self.assertEqual(validation(passed)["verdict"], "exit_unknown")
        self.assertEqual(validation("", 0)["verdict"], "missing_success_marker")
        self.assertEqual(validation(passed, 0)["verdict"], "passed")

    def test_two_object_ips_exposes_only_known_module_labels_and_binary_relative_data(self):
        private = "PersonalNameAndProject"
        report = {
            "procPath": "/Users/" + private,
            "exception": {"type": "EXC_BAD_ACCESS", "signal": "SIGSEGV", "codes": private},
            "usedImages": [
                {"name": private, "uuid": private},
                {"path": "/Users/" + private + "/KONTRA.component/Contents/MacOS/KONTRA",
                 "arch": "arm64", "uuid": "01234567-1234-1234-1234-123456789abc"},
            ],
            "threads": [{}, {"triggered": True, "frames": [
                {"imageIndex": 0, "imageOffset": 1001, "symbol": private},
                {"imageIndex": 1, "imageOffset": 381, "symbol": private},
                {"imageIndex": -1, "imageOffset": 555},
            ]}],
        }
        output = crash_summary(json.dumps({"incident_id": private}) + "\n" + json.dumps(report))
        self.assertNotIn(private, json.dumps(output))
        self.assertEqual(output["faulting_thread_frames"], [
            {"module": "other"},
            {"module": "KONTRA", "offset": 381, "arch": "arm64",
             "binary_uuid": "01234567-1234-1234-1234-123456789abc"},
            {"module": "unknown"},
        ])
        report["usedImages"][1]["uuid"] = None
        report["exception"]["signal"] = "SIGKILL"
        output = crash_summary(json.dumps(report))
        self.assertNotIn("binary_uuid", output["faulting_thread_frames"][1])
        self.assertEqual(output["signal"], "SIGKILL")
        report["faultingThread"] = -1
        with self.assertRaises(ValueError):
            crash_summary(json.dumps(report))
