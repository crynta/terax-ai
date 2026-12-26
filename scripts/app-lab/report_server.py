"""Phase events shared by the app lab drivers."""

import http.server
import json
import queue
import threading


class ReportServer:
    """Receives phase events. A handler thread blocks until the main thread has sampled."""

    def __init__(self, *, run_id: str | None = None):
        self.events: queue.Queue = queue.Queue(maxsize=1 if run_id else 0)
        self.log: list[str] = []
        self.prefix = "/" + run_id if run_id else ""
        origin = "http://tauri.localhost" if run_id else "*"
        outer = self

        class Handler(http.server.BaseHTTPRequestHandler):
            timeout = 5 if run_id else None

            def log_message(self, *a):
                pass

            def _cors(self):
                self.send_header("Access-Control-Allow-Origin", origin)
                self.send_header("Access-Control-Allow-Headers", "*")

            def do_OPTIONS(self):
                self.send_response(204)
                self._cors()
                self.end_headers()

            def do_POST(self):
                if run_id and (self.headers.get("Origin") != origin or self.path not in
                               (outer.prefix + "/event", outer.prefix + "/log")):
                    self.send_error(403)
                    return
                try:
                    length = int(self.headers.get("Content-Length", "0"))
                    if length < 1 or (run_id and length > 1024 * 1024):
                        self.send_error(413)
                        return
                except ValueError:
                    self.send_error(400)
                    return
                body = self.rfile.read(length)
                if self.path == outer.prefix + "/log":
                    if not run_id or not outer.log:
                        outer.log.append("page error" if run_id else body.decode("utf-8", "replace"))
                    self.send_response(204)
                    self._cors()
                    self.end_headers()
                    return
                done = threading.Event()
                reply: dict = {}
                try:
                    event = json.loads(body)
                    if not isinstance(event, dict) or not isinstance(event.get("phase"), str):
                        raise ValueError()
                    outer.events.put_nowait((event, done, reply))
                except (ValueError, RecursionError, queue.Full):
                    self.send_error(400)
                    return
                if not done.wait(15 if run_id else 900):
                    self.send_error(504)
                    return
                payload = json.dumps(reply).encode()
                self.send_response(200)
                self._cors()
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(payload)))
                self.end_headers()
                self.wfile.write(payload)

        self.httpd = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.httpd.daemon_threads = True
        threading.Thread(target=self.httpd.serve_forever, daemon=True).start()

    @property
    def url(self) -> str:
        return f"http://127.0.0.1:{self.httpd.server_port}{self.prefix}"
