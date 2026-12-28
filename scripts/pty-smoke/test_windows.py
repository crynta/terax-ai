import http.client
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch
from urllib.parse import urlsplit

import windows
from windows_job import run_host


def report():
    return {
        "gate": {
            "originIsAppOrigin": windows.ORIGIN, "positiveControl": 200, "wrongToken": [403],
            "oversized": 413, "malformed": 400, "wrongMethod": 405,
            "hubUntouchedByPageRefusals": True,
            "foreignOrigin": {"attempts": 10, "received": 10, "anyReadable": False, "hubUntouched": True},
        },
        "echo": True, "exitCode": 3, "exitAfterOutput": True,
        "keystrokeEchoMs": {"n": 60, "p50": 2, "p95": 7, "max": 8, "skippedWhileHidden": 0},
        "idle": {"idleMs": 35000, "resumedMs": 5, "keepalives": 1},
        "resize": {"before": "100x30", "after": "132x42"},
        "oneFocusedNineHidden": {
            "complete": True, "streams": 10, "framesPerStream": 50, "deliveredBytes": 32000,
            "opened": [
                {"id": 15 - pane, "pane": pane, "class": "focused" if pane == 3 else "hidden"}
                for pane in range(3, 13)
            ],
            "overlap": [
                {"id": 15 - pane, "pane": pane, "frames": 25,
                 "class": "focused" if pane == 3 else "hidden"}
                for pane in range(12, 2, -1)
            ],
        },
        "flood": [{
            "exact": True, "frames": 65536, "received": 4194304,
            "expected": 4194304, "deliveredBytes": 4500000, "seconds": 2,
            "credit": {"activeSamples": 3, "peakBytes": 131072, "peakInFlight": 65536, "peakChunks": 8},
        }],
        "sessionsAtEnd": 0, "sessionsLeftOpen": 0, "failedFrames": 0, "childrenExited": 15,
        "reload": {
            "orphansReaped": 1, "queueClosed": True, "echoAfterReload": True,
            "orphan": {"id": 14, "pane": 14, "class": "focused"},
            "fresh": {"id": 15, "pane": 14, "class": "focused"},
        },
    }


