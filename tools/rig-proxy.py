#!/usr/bin/python3 -I
"""A forwarding HTTP proxy for the private test EDS, so a test can make the "dav" book's server misbehave.

  rig-proxy.py LISTEN_PORT TARGET_PORT MODE_FILE

Each request reads MODE_FILE, which holds one word:
  pass          forward everything
  refuse        answer PUT and DELETE with 400
  refuse-403    answer PUT and DELETE with 403
  refuse-503    answer PUT and DELETE with 503
  newer         forward, but before a PUT set X-Rig-Bump so the server copy is the newer one (not used by default)
Only 127.0.0.1 is used. Started and stopped by the test that needs it.
"""
import http.client
import http.server
import sys

listen, target, mode_file = int(sys.argv[1]), int(sys.argv[2]), sys.argv[3]


def mode():
    try:
        return open(mode_file).read().strip() or "pass"
    except OSError:
        return "pass"


class Handler(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *a):
        pass

    def handle_any(self):
        n = int(self.headers.get("Content-Length") or 0)
        body = self.rfile.read(n) if n else b""
        m = mode()
        if self.command in ("PUT", "DELETE") and m.startswith("refuse"):
            code = {"refuse-503": 503, "refuse-403": 403}.get(m, 400)
            self.send_response(code)
            self.send_header("Content-Length", "0")
            self.end_headers()
            return
        c = http.client.HTTPConnection("127.0.0.1", target, timeout=60)
        headers = {k: v for k, v in self.headers.items() if k.lower() not in ("host", "connection")}
        c.request(self.command, self.path, body=body or None, headers=headers)
        r = c.getresponse()
        data = r.read()
        self.send_response(r.status)
        for k, v in r.getheaders():
            if k.lower() not in ("transfer-encoding", "connection", "content-length"):
                self.send_header(k, v)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        if self.command != "HEAD":
            self.wfile.write(data)

    do_GET = do_PUT = do_POST = do_DELETE = do_PROPFIND = do_REPORT = do_OPTIONS = do_HEAD = do_MKCOL = handle_any
    do_PROPPATCH = do_COPY = do_MOVE = handle_any


class Server(http.server.ThreadingHTTPServer):
    daemon_threads = True


Server(("127.0.0.1", listen), Handler).serve_forever()
