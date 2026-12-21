"""Opt-in Windows PTY smoke. Run only in a disposable Windows VM."""

import argparse
from contextlib import contextmanager
import http.server
import json
import math
import os
from pathlib import Path
import subprocess
import tempfile
import threading
import time
import uuid
from urllib.parse import urlsplit

from admission import check_gate
from windows_job import run_host

HERE = Path(__file__).resolve().parent
REPO = HERE.parents[1]
TAURI = REPO / "src-tauri"
ORIGIN = "http://tauri.localhost"
TEST = "modules::pty::windows_smoke::webview_transport"
MAX_REPORT = 64 * 1024


@contextmanager
def temporary_root():
    directory = tempfile.TemporaryDirectory(prefix="terax-pty-")
    try:
        yield Path(directory.name).resolve()
    finally:
        end = time.monotonic() + 3
        while True:
            try:
                directory.cleanup()
                break
            except PermissionError as error:
                if getattr(error, "winerror", None) not in (5, 32) or time.monotonic() >= end:
                    raise
                time.sleep(0.05)


def executable(name):
    for directory in os.get_exec_path():
        base = Path(directory)
        if not base.is_absolute():
            continue
        path = (base / name).resolve()
        if path.name.lower() == name and path.is_file() and not path.is_relative_to(REPO):
            return path
    raise RuntimeError(f"Install a trusted {name} outside the checkout.")


def profile(root, node):
    for folder in ("home", "roaming", "local", "app", "webview2", "tmp"):
        (root / folder).mkdir()
    system = Path(os.environ["SystemRoot"])
    return {
        "TERAX_SMOKE_ROOT": str(root), "TERAX_SMOKE_NODE": str(node),
        "SystemRoot": str(system), "WINDIR": str(system), "PATH": str(system / "System32"),
        "USERPROFILE": str(root / "home"), "HOME": str(root / "home"),
        "APPDATA": str(root / "roaming"), "LOCALAPPDATA": str(root / "local"),
        "WEBVIEW2_USER_DATA_FOLDER": str(root / "webview2"),
        "TEMP": str(root / "tmp"), "TMP": str(root / "tmp"),
    }


def config(root, dist):
    return {
        "productName": "Terax PTY Smoke",
        "identifier": "app.crynta.terax.pty-smoke-" + root.name,
        "build": {
            "beforeBuildCommand": "", "devUrl": None,
            "frontendDist": os.path.relpath(dist, TAURI),
        },
        "app": {"windows": [], "appDirectoriesOverride": str(root / "app")},
        "bundle": {"active": False, "externalBin": []},
    }


def test_binary(messages, target):
    matches = set()
    for line in messages:
        cargo = json.loads(line)
        if (cargo.get("reason") == "compiler-artifact" and cargo["profile"]["test"]
                and cargo["target"]["name"] == "terax_lib" and cargo.get("executable")):
            path = Path(cargo["executable"]).resolve(strict=True)
            if path.suffix.lower() == ".exe" and path.is_relative_to(target) and path.is_file():
                matches.add(path)
    if len(matches) != 1:
        raise RuntimeError("The isolated library test executable was not found.")
    return matches.pop()


def build(root, node, url):
    target = root.parent / "target"
    dist = root.parent / "dist"
    env = {k: v for k, v in os.environ.items() if not k.upper().startswith("TERAX_")}
    env.update(TERAX_SMOKE_DIST=str(dist), TERAX_SMOKE_WINDOWS="1", TERAX_SMOKE_BASE_URL=url)
    subprocess.run(
        [node, REPO / "node_modules/vite/bin/vite.js", "build", "--config", HERE / "vite.config.ts"],
        cwd=REPO, env=env, timeout=120, check=True, stdout=subprocess.DEVNULL,
    )
    cargo_env = dict(env, TAURI_CONFIG=json.dumps(config(root, dist)), CARGO_TARGET_DIR=str(target))
    for key in ("TERAX_VT_TOOLS", "TERAX_VT_ARCHIVE_DIR", "TERAX_GHOSTTY_SRC",
                "TERAX_GHOSTTY_DEPS", "TERAX_ZIG"):
        if key in os.environ:
            cargo_env[key] = os.environ[key]
    with tempfile.TemporaryFile() as messages:
        subprocess.run(
            [executable("cargo.exe"), "test", "-p", "terax", "--lib", "--locked", "--no-run",
             "--features", "tauri/custom-protocol", "--message-format=json"],
            cwd=TAURI, env=cargo_env, timeout=2700, check=True, stdout=messages,
        )
        messages.seek(0)
        return test_binary(messages, target)


