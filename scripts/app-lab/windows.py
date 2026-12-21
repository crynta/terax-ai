"""Opt-in real app lab. Run only inside a dedicated Windows VM."""

import argparse
import ctypes
import json
import os
import platform
import queue
import subprocess
import sys
import time

from report_server import ReportServer
from windows_process import WindowsRun
from windows_profile import HERE, build, digest, environment, exclusive_lab, executable, new_run, require_loopback, revision
from windows_report import metrics, phase, phases, require

SCENARIOS = {
    "idle": {"durationS": 30},
    "agents-steady": {"durationS": 60, "hiddenAgents": 9},
    "tabs": {"variant": "aaaaaaaaaa", "cycles": 30, "dwellMs": 1000},
    "lifecycle": {"variant": "saaaaaaaaa", "manualLifecycle": True},
    "split-drag": {"variant": "aa", "cycles": 3, "dragS": 6, "mouseHz": 125},
    "fs-churn": {"durationS": 40, "tickS": 0, "fsSourceDirs": ["web", "web/src", "web/src/features"]},
}


MODES = {"native": None, "native-webgpu": "ghostty-webgpu",
         "native-webgl": "ghostty-webgl", "adapted": "adapted"}


def workload(name, mode="native"):
    backend = MODES[mode]
    return {
        "name": "tabs" if name == "lifecycle" else name,
        "expectedCore": "adapted" if mode == "adapted" else "native",
        "expectedRenderer": backend if mode.startswith("native-") else None,
        "localStorage": {"terax.experimental.terminal-backend": backend},
        "windows": True, "agentCommand": r"node.exe .\agent-sim.mjs",
        "window": {"width": 1200, "height": 800}, "warmupS": 5, **SCENARIOS[name],
    }


def start_churn(node, project, env):
    return subprocess.Popen(
        [node, HERE / "fs-churn.mjs", "run", project, "--duration", "36", "--seed", "1",
         "--build-every", "8", "--build-files", "500", "--build-seconds", "2"],
        cwd=project, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
        stderr=subprocess.DEVNULL, creationflags=subprocess.CREATE_NO_WINDOW,
    )


def stop_churn(writer):
    if writer is not None:
        if writer.poll() is None:
            writer.kill()
        writer.wait(timeout=5)


def capture(app, server, report, scenario, started, wall_ms, churn):
    samples, series = report["samples"], report["series"]
    expected = phases(scenario)
    next_sample = None
    browser = None
    writer = None
    try:
        while len(samples) < len(expected):
            now = time.perf_counter()
            require(now - started < (420 if samples else 90), "The lab did not finish in time")
            require(app.poll() is None and not server.log, "The test host exited or reported a page error")
            if next_sample is not None and now >= next_sample:
                series.append({"elapsedS": now - started, **app.sample(browser)})
                next_sample = now + 1
            wait = 0.25 if next_sample is None else min(0.25, max(0, next_sample - now))
            try:
                event, done, _ = server.events.get(timeout=wait)
            except queue.Empty:
                continue
            try:
                received = time.perf_counter() - started
                received_wall_ms = time.time_ns() / 1e6
                row = phase(event, app.pid, scenario)
                require_loopback()
                label = row["phase"]
                require(label == expected[len(samples)], "Unexpected phase or interrupted test")
                if browser is None:
                    browser = event["native"]["browserPid"]
                    next_sample = time.perf_counter() + 1
                    startup = event["tWall"] - wall_ms - (event["uptimeMs"] - event["observedMs"])
                    require(0 < startup <= received * 1000 + 20
                            and abs(received_wall_ms - wall_ms - received * 1000) < 100,
                            "Wall and monotonic clocks disagree")
                    report["startup"] = {
                        "launchToBufferEstimateMs": round(startup, 2),
                        "launchToReportMs": round(received * 1000, 2),
                    }
                require(browser == event["native"]["browserPid"], "The WebView2 browser restarted")
                samples.append({**row, "elapsedS": time.perf_counter() - started, **app.sample(browser)})
                if label == "measure-start" and scenario["name"] == "fs-churn":
                    writer = churn()
                if writer is not None and label == "measure-end":
                    require(writer.wait(timeout=10) == 0, "The file workload failed")
            finally:
                done.set()
        app.wait(timeout=15)
        require(not server.log, "The page reported an error")
    finally:
        stop_churn(writer)


def machine():
    memory = (ctypes.c_ulonglong * 8)()
    memory[0] = ctypes.sizeof(memory)
    available = ctypes.windll.kernel32.GlobalMemoryStatusEx(memory)
    return {
        "chip": platform.processor(), "machine": platform.machine(), "logicalCpus": os.cpu_count(),
        "memoryBytes": memory[1] if available else None, "windows": platform.version(),
    }


def measure(binary, head, root, node, git, scenario):
    require_loopback()
    report = {
        "schema": "terax-app-lab/1", "sourceRevision": head, "appBinarySha256": digest(binary),
        "platform": "Windows", "environment": machine(),
        "config": {"scenario": "lifecycle" if scenario.get("manualLifecycle") else scenario["name"],
                   "profile": "release", "pollIntervalS": 1,
                   "scenarioJson": {k: v for k, v in scenario.items() if k != "agentCommand"}},
        "scope": "Host job including WebView2, shell, simulated agents and helpers. External writer excluded.",
        "samples": [], "series": [],
    }
    server = ReportServer(run_id=root.name)
    try:
        env = environment(root, node, git, scenario, server.url)
        project = root / "project"
        started, wall_ms = time.perf_counter(), time.time_ns() / 1e6
        with WindowsRun([str(binary)], project, env) as app:
            capture(app, server, report, scenario, started, wall_ms, lambda: start_churn(node, project, env))
    finally:
        server.httpd.shutdown()
        server.httpd.server_close()
    require_loopback()
    require(any((root / "webview2").iterdir()) and any((root / "app").iterdir()),
            "The isolated profile was not used")
    if scenario["name"] == "fs-churn":
        require((project / "dist/assets/bundle-0.js").is_file(), "No fixture output was observed")
    report["metrics"] = metrics(scenario, report["samples"], report["series"])
    report["qualification"] = {"qualified": True, "failures": [], "remainingJobProcesses": 0,
                               "loopbackChecks": len(report["samples"]) + 2}
    with (root / "report.json").open("x", encoding="utf-8") as file:
        json.dump(report, file, allow_nan=False)
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--run", action="store_true", required=True, help="Build and run the Windows lab")
    parser.add_argument("--scenario", choices=SCENARIOS, required=True)
    parser.add_argument("--mode", choices=MODES, default="native")
    args = parser.parse_args()
    if sys.platform != "win32":
        raise SystemExit("Use the existing macOS runner on macOS.")
    with exclusive_lab() as lab:
        node, git = executable("node.exe"), executable("git.exe")
        head = revision(git)
        binary = build(lab, head, node)
        require(revision(git) == head, "The checkout changed during the build")
        root = new_run(lab, args.scenario)
        report = measure(binary, head, root, node, git, workload(args.scenario, args.mode))
        print(json.dumps({"revision": head, "scenario": args.scenario, "startup": report["startup"],
                          "panes": report["samples"][1]["panes"],
                          "metrics": report["metrics"]}, indent=2))
        print("Local report", root / "report.json")


if __name__ == "__main__":
    main()
