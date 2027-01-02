from example import BOUNDARY
assert BOUNDARY == 10
"""Local X08 example. GET /fragile, /resilient or /sticky. POST uses the same routes."""
import http.client
import os
from http.server import BaseHTTPRequestHandler, HTTPServer
from urllib.parse import urlsplit

dependency = urlsplit(os.environ["DEPENDENCY_URL"])


class Handler(BaseHTTPRequestHandler):
    lost = False

    def reply(self, status, data):
        self.send_response(status)
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        if self.path == "/ready":
            return self.reply(200, b"ok")
        if self.path == "/missing":
            return self.reply(200, b'{"value":42}')
        client = http.client.HTTPConnection(dependency.hostname, dependency.port, timeout=0.1)
        try:
            client.request("GET", dependency.path)
            response = client.getresponse()
            healthy = response.status == 200 and response.read(128) == b'{"value":42}'
        except (OSError, http.client.HTTPException):
            healthy = False
        finally:
            client.close()
        if self.path == "/sticky" and not healthy:
            Handler.lost = True
        if self.path == "/exit" and not healthy:
            os._exit(2)
        if self.path == "/fail" or Handler.lost or (not healthy and self.path != "/resilient"):
            return self.reply(502, b"error")
        self.reply(200, b'{"value":42}')

    do_POST = do_GET


HTTPServer((os.environ["HOST"], int(os.environ["PORT"])), Handler).serve_forever()