class SmokeTests(unittest.TestCase):
    def test_run_requires_the_full_flag(self):
        with (patch("windows.executable", side_effect=AssertionError("unexpected setup")),
              patch("sys.stderr")):
            for flag in ("--r", "--ru"):
                with self.subTest(flag=flag), patch("sys.argv", ["windows.py", flag]):
                    with self.assertRaises(SystemExit) as error:
                        windows.main()
                    self.assertEqual(error.exception.code, 2)

    def test_only_the_build_inherits_native_vt_paths(self):
        variables = {"TERAX_VT_TOOLS": "tools", "TERAX_VT_ARCHIVE_DIR": "archive",
                     "TERAX_GHOSTTY_SRC": "src", "TERAX_GHOSTTY_DEPS": "deps", "TERAX_ZIG": "zig"}
        with (tempfile.TemporaryDirectory() as temp,
              patch.object(windows, "TAURI", Path(temp).resolve()),
              patch.dict(os.environ, {**variables, "TERAX_OTHER": "ignored", "SystemRoot": temp}),
              patch.object(windows, "executable", return_value="cargo.exe"),
              patch.object(windows, "test_binary"),
              patch.object(windows.subprocess, "run") as process):
            root = Path(temp).resolve()
            windows.build(root, Path("node.exe"), "http://127.0.0.1:1234/test")
            vite_env = process.call_args_list[0].kwargs["env"]
            cargo_env = process.call_args.kwargs["env"]
            app_env = windows.profile(root, Path("node.exe"))
            self.assertEqual(app_env["PATH"], str(Path(temp) / "System32"))
            for env in (vite_env, cargo_env, app_env):
                self.assertNotIn("TERAX_OTHER", env)
            for name, value in variables.items():
                self.assertEqual(cargo_env.get(name), value)
                self.assertNotIn(name, vite_env)
                self.assertNotIn(name, app_env)

    def test_delivery_credit_and_child_exits_are_evidence(self):
        data = windows.validate(report())
        self.assertEqual(data["deliveredBytes"], 4500000)
        self.assertEqual(data["credit"]["activeSamples"], 3)
        self.assertEqual(data["childrenExited"], 15)
        self.assertEqual(data["initialHostClasses"], {"focused": 1, "hidden": 9})
        self.assertEqual(data["midpointHubClasses"], {"focused": 1, "hidden": 9})
        self.assertEqual(data["overlapFramesPerStream"], 25)
        self.assertEqual(data["reusedPane"], 14)

    def test_ten_focused_terminals_cannot_pass_as_one_focused_and_nine_hidden(self):
        data = report()
        for opened in data["oneFocusedNineHidden"]["opened"]:
            opened["class"] = "focused"
        with self.assertRaises(RuntimeError):
            windows.validate(data)

    def test_browser_failures_before_the_protocol_handler_do_not_prove_admission(self):
        for received in (None, 0, 9, 11, 10.0):
            data = report()
            foreign = data["gate"]["foreignOrigin"]
            if received is None:
                del foreign["received"]
            else:
                foreign["received"] = received
            with self.subTest(received=received), self.assertRaises(RuntimeError):
                windows.validate(data)

    def test_correct_admission_cannot_hide_ten_focused_queues_at_the_midpoint(self):
        data = report()
        for sample in data["oneFocusedNineHidden"]["overlap"]:
            sample["class"] = "focused"
        with self.assertRaises(RuntimeError):
            windows.validate(data)

    def test_midpoint_classes_are_required_on_the_correct_queues(self):
        for change in ("missing", "occluded", "swapped"):
            data = report()
            hidden, *_, focused = data["oneFocusedNineHidden"]["overlap"]
            if change == "missing":
                del hidden["class"]
            elif change == "occluded":
                focused["class"] = "occluded"
            else:
                hidden["class"], focused["class"] = focused["class"], hidden["class"]
            with self.subTest(change=change), self.assertRaises(RuntimeError):
                windows.validate(data)

    def test_classes_must_match_the_same_ten_terminals_during_delivery(self):
        for field in ("opened", "overlap"):
            data = report()
            del data["oneFocusedNineHidden"][field]
            with self.subTest(missing=field), self.assertRaises(RuntimeError):
                windows.validate(data)
        for field, key, value in (
            ("opened", "class", "visible"), ("opened", "pane", 4), ("opened", "id", 1),
            ("overlap", "id", 4), ("overlap", "pane", 11),
            ("overlap", "frames", 0), ("overlap", "frames", 50), ("overlap", "frames", 25.0),
        ):
            data = report()
            data["oneFocusedNineHidden"][field][0][key] = value
            with self.subTest(field=field, key=key, value=value), self.assertRaises(RuntimeError):
                windows.validate(data)

    def test_correct_totals_with_the_wrong_identities_are_rejected(self):
        for field, key in (("opened", "class"), ("overlap", "id")):
            data = report()
            first, second, *_ = data["oneFocusedNineHidden"][field]
            first[key], second[key] = second[key], first[key]
            with self.subTest(key=key), self.assertRaises(RuntimeError):
                windows.validate(data)

    def test_exactness_and_admission_are_mandatory(self):
        self.assertEqual(windows.validate(report())["exactBytes"], 4194304)
        for key, value in (
            ("gate", None), ("sessionsAtEnd", 1), ("sessionsLeftOpen", 1),
            ("exitCode", 0), ("failedFrames", 1), ("exitAfterOutput", False),
            ("oneFocusedNineHidden", None),
            ("resize", {}), ("reload", {}), ("childrenExited", 14),
        ):
            with self.subTest(key=key), self.assertRaises(RuntimeError):
                windows.validate({**report(), key: value})
        for path, key, value in (
            (["flood", 0], "exact", False), (["flood", 0], "received", 4194303),
            (["flood", 0, "credit"], "activeSamples", 0),
            (["flood", 0, "credit"], "peakBytes", 2097153),
            (["flood", 0, "credit"], "peakInFlight", 1048577),
            (["flood", 0, "credit"], "peakChunks", 129),
            (["gate", "foreignOrigin"], "attempts", 9), (["gate"], "wrongToken", [200]),
            (["keystrokeEchoMs"], "skippedWhileHidden", 1), (["idle"], "keepalives", 0),
            (["oneFocusedNineHidden"], "streams", 9),
            (["reload"], "queueClosed", False),
            (["reload", "fresh"], "id", 14), (["reload", "fresh"], "pane", 15),
        ):
            data = report()
            target = data
            for part in path:
                target = target[part]
            target[key] = value
            with self.subTest(field=key), self.assertRaises(RuntimeError):
                windows.validate(data)

    def test_only_the_current_page_can_submit_a_bounded_report(self):
        with windows.reports("fixture") as (url, received):
            server = urlsplit(url)

            def send(body, origin=windows.ORIGIN, path="/fixture/report"):
                conn = http.client.HTTPConnection(server.hostname, server.port, timeout=3)
                try:
                    conn.request("POST", path, body=body, headers={"Origin": origin})
                    return conn.getresponse().status
                finally:
                    conn.close()

            self.assertEqual(send(b"{}", path="/previous/report"), 403)
            self.assertEqual(send(b"{}", origin="http://example.invalid"), 403)
            self.assertEqual(send(b"x" * (windows.MAX_REPORT + 1)), 413)
            self.assertEqual(send(b"{"), 400)
            self.assertEqual(received, {})
            self.assertEqual(send(json.dumps(report())), 200)
            self.assertEqual(send(b"{}"), 403)
            self.assertEqual(received, report())

    def test_fresh_layout_and_test_host_only(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp).resolve()
            config = windows.config(root, windows.TAURI / "test-dist")
            self.assertEqual(config["app"]["windows"], [])
            self.assertEqual(config["app"]["appDirectoriesOverride"], str(root / "app"))
            self.assertNotEqual(config["identifier"], "app.crynta.terax")
            self.assertIsNone(config["build"]["devUrl"])
            with patch.dict(os.environ, {"SystemRoot": str(root), "NODE_OPTIONS": "untrusted"}):
                env = windows.profile(root, root / "node.exe")
                self.assertNotIn("NODE_OPTIONS", env)
                self.assertEqual(env["WEBVIEW2_USER_DATA_FOLDER"], str(root / "webview2"))
                self.assertEqual(env["USERPROFILE"], str(root / "home"))
                with self.assertRaises(FileExistsError):
                    windows.profile(root, root / "node.exe")
            target = root / "target"
            target.mkdir()
            binary = target / "fixture.exe"
            binary.touch()
            data = {
                "reason": "compiler-artifact", "profile": {"test": True},
                "target": {"name": "terax_lib"}, "executable": str(binary),
            }
            self.assertEqual(windows.test_binary([json.dumps(data)], target), binary)
            for bad in [{"profile": {"test": False}}, {"target": {"name": "terax"}},
                        {"executable": sys.executable}]:
                with self.assertRaises(RuntimeError):
                    windows.test_binary([json.dumps({**data, **bad})], target)


@unittest.skipUnless(os.name == "nt", "requires Windows Job Objects")
class JobTests(unittest.TestCase):
    def test_the_host_waits_for_assignment_and_cannot_leave_children_behind(self):
        start = "import sys; assert sys.stdin.buffer.read(1) == b'G'; "
        with windows.temporary_root() as root:
            env = windows.profile(root, Path(sys.executable))
            python = [sys.executable, "-I", "-S", "-B", "-c"]
            run_host([*python, start + "sys.exit(0)"], root, env, 5)
            with self.assertRaises(RuntimeError):
                run_host([*python, start + "sys.exit(2)"], root, env, 5)
            hang = (
                "import subprocess, time; "
                "subprocess.Popen([sys.executable,'-I','-S','-B','-c',"
                "'import time; time.sleep(20)']); "
                "open('ready', 'xb').close(); time.sleep(20)"
            )
            with self.assertRaises(subprocess.TimeoutExpired):
                run_host([*python, start + hang], root, env, 2)
            self.assertTrue((root / "ready").is_file())


if __name__ == "__main__":
    unittest.main()