@contextmanager
def reports(run_id):
    prefix = "/" + run_id
    report = {}

    class Handler(http.server.BaseHTTPRequestHandler):
        timeout = 5

        def log_message(self, *args):
            pass

        def reply(self, status, data=b"", mime="text/plain"):
            self.send_response(status)
            self.send_header("Content-Length", str(len(data)))
            self.send_header("Content-Type", mime)
            self.send_header("Access-Control-Allow-Origin", ORIGIN)
            self.end_headers()
            self.wfile.write(data)

        def do_GET(self):
            if self.path == prefix + "/frame.html":
                self.reply(200, (HERE / "frame.html").read_bytes(), "text/html")
            elif self.path == "/frame.js":
                self.reply(200, (HERE / "frame.js").read_bytes(), "text/javascript")
            else:
                self.reply(404)

        def do_POST(self):
            if self.path != prefix + "/report" or self.headers.get("Origin") != ORIGIN or report:
                self.reply(403)
                return
            try:
                length = int(self.headers["Content-Length"])
                if not 0 < length <= MAX_REPORT:
                    self.reply(413)
                    return
                body = json.loads(self.rfile.read(length))
                if not isinstance(body, dict) or not body:
                    raise ValueError()
            except (TypeError, ValueError, RecursionError):
                self.reply(400)
                return
            report.update(body)
            self.reply(200)

    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server:
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            yield f"http://127.0.0.1:{server.server_port}{prefix}", report
        finally:
            server.shutdown()
            thread.join(timeout=2)


def check_streams(streams):
    if not isinstance(streams, dict):
        raise RuntimeError("Missing simultaneous delivery evidence.")

    def by_pane(key):
        rows = streams.get(key)
        expected = set(range(3, 13))
        if not (
            isinstance(rows, list) and len(rows) == 10
            and all(isinstance(row, dict) and type(row.get("id")) is int
                    and type(row.get("pane")) is int for row in rows)
            and {row["id"] for row in rows} == expected
            and {row["pane"] for row in rows} == expected
        ):
            raise RuntimeError(f"Missing or invalid {key} evidence for the ten PTYs.")
        return {row["pane"]: row for row in rows}

    opened = by_pane("opened")
    overlap = by_pane("overlap")
    for pane, row in opened.items():
        sample = overlap[pane]
        if (row.get("class") != ("focused" if pane == 3 else "hidden")
                or sample.get("class") != row["class"]
                or sample["id"] != row["id"]
                or type(sample.get("frames")) is not int or sample["frames"] != 25):
            raise RuntimeError("Wrong initial or midpoint PTY class or missing simultaneous delivery.")

    def counts(rows):
        return {name: sum(row["class"] == name for row in rows.values())
                for name in ("focused", "hidden")}

    return {
        "initialHostClasses": counts(opened),
        "midpointHubClasses": counts(overlap),
        "overlapFramesPerStream": overlap[3]["frames"],
    }


