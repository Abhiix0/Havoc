"""Loopback-only HTTP fixture protocol. Inputs are fixed by the native runtime plan."""
import http.client
import json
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
        until = time.monotonic() + 1.0
        while time.monotonic() < until and not self.cancel.is_set():
            if self.process.poll() is not None:
                break
            try:
                if request(DEPENDENCY_PORT, 0.05) == (200, BODY) and self.process.poll() is None:
                    self.state = "ready"
                    return
            except (OSError, http.client.HTTPException):
                pass
            self.cancel.wait(0.02)
        raise RuntimeError("service readiness failed")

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
