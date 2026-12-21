from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
from copy import deepcopy
import ctypes
import http.client
import json
import os
from pathlib import Path
import tempfile
import time
import unittest
from unittest.mock import patch
from urllib.parse import urlsplit

import windows
from report_server import ReportServer
from windows_profile import Adapter, environment, new_run, require_loopback, verify_profile
from windows_report import metrics, phase, phases


def event(label, count=1, active=1):
    return {
        "phase": label, "interrupted": False, "refronted": 0,
        "hiddenMs": 11000,
        "smooth": {"rafIntervalMs": {"n": 32, "p50": 16, "p95": 17},
                   **{key: {"n": 0, "p50": 0, "p95": 0}
                      for key in ("frameIntervalMs", "frameCostMs", "rectLagMs")}},
        "driverStartMs": 1, "sessionReadyMs": 10, "inputMs": 12, "observedMs": 20,
        "uptimeMs": 25, "bufferReads": 45, "tab": 1,
        "bufferMs": {"n": 30, "p50": 4, "p95": 7},
        "nextRafMs": {"n": 30, "p50": 9, "p95": 21},
        "native": {"hostPid": 41, "browserPid": 42, "key": True, "visible": True,
                   "minimized": False, "scale": 1.25, "width": 1500, "height": 1000, "webview2": "1.2.3"},
        "diag": {
            "visibility": "visible", "hasFocus": True, "devicePixelRatio": 1.25,
            "surfaceBackends": ["ghostty-webgl"],
            "renderer": {"resolved": "ghostty-webgl"}, "tabs": [{"active": True, "id": 1}],
            "ghosttySessions": [
                {"pty": i + 1, "leafId": i + 10, "visible": i < active, "backend": "ghostty-webgl",
                 "origin": {"core": "native", "renderer": "ghostty-webgl",
                            "nativeFailureMs": None, "rendererFallback": None,
                            "modelReadyMs": 2, "surfaceReadyMs": 4},
                 "shellExited": False, "rendererError": None, "startupError": None}
                for i in range(count)
            ],
        },
    }


def counters(second, agents=0):
    return {"elapsedS": second, "cpuSeconds": second * 0.125, "privateBytes": second * 1024,
            "processes": [{"pid": i + 1, "role": "node"} for i in range(agents)],
            "processCount": 8 + agents, "handles": 800 + second, "sampleMs": 1.5}


