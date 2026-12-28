"""Fixed synchronous pytest adapter. Disabled pending approved real-wheel acceptance."""
import contextlib
import json
import os
from pathlib import Path
import re
import sys


class Discard:
    def write(self, value):
        return len(value)

    def flush(self):
        pass


class Reports:
    def __init__(self):
        self.collected = {}
        self.collection_error = False
        self.invalid = False

    def pytest_collectreport(self, report):
        if report.failed or report.skipped:
            self.collection_error = True

    def pytest_collection_finish(self, session):
        for item in session.items:
            name = item.nodeid
            if (len(self.collected) >= 64 or name in self.collected or len(name) > 160
                    or not re.fullmatch(r"(?:[a-zA-Z0-9_-]+/)*[a-zA-Z0-9_-]+[.]py(?:::[a-zA-Z0-9_]+)+(?:\[[a-zA-Z0-9_-]+\])?", name)):
                self.invalid = True
                raise ValueError("Unsupported or duplicate test identity")
            self.collected[name] = {}

    def record(self, report, error):
        phases = self.collected.get(report.nodeid)
        if phases is None or report.when in phases or report.when not in ("setup", "call", "teardown"):
            self.invalid = True
            return
        if hasattr(report, "wasxfail"):
            outcome = "expectedFailure" if report.skipped else "unexpectedSuccess"
        elif report.skipped:
            outcome = "skipped"
        elif report.passed and error is None:
            outcome = "passed"
        elif report.failed and report.when == "call" and isinstance(error, AssertionError):
            outcome = "assertionFailure"
        else:
            outcome = "error"
        phases[report.when] = outcome

    def frame(self, code):
        status = "complete"
        if self.collection_error or code == 4:
            status = "discoveryError"
        elif self.invalid or code not in (0, 1, 5) or (code == 5) != (not self.collected):
            status = "incomplete"
        executed = []
        for name, phases in sorted(self.collected.items()):
            if phases.get("teardown") != "passed" or "setup" not in phases:
                status = "incomplete"
                outcome = "error"
            elif phases["setup"] == "passed":
                outcome = phases.get("call")
                if outcome is None:
                    status = "incomplete"
            elif phases["setup"] in ("skipped", "expectedFailure") and "call" not in phases:
                outcome = phases["setup"]
            else:
                outcome = "error"
            executed.append([name, outcome])
        failed = any(outcome in ("error", "assertionFailure", "unexpectedSuccess")
                     for _, outcome in executed)
        if status == "complete" and (code == 1) != failed:
            status = "incomplete"
        return {"status": status, "discovered": sorted(self.collected), "executed": executed}


def run():
    target, = sys.argv[1:]
    if target not in (".", "tests"):
        raise ValueError("Invalid target")
    os.chdir("/workspace")
    for config in ("pytest.ini", ".pytest.ini", "pyproject.toml", "tox.ini", "setup.cfg", "pytest.toml", ".pytest.toml"):
        if Path(config).exists():
            raise ValueError("Unsupported configuration")
    os.environ["PYTEST_DISABLE_PLUGIN_AUTOLOAD"] = "1"
    os.environ.pop("PYTEST_ADDOPTS", None)
    os.environ.pop("PYTEST_PLUGINS", None)
    sys.path.append("/dependencies")
    import pytest
    if not Path(pytest.__file__).is_relative_to("/dependencies"):
        raise ImportError("Unverified pytest")
    sys.path.insert(0, "/workspace")

    class Plugin(Reports):
        @pytest.hookimpl(hookwrapper=True, tryfirst=True)
        def pytest_runtest_makereport(self, item, call):
            outcome = yield
            self.record(outcome.get_result(), call.excinfo.value if call.excinfo else None)

    plugin = Plugin()
    code = pytest.main(["-c", "/dev/null", "--rootdir=/workspace", "--confcutdir=/workspace",
                        "-p", "no:cacheprovider", "-p", "no:terminal", "--assert=plain",
                        "--basetemp=/tmp/havoc-pytest", target], plugins=[plugin])
    return plugin.frame(int(code))


if __name__ == "__main__":
    with contextlib.redirect_stdout(Discard()), contextlib.redirect_stderr(Discard()):
        try:
            result = run()
        except (Exception, SystemExit):
            result = {"status": "discoveryError", "discovered": [], "executed": []}
    frame = "HAVOC_PYTEST_V1:" + json.dumps(result, separators=(",", ":"))
    if len(frame) >= 16384:
        frame = 'HAVOC_PYTEST_V1:{"status":"incomplete","discovered":[],"executed":[]}'
    print(frame, flush=True)
