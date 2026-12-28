class Service:
    """Manage only the exact child created by this fixture."""
    def __init__(self, cancel):
        self.cancel = cancel
        self.process = None
        self.state = "stopped"

    def start(self):
        if self.process is not None or self.cancel.is_set():
            raise RuntimeError("service start refused")
        self.state = "starting"
        self.process = subprocess.Popen(
            [sys.executable, "-I", "-B", "/workspace/runtime.py", "dependency"],
            stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        )
        until = time.monotonic() + 3.0
        observed = "no reply"
        while time.monotonic() < until and not self.cancel.is_set():
            if self.process.poll() is not None:
                break
            try:
                reply = request(DEPENDENCY_PORT, 0.20)
                observed = f"HTTP {reply[0]} with {len(reply[1])} bytes"
                if reply == (200, BODY) and self.process.poll() is None:
                    self.state = "ready"
                    return
            except (OSError, http.client.HTTPException) as error:
                observed = f"{type(error).__name__} {getattr(error, 'errno', None)}"
            self.cancel.wait(0.02)
        raise RuntimeError(f"service readiness failed; child status {self.process.poll()}; {observed}")

    def stop(self, force=False, cleanup=False):
        process = self.process
        if process is None:
            if cleanup:
                return
            raise RuntimeError("service ownership unavailable")
        if process.poll() is None:
            if force:
                process.kill()
            else:
                process.terminate()
            try:
                process.wait(timeout=0.35)
            except subprocess.TimeoutExpired:
                if not cleanup:
                    raise RuntimeError("service termination was not verified") from None
                process.kill()
                process.wait(timeout=0.35)
        elif not cleanup:
            raise RuntimeError("owned service already exited")
        self.process = None
        self.state = "stopped"



def attempt(index, number, timeout):
    started = time.monotonic_ns()
    status = None
    try:
        status, body = request(PROXY_PORT, timeout)
        if status != 200:
            kind = "status"
        elif json.loads(body) == {"value": 42}:
            kind = "ok"
        else:
            kind = "invalid"
    except TimeoutError:
        kind = "timeout"
    except (ConnectionError, http.client.HTTPException):
        kind = "interrupted"
    except ValueError:
        kind = "invalid"
    return {
        "index": index, "attempt": number, "status": status, "kind": kind,
        "durationMs": (time.monotonic_ns() - started) // 1_000_000,
    }


def run(fixture, fault, positions, delay_ms):
    cancel = threading.Event()
    signal.signal(signal.SIGTERM, lambda *_: cancel.set())
    service = Service(cancel)
    server = LocalServer((LOOPBACK, PROXY_PORT), Proxy)
    state = server.state = {
        "count": 0, "budget": 10, "events": [], "fault": fault,
        "schedule": positions, "delay": delay_ms / 1000, "cancel": cancel, "service": service,
    }
    thread = None
    requests, application, restorations = [], [], []
    try:
        service.start()
        thread = threading.Thread(target=server.serve_forever, kwargs={"poll_interval": 0.03})
        thread.start()
        for index in range(1, 6):
            if cancel.is_set():
                return 2
            first = attempt(index, 1, 0.12)
            requests.append(first)
            last = first
            if first["kind"] != "ok" and fixture == "defensive" and not cancel.is_set():
                last = attempt(index, 2, 0.32)
                requests.append(last)
            application.append("available" if last["kind"] == "ok" else
                               "degraded" if fixture == "defensive" else "failed")
            if service.state == "stopped" and not cancel.is_set():
                started = time.monotonic_ns()
                service.start()
                restorations.append({
                    "afterRequest": index,
                    "durationMs": (time.monotonic_ns() - started) // 1_000_000,
                })
    finally:
        cancel.set()
        if thread is not None:
            server.shutdown()
            thread.join(timeout=0.5)
        server.server_close()
        service.stop(cleanup=True)
    print(json.dumps({
        "requests": requests, "faults": state["events"], "application": application,
        "restorations": restorations,
    }, separators=(",", ":")), flush=True)
    return 1 if fault == "baseline" and application != ["available"] * 5 else 0


def main():
    # These are additional fixture assertions. Docker configuration is verified before launch.
    if sys.platform != "linux" or os.getuid() != 65534 or set(os.listdir("/sys/class/net")) != {"lo"}:
        print("runtime fixture isolation check failed", file=sys.stderr)
        return 3
    if sys.argv[1:] == ["dependency"]:
        with LocalServer((LOOPBACK, DEPENDENCY_PORT), Dependency) as server:
            server.serve_forever()
        return 0
    if len(sys.argv) != 5:
        return 3
    fixture, fault, positions, delay = sys.argv[1:]
    if fixture not in ("defensive", "fragile"):
        return 3
    schedules = {
        "baseline": ("-", "0"), "latency": ("2", "200"), "intermittent": ("2,4", "0"),
        "unavailableResponse": ("2", "0"), "interruptedConnection": ("2", "0"),
        "malformedBody": ("2", "0"), "dependencyUnavailable": ("2", "0"), "terminateService": ("2", "0"),
    }
    if schedules.get(fault) != (positions, delay):
        return 3
    try:
        return run(fixture, fault, [] if positions == "-" else [int(i) for i in positions.split(",")], int(delay))
    except (OSError, RuntimeError, ValueError, subprocess.SubprocessError) as error:
        if isinstance(error, RuntimeError):
            print(str(error), file=sys.stderr)
        print(f"runtime fixture startup or lifecycle failed: {type(error).__name__} {getattr(error, 'errno', None)}", file=sys.stderr)
        return 3


if __name__ == "__main__":
    raise SystemExit(main())
