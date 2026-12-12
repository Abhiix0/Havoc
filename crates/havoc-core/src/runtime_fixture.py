"""Loopback-only HTTP fixture protocol. Inputs are fixed by the native runtime plan."""
import http.client
import json
import os
import signal
import threading
import socket
import subprocess
import sys
import time
from http.server import BaseHTTPRequestHandler, HTTPServer

LOOPBACK = "127.0.0.1"
PROXY_PORT = 18081
DEPENDENCY_PORT = 18082
ROUTE = "/value"
LIMIT = 128
BODY = b'{"value":42}'


class LocalServer(HTTPServer):
    request_queue_size = 2
    allow_reuse_address = True

    def get_request(self):
        connection, address = super().get_request()
        connection.settimeout(0.4)
        return connection, address


class Handler(BaseHTTPRequestHandler):
    def log_message(self, *_args):
        pass

    def reply(self, code, body):
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.send_header("Connection", "close")
        self.end_headers()
        self.wfile.write(body)
        self.close_connection = True

    def eligible(self, port):
        return (
            self.path == ROUTE
            and self.headers.get_all("Host") == [f"{LOOPBACK}:{port}"]
            and not any(header in self.headers for header in
                        ("Transfer-Encoding", "Content-Length", "Authorization", "Proxy-Authorization"))
            and sum(len(k) + len(v) for k, v in self.headers.items()) <= 512
        )

    def do_CONNECT(self):
        self.reply(405, b"")


class Dependency(Handler):
    def do_GET(self):
        if self.eligible(DEPENDENCY_PORT):
            self.reply(200, BODY)
        else:
            self.reply(400, b"")


def request(port, timeout):
    if port not in (PROXY_PORT, DEPENDENCY_PORT):
        raise ValueError("unsupported fixture port")
    connection = http.client.HTTPConnection(LOOPBACK, port, timeout=timeout)
    try:
        connection.request("GET", ROUTE)
        with connection.getresponse() as response:
            body = response.read(LIMIT + 1)
            if len(body) > LIMIT:
                raise ValueError("oversized fixture body")
            return response.status, body
    finally:
        connection.close()


class Proxy(Handler):
    def do_GET(self):
        if not self.eligible(PROXY_PORT):
            self.reply(400, b"")
            return
        state = self.server.state
        if state["count"] >= state["budget"]:
            self.reply(429, b"")
            return
        state["count"] += 1
        index = state["count"]
        scheduled = index in state["schedule"]
        event = {"request": index, "state": "scheduled" if scheduled else "skipped"}
        state["events"].append(event)
        fault = state["fault"] if scheduled else None
        try:
            if fault == "interruptedConnection":
                self.close_connection = True
                self.connection.shutdown(socket.SHUT_RDWR)
                event["state"] = "activated"
                return
            if fault in ("dependencyUnavailable", "terminateService"):
                try:
                    state["service"].stop(force=fault == "terminateService")
                except RuntimeError:
                    event["state"] = "failed"
                    self.reply(503, b"")
                    return
                event["lifecycle"] = "terminated" if fault == "terminateService" else "stopped"
                event["state"] = "activated"
                self.reply(503, b'{"unavailable":true}')
                return
            if fault in ("unavailableResponse", "intermittent"):
                self.reply(503, b'{"unavailable":true}')
            elif fault == "malformedBody":
                self.reply(200, b'{"value":')
            else:
                if fault == "latency" and state["cancel"].wait(state["delay"]):
                    event["state"] = "skipped"
                    return
                if fault == "latency":
                    event["state"] = "activated"
                status, body = request(DEPENDENCY_PORT, 0.10)
                self.reply(status, body)
            if scheduled:
                event["state"] = "activated"
        except (OSError, http.client.HTTPException, ValueError):
            if event["state"] == "scheduled":
                event["state"] = "failed"
            try:
                self.reply(503, b'{"unavailable":true}')
            except OSError:
                pass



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
        until = time.monotonic() + 2.0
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