class Measurements(unittest.TestCase):
    def test_explicit_control_and_actual_surface_are_distinct(self):
        data = event("shell-ready")
        observed = data["diag"]["ghosttySessions"][0]["origin"]
        observed.update(core="adapted", rendererFallback="webgpu-init", rendererFallbackMs=4)
        with self.assertRaises(RuntimeError):
            phase(data, 41, windows.workload("idle"))
        row = phase(data, 41, windows.workload("idle", "adapted"))
        self.assertEqual(row["panes"][0], {"pty": 1, "leafId": 10, **observed})
        observed.update(core="native")
        with self.assertRaisesRegex(RuntimeError, "webgpu-init at 4 ms"):
            phase(data, 41, windows.workload("idle", "native-webgpu"))
        observed.update(rendererFallback="webgpu-unavailable")
        with self.assertRaisesRegex(RuntimeError, "webgpu-unavailable at 4 ms"):
            phase(data, 41, windows.workload("idle", "native-webgpu"))
        self.assertEqual(phase(data, 41, windows.workload("idle"))["panes"][0]["rendererFallback"],
                         "webgpu-unavailable")
        observed.update(rendererFallback=None, rendererFallbackMs=None)
        self.assertEqual(phase(data, 41, windows.workload("idle", "native-webgl"))["renderer"],
                         "ghostty-webgl")

    def test_one_hidden_fallback_disqualifies_a_native_run(self):
        config = windows.workload("agents-steady")
        for change in (None, {"core": "adapted", "nativeFailureMs": 2},
                       {"core": None}, {"renderer": None}, {"renderer": "ghostty-webgpu"},
                       {"modelReadyMs": 6}, {"nativeFailureMs": 2}):
            with self.subTest(change=change):
                data = event("setup-complete", 10)
                pane = data["diag"]["ghosttySessions"][7]
                if change is None:
                    del pane["origin"]
                else:
                    pane["origin"].update(change)
                with self.assertRaises(RuntimeError):
                    phase(data, 41, config)

    def test_surface_fallback_and_missing_frames(self):
        config = windows.workload("idle")
        data = event("echo")
        data["diag"]["renderer"]["resolved"] = "ghostty-webgpu"
        result = phase(data, 41, config)
        self.assertEqual(result["renderer"], "ghostty-webgl")
        self.assertIsNone(result["frames"]["frameIntervalMs"])
        data["diag"]["surfaceBackends"] = ["ghostty-webgpu"]
        with self.assertRaises(RuntimeError):
            phase(data, 41, config)
        data["diag"]["surfaceBackends"] = ["ghostty-webgl"]
        data["smooth"]["rafIntervalMs"]["n"] = 0
        with self.assertRaises(RuntimeError):
            phase(data, 41, config)
        del data["smooth"]
        with self.assertRaises(RuntimeError):
            phase(data, 41, config)

    def test_peak_includes_intermediate_phases_and_separates_settling(self):
        config = {**windows.workload("tabs"), "cycles": 1}
        samples = [{**phase(event(name, 1 if name == "shell-ready" else 10), 41, config),
                    **counters(when, 0 if name == "shell-ready" else 10)}
                   for name, when in zip(phases(config), [1, 3, 5, 7, 9, 19, 39, 40], strict=True)]
        samples[3].update(handles=12345, privateBytes=9876543, processCount=78)
        rows = [counters(i, 10) for i in range(2, 41)]
        data = metrics(config, samples, rows)
        self.assertEqual((data["peakHandles"], data["peakPrivateBytes"], data["peakProcesses"]),
                         (12345, 9876543, 78))
        self.assertEqual(data["cpuEndPhase"], "cycles-complete")
        self.assertEqual(data["endPhase"], "end+30s")
        with self.assertRaises(RuntimeError):
            metrics(config, samples, rows[:20])
        samples[3]["ptyIds"] = [42]
        with self.assertRaises(RuntimeError):
            metrics(config, samples, rows)

    def test_lost_simulators_and_windows_report_round_trip(self):
        import app_report

        scenario = windows.workload("agents-steady")
        samples = [{**phase(event(name, 1 if name == "shell-ready" else 10), 41, scenario),
                    **counters(when, 0 if name == "shell-ready" else 10)}
                   for name, when in zip(phases(scenario), [1, 5, 6, 66, 67], strict=True)]
        rows = [counters(i, 10) for i in range(2, 67)]
        report = {"schema": "terax-app-lab/1", "platform": "Windows", "sourceRevision": "a" * 40,
                  "appBinarySha256": "3" * 64,
                  "config": {"scenario": "agents-steady", "scenarioJson": scenario, "profile": "release"},
                  "samples": samples, "series": rows, "startup": {"launchToBufferEstimateMs": 500},
                  "qualification": {"qualified": True, "loopbackChecks": len(samples) + 2}, "environment": {}}
        with tempfile.TemporaryDirectory() as base:
            path = Path(base) / "report.json"
            path.write_text(app_report.dump(report), encoding="utf-8")
            loaded = app_report.load(path)
            self.assertIn("cpuPercentOneCore", app_report.compare([loaded, loaded], [loaded]))
            self.assertIn("Windows", app_report.summarize(loaded))
            self.assertTrue(app_report.experiment_row(loaded))
            for change in ({"core": "adapted"}, {"renderer": "ghostty-webgpu"}, {"pty": 99},
                           {"leafId": 10}, {"nativeFailureMs": 1}, None):
                changed = deepcopy(loaded)
                for sample in changed["samples"][1:]:
                    if change is None:
                        sample["panes"].pop()
                    else:
                        sample["panes"][-1].update(change)
                with self.subTest(change=change), self.assertRaises(RuntimeError):
                    app_report.compare([loaded], [changed])
            different = {**loaded, "sourceRevision": "b" * 40, "appBinarySha256": "4" * 64}
            self.assertIn("cpuPercentOneCore", app_report.compare([loaded], [different, different]))
            for other in ({"sourceRevision": "b" * 40}, {"appBinarySha256": "4" * 64}):
                changed = {**loaded, **other}
                for left, right in (([loaded, changed], [loaded]), ([loaded], [changed, loaded])):
                    with self.subTest(other=other), self.assertRaises(RuntimeError):
                        app_report.compare(left, right)
            for other in ({"platform": "Darwin"}, {"environment": {"windows": "other"}},
                          {"qualification": {"qualified": True}}, {"appBinarySha256": ""},
                          {"qualification": {"qualified": False}}):
                with self.assertRaises(RuntimeError):
                    app_report.compare(loaded, {**loaded, **other})
        with self.assertRaises(RuntimeError):
            metrics(scenario, samples, [*rows[:11], counters(13), *rows[12:]])
        samples[3]["processes"].pop()
        with self.assertRaises(RuntimeError):
            metrics(scenario, samples, rows)

    def test_manual_background_is_distinct_from_an_interrupted_benchmark(self):
        manual = windows.workload("lifecycle")
        background = event("minimized", 10, 0)
        with self.assertRaises(RuntimeError):
            phase(background, 41, manual)
        background["native"].update(minimized=True, key=False)
        background["diag"].update(visibility="hidden", hasFocus=False)
        self.assertEqual(phase(background, 41, manual)["ptys"], 10)
        background["hiddenMs"] = 5000
        with self.assertRaises(RuntimeError):
            phase(background, 41, manual)
        with self.assertRaises(RuntimeError):
            phase(background, 41, windows.workload("tabs"))
        with self.assertRaises(RuntimeError):
            phase(event("closed", 10), 41, manual)
        self.assertEqual(phase(event("closed"), 41, manual)["ptys"], 1)

    def test_only_the_closing_interval_allows_agents_to_leave(self):
        config = windows.workload("lifecycle")
        samples = []
        for label, when in zip(phases(config), [1, 4, 15, 20, 32, 42, 62, 63], strict=True):
            count = 10 if 4 <= when < 32 else 1
            data = event(label, count)
            if label == "minimized":
                data["native"].update(minimized=True, key=False)
                data["diag"].update(visibility="hidden", hasFocus=False)
            samples.append({**phase(data, 41, config), **counters(when, count - 1)})
        rows = [counters(i, min(9, max(0, 30 - i)) if i >= 4 else 0) for i in range(63)]
        self.assertEqual(metrics(config, samples, rows)["peakProcesses"], 17)
        for second, count in ((12, 8), (24, 10), (40, 1)):
            with self.subTest(second=second), self.assertRaises(RuntimeError):
                metrics(config, samples, rows[:second] + [counters(second, count)] + rows[second + 1:])

    def test_only_complete_active_sessions_qualify(self):
        for name, count, visible in (("idle", 1, 1), ("agents-steady", 10, 1),
                                     ("split-drag", 2, 2), ("tabs", 10, 1)):
            scenario = windows.workload(name)
            data = event("baseline", count, visible)
            self.assertEqual(phase(data, 41, scenario)["ptys"], count)
            with self.assertRaises(RuntimeError):
                phase(event("baseline", count, 0), 41, scenario)
        scenario = windows.workload("tabs")
        for key, value in (("pty", 1), ("pty", None), ("shellExited", True),
                           ("visible", True), ("rendererError", "failed")):
            data = event("switch-1", 10)
            data["diag"]["ghosttySessions"][2][key] = value
            with self.subTest(key=key), self.assertRaises(RuntimeError):
                phase(data, 41, scenario)
        data = event("switch-1", 10)
        data["tab"] = 2
        with self.assertRaises(RuntimeError):
            phase(data, 41, scenario)

    def test_loss_of_focus_wrong_host_and_partial_results_are_refused(self):
        config = windows.workload("idle")
        for section, key, value in (
            ("native", "key", False), ("diag", "visibility", "hidden"), ("diag", "hasFocus", False),
            ("native", "hostPid", 7), ("native", "minimized", True), ("native", "width", 1000),
            ("native", "scale", 2), (None, "interrupted", True), (None, "refronted", 1),
            ("bufferMs", "n", 29), ("nextRafMs", "p50", float("nan")),
        ):
            data = event("echo")
            (data[section] if section else data)[key] = value
            with self.subTest(key=key), self.assertRaises(RuntimeError):
                phase(data, 41, config)
        data = event("shell-ready")
        data["sessionReadyMs"] = 250
        with self.assertRaises(RuntimeError):
            phase(data, 41, config)

    def test_measures_only_the_idle_interval_and_rejects_gaps(self):
        config = windows.workload("idle")
        samples = [
            {**phase(event(name), 41, config), **counters(when)}
            for name, when in zip(phases(config), [1, 5, 6, 36, 40, 41], strict=True)
        ]
        rows = [counters(i) for i in range(2, 41)]
        rows[16]["handles"] = 1200
        result = metrics(config, samples, rows)
        self.assertEqual(result["cpuPercentOneCore"], 12.5)
        self.assertEqual(result["peakPrivateBytes"], 36 * 1024)
        self.assertEqual(result["peakHandles"], 1200)
        self.assertEqual(result["nextRafMs"]["n"], 30)
        with self.assertRaises(RuntimeError):
            metrics(config, samples[:-1], rows)
        with self.assertRaises(RuntimeError):
            metrics(config, samples, rows[::3])
        samples[2]["webview2"] = "2"
        with self.assertRaises(RuntimeError):
            metrics(config, samples, rows)

    @patch("windows.require_loopback")
    def test_browser_restart_stops_capture_and_acknowledges_the_event(self, offline):
        class Fake:
            pid = 41
            log = []
            seen = 0

            def poll(self):
                return None

            def sample(self, pid):
                return {}

            def get(self, timeout):
                data = event(["shell-ready", "setup-complete"][self.seen])
                data["native"]["browserPid"] += self.seen
                data["tWall"] = clock.time_ns() / 1e6
                return data, self, {}

            def set(self):
                self.seen += 1

        app = Fake()
        app.events = app
        with patch("windows.time") as clock, self.assertRaisesRegex(RuntimeError, "browser restarted"):
            clock.perf_counter.return_value = 10.0
            clock.time_ns.return_value = 10_000_000_000

            def slow_probe():
                clock.time_ns.return_value += 200_000_000
                clock.perf_counter.return_value += 0.2

            offline.side_effect = slow_probe
            windows.capture(app, app, {"samples": [], "series": []}, windows.workload("idle"),
                            clock.perf_counter() - 0.1, clock.time_ns() / 1e6 - 100, None)
        self.assertEqual(app.seen, 2)
        self.assertEqual(offline.call_count, 2)


