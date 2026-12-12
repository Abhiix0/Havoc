"""HAVOC-owned local process and isolation probe."""
import errno
import os
from pathlib import Path
import sys
import time


def expect_read_only(path):
    try:
        path.write_text("HAVOC isolation probe", encoding="utf-8")
    except OSError as error:
        assert error.errno == errno.EROFS, error
    else:
        raise AssertionError("unexpected writable filesystem")


assert os.getuid() == os.getgid() == 65534
assert Path.cwd() == Path("/workspace")
assert not Path("/var/run/docker.sock").exists()
assert not Path("/havoc-host-only-canary").exists()
assert set(os.listdir("/sys/class/net")) == {"lo"}
status = dict(line.split(":", 1) for line in Path("/proc/self/status").read_text().splitlines())
assert int(status["CapEff"], 16) == 0
assert status["NoNewPrivs"].strip() == "1"
assert status["Seccomp"].strip() == "2"
assert Path("/sys/fs/cgroup/memory.max").read_text().strip() == "67108864"
assert Path("/sys/fs/cgroup/pids.max").read_text().strip() == "16"
quota, period = map(int, Path("/sys/fs/cgroup/cpu.max").read_text().split())
assert quota * 2 == period
assert os.statvfs("/tmp").f_blocks * os.statvfs("/tmp").f_frsize == 16 * 1024 * 1024
expect_read_only(Path("/workspace/.havoc-probe-write"))
expect_read_only(Path("/.havoc-probe-write"))
token = Path("/tmp/havoc-probe")
token.write_text("temporary", encoding="utf-8")
assert token.read_text(encoding="utf-8") == "temporary"
token.unlink()
print("Verified non-root, no network interface beyond loopback, read-only roots, seccomp, capabilities and cgroup limits.")
if sys.argv[1] == "wait":
    time.sleep(60)
