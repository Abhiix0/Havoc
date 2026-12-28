"""Run the approved unittest discovery workload. Supplied as an isolated Python -c argument."""
import contextlib
import json
import os
import sys
import unittest

MAX_TESTS = 64
PREFIX = "HAVOC_UNITTEST_V1:"


class Discard:
    def write(self, value):
        return len(value)

    def flush(self):
        pass


class Result(unittest.TestResult):
    def __init__(self, discovered):
        super().__init__()
        self.discovered = set(discovered)
        self.executed = {}
        self.incomplete = False

    def startTest(self, test):
        super().startTest(test)
        identity = test.id()
        if identity not in self.discovered or identity in self.executed:
            self.incomplete = True
            self.stop()
        else:
            self.executed[identity] = None

    def record(self, test, outcome):
        identity = test.id()
        if identity not in self.executed or self.executed[identity] is not None:
            self.incomplete = True
            self.stop()
        else:
            self.executed[identity] = outcome

    def addSuccess(self, test):
        self.record(test, "passed")

    def addFailure(self, test, error):
        self.record(test, "assertionFailure")

    def addError(self, test, error):
        self.record(test, "importError" if issubclass(error[0], ImportError) else "error")

    def addSkip(self, test, reason):
        self.record(test, "skipped")

    def addExpectedFailure(self, test, error):
        self.record(test, "expectedFailure")

    def addUnexpectedSuccess(self, test):
        self.record(test, "unexpectedSuccess")

    def addSubTest(self, test, subtest, error):
        if error is not None:
            self.incomplete = True
            self.stop()


def run():
    start = sys.argv[-1]
    wheels = sys.argv[1:-1] == ["verified-wheels-v1"]
    if sys.argv[1:-1] and not wheels:
        raise ValueError("Unsupported runner mode")
    if start not in (".", "tests"):
        return {"status": "incomplete", "discovered": [], "executed": []}
    os.chdir("/workspace")
    if wheels:
        if not os.path.isdir("/dependencies"):
            raise ImportError("Missing verified wheel mount")
        sys.path.append("/dependencies")
    sys.path.insert(0, "/workspace")
    loader = unittest.TestLoader()
    suite = loader.discover(start_dir=start, pattern="test_*.py")
    if loader.errors:
        return {"status": "discoveryError", "discovered": [], "executed": []}

    discovered = []
    pending = [iter((suite,))]
    visited = 0
    while pending:
        node = next(pending[-1], None)
        if node is None:
            pending.pop()
            continue
        visited += 1
        if visited > MAX_TESTS * 4 or len(pending) > 16:
            return {"status": "incomplete", "discovered": [], "executed": []}
        if isinstance(node, unittest.TestSuite):
            pending.append(iter(node))
        elif isinstance(node, unittest.TestCase):
            identity = node.id()
            if (len(discovered) == MAX_TESTS or not isinstance(identity, str)
                    or len(identity) > 160 or identity in discovered):
                return {"status": "incomplete", "discovered": [], "executed": []}
            discovered.append(identity)
        else:
            return {"status": "incomplete", "discovered": [], "executed": []}

    result = Result(discovered)
    suite.run(result)
    status = "complete"
    if result.incomplete or set(result.executed) != set(discovered) or None in result.executed.values():
        status = "incomplete"
    return {"status": status, "discovered": sorted(discovered), "executed": sorted(result.executed.items())}


protocol = sys.stdout
with contextlib.redirect_stdout(Discard()), contextlib.redirect_stderr(Discard()):
    try:
        observation = run()
    except ImportError:
        observation = {"status": "discoveryError", "discovered": [], "executed": []}
    except (Exception, SystemExit):
        observation = {"status": "incomplete", "discovered": [], "executed": []}
protocol.write(PREFIX + json.dumps(observation, separators=(",", ":")) + "\n")
protocol.flush()