class Profiles(unittest.TestCase):
    def test_run_requires_the_full_flag(self):
        with (patch("windows.exclusive_lab", side_effect=AssertionError("unexpected setup")),
              patch("sys.stderr")):
            for flag in ("--r", "--ru"):
                with self.subTest(flag=flag), patch("sys.argv", ["windows.py", flag, "--scenario", "idle"]):
                    with self.assertRaises(SystemExit) as error:
                        windows.main()
                    self.assertEqual(error.exception.code, 2)

    @patch("windows_profile.ctypes.windll", create=True)
    def test_only_a_loopback_network_qualifies(self, dll):
        other = Adapter(length=ctypes.sizeof(Adapter), kind=6, status=2)

        def query(family, flags, reserved, buf, size):
            self.assertEqual((family, flags), (0, 0x100))
            row = Adapter.from_buffer(buf)
            row.length, row.kind, row.status = ctypes.sizeof(Adapter), 24, 1
            row.next = ctypes.pointer(other)
            return 0

        api = dll.iphlpapi.GetAdaptersAddresses
        api.side_effect = query
        require_loopback()
        other.status = 1
        with self.assertRaisesRegex(RuntimeError, "disconnected"):
            require_loopback()
        api.side_effect = None
        api.return_value = 5
        with self.assertRaisesRegex(RuntimeError, "verify"):
            require_loopback()

    def test_connected_vm_never_launches_the_app(self):
        with patch("windows.require_loopback", side_effect=RuntimeError("connected")), \
                patch("windows.WindowsRun") as launch:
            with self.assertRaisesRegex(RuntimeError, "connected"):
                windows.measure(None, None, None, None, None, {})
            launch.assert_not_called()

    def test_known_folders_and_history_must_belong_to_a_disposable_user(self):
        with tempfile.TemporaryDirectory() as temp:
            home = Path(temp).resolve() / "TeraxLab"
            local, roaming, docs = [home / p for p in ("AppData/Local", "AppData/Roaming", "Documents")]
            for path in (local, roaming, docs):
                path.mkdir(parents=True)
            with self.assertRaises(RuntimeError):
                verify_profile("Other", home, local, roaming, docs)
            with self.assertRaises(RuntimeError):
                verify_profile("TeraxLab", home, local, roaming, home)
            for path in (roaming / "app.crynta.terax", local / "terax", docs / "PowerShell",
                         roaming / "Microsoft/Windows/PowerShell/PSReadLine"):
                path.mkdir(parents=True)
                with self.assertRaises(RuntimeError):
                    verify_profile("TeraxLab", home, local, roaming, docs)
                path.rmdir()
            lab = verify_profile("TeraxLab", home, local, roaming, docs)
            first, second = new_run(lab, "idle"), new_run(lab, "fs-churn")
            self.assertNotEqual(first, second)
            self.assertTrue((second / "project/web/src/features/explorer/fixture.ts").is_file())
            system = home / "os"
            ps = system / "System32/WindowsPowerShell/v1.0/powershell.exe"
            ps.parent.mkdir(parents=True)
            ps.touch()
            with patch.dict(os.environ, {"SystemRoot": str(system), "NODE_OPTIONS": "unused"}):
                env = environment(first, home / "node.exe", home / "git.exe", {}, "test")
            self.assertNotIn("NODE_OPTIONS", env)
            self.assertEqual(env["WEBVIEW2_USER_DATA_FOLDER"], str(first / "webview2"))
            self.assertEqual(env["APPDATA"], str(roaming))
            self.assertEqual(env["USERPROFILE"], str(home))
            self.assertEqual(list((first / "app").iterdir()), [])
            self.assertEqual(list((first / "webview2").iterdir()), [])


