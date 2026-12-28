"""Synthetic report validation only. Does not load pytest or project code."""
from pathlib import Path
import sys
from types import SimpleNamespace
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "src"))
from pytest_runner import Reports


class Adapter(unittest.TestCase):
    def test_phase_and_exit_comparison(self):
        for phase, error, status, result in [
                ("call", AssertionError(), "complete", "assertionFailure"),
                ("call", ValueError(), "complete", "error"),
                ("setup", AssertionError(), "complete", "error"),
                ("teardown", AssertionError(), "incomplete", "error"),
                (None, None, "complete", "passed")]:
            plugin = Reports()
            item = SimpleNamespace(nodeid="tests/test_example.py::test_case[one]")
            plugin.pytest_collection_finish(SimpleNamespace(items=[item]))
            for when in ("setup", "call", "teardown"):
                if phase == "setup" and when == "call":
                    continue
                failed = phase == when
                plugin.record(SimpleNamespace(nodeid=item.nodeid, when=when,
                              failed=failed, passed=not failed, skipped=False), error if failed else None)
            frame = plugin.frame(int(error is not None))
            self.assertEqual(frame["status"], status)
            self.assertEqual(frame["executed"], [[item.nodeid, result]])
            self.assertEqual(plugin.frame(2)["status"], "incomplete")
            self.assertEqual(plugin.frame(int(error is None))["status"], "incomplete")

    def test_no_tests_duplicate_and_collection_failure(self):
        plugin = Reports()
        self.assertEqual(plugin.frame(5)["discovered"], [])
        plugin.pytest_collectreport(SimpleNamespace(failed=True))
        self.assertEqual(plugin.frame(2)["status"], "discoveryError")
        item = SimpleNamespace(nodeid="test_file.py::test_a")
        with self.assertRaises(ValueError):
            Reports().pytest_collection_finish(SimpleNamespace(items=[item, item]))


if __name__ == "__main__":
    unittest.main()