def validate(report):
    if not report or "error" in report or not report.get("gate"):
        raise RuntimeError("The smoke page did not complete every required scenario.")
    check_gate(report["gate"])
    received = report["gate"]["foreignOrigin"].get("received")
    if type(received) is not int or received != 10:
        raise RuntimeError("The protocol handler must receive all ten frame requests.")
    echo = report["keystrokeEchoMs"]
    idle = report["idle"]
    streams = report.get("oneFocusedNineHidden")
    presentation = check_streams(streams)
    flood, = report["flood"]
    credit = flood["credit"]
    timings = [echo["p50"], echo["p95"], echo["max"], idle["resumedMs"], flood["seconds"]]
    if not (
        report["gate"]["originIsAppOrigin"] == ORIGIN
        and report["echo"] is True and report["exitCode"] == 3 and report["exitAfterOutput"] is True
        and echo["n"] == 60 and echo["skippedWhileHidden"] == 0
        and all(type(value) in (float, int) and math.isfinite(value) and value >= 0 for value in timings)
        and echo["p50"] <= echo["p95"] <= echo["max"]
        and idle["idleMs"] >= 35_000 and idle["keepalives"] > 0
        and report["resize"] == {"before": "100x30", "after": "132x42"}
        and streams["complete"] is True and streams["streams"] == 10
        and streams["framesPerStream"] == 50 and streams["deliveredBytes"] == 500 * 64
        and flood["exact"] is True and flood["frames"] == 65_536
        and flood["received"] == flood["expected"] == 4_194_304
        and type(flood["deliveredBytes"]) is int and flood["deliveredBytes"] >= flood["received"]
        and all(type(credit[key]) is int for key in ("activeSamples", "peakBytes", "peakInFlight", "peakChunks"))
        and credit["activeSamples"] > 0 and 0 < credit["peakBytes"] <= 2 * 1024 * 1024
        and 0 <= credit["peakInFlight"] <= min(1024 * 1024, credit["peakBytes"])
        and 0 <= credit["peakChunks"] <= 128 and report["childrenExited"] == 15
        and report["failedFrames"] == report["sessionsLeftOpen"] == report["sessionsAtEnd"] == 0
        and report["reload"] == {
            "orphansReaped": 1, "queueClosed": True, "echoAfterReload": True,
            "orphan": {"id": 14, "pane": 14, "class": "focused"},
            "fresh": {"id": 15, "pane": 14, "class": "focused"},
        }
    ):
        raise RuntimeError("Incomplete, interrupted or incorrect PTY smoke run.")
    return {
        "scope": "Windows WebView2 and ConPTY, synthetic Node child, adapted terminal transport",
        "echoSamples": echo["n"], "echoMs": {"p50": echo["p50"], "p95": echo["p95"]},
        "idleMs": idle["idleMs"], "resumeMs": idle["resumedMs"], "keepalives": idle["keepalives"],
        "streams": streams["streams"], "framesPerStream": streams["framesPerStream"], **presentation,
        "exactBytes": flood["received"], "floodSeconds": flood["seconds"],
        "deliveredBytes": flood["deliveredBytes"], "childrenExited": report["childrenExited"],
        "credit": {key: credit[key] for key in ("activeSamples", "peakBytes", "peakInFlight", "peakChunks")},
        "exitCode": report["exitCode"], "resize": report["resize"],
        "orphansReaped": report["reload"]["orphansReaped"],
        "reusedPane": report["reload"]["fresh"]["pane"], "sessionsAtEnd": 0,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--run", action="store_true", required=True,
                        help="Build and run the test host in a disposable Windows VM")
    parser.parse_args()
    if os.name != "nt":
        raise SystemExit("The WebView2 and ConPTY smoke requires Windows.")
    node = executable("node.exe")
    with temporary_root() as directory:
        root = directory / uuid.uuid4().hex
        root.mkdir()
        with reports(root.name) as (url, report):
            binary = build(root, node, url)
            env = profile(root, node)
            env["TERAX_SMOKE_PORT"] = str(urlsplit(url).port)
            run_host([binary, "--exact", TEST, "--ignored", "--test-threads=1"], root, env, 300)
            if not any((root / "webview2").iterdir()):
                raise RuntimeError("No disposable WebView2 profile was created.")
            result = validate(report)
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