@contextmanager
def reports(run_id):
    server = ReportServer(run_id=run_id)
    try:
        yield server
    finally:
        server.httpd.shutdown()
        server.httpd.server_close()


class Reports(unittest.TestCase):
    def send(self, url, body, origin="http://tauri.localhost"):
        where = urlsplit(url)
        conn = http.client.HTTPConnection(where.hostname, where.port, timeout=5)
        try:
            conn.request("POST", where.path, body, {"Origin": origin})
            response = conn.getresponse()
            return response.status, response.read()
        finally:
            conn.close()

    def test_only_the_current_webview_can_post_and_logs_are_not_retained(self):
        with reports("fixture") as server:
            url = server.url + "/event"
            self.assertEqual(self.send(url, "{}", "http://example.invalid")[0], 403)
            self.assertEqual(self.send(url.replace("fixture", "another"), "{}")[0], 403)
            self.assertEqual(self.send(url, "{")[0], 400)
            self.assertEqual(self.send(url, "[]")[0], 400)
            self.assertEqual(self.send(server.url + "/log", "synthetic")[0], 204)
            self.assertEqual(server.log, ["page error"])
            self.assertTrue(server.events.empty())

    def test_windows_and_mac_clients_share_the_phase_handshake(self):
        for run_id in (None, "fixture"):
            with reports(run_id) as server, ThreadPoolExecutor(max_workers=1) as pool:
                body = {"phase": "measure-end"}
                response = pool.submit(self.send, server.url + "/event", json.dumps(body))
                data, done, reply = server.events.get(timeout=3)
                reply["retry"] = True
                done.set()
                self.assertEqual(data, body)
                status, raw = response.result(timeout=3)
                self.assertEqual(status, 200)
                self.assertEqual(json.loads(raw), {"retry": True})


if __name__ == "__main__":
    unittest.main()
