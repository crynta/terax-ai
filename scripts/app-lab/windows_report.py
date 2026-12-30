"""Qualify Windows app lab events. Keep only the measurements used in the report."""

import math
import re
from statistics import median


def require(condition, reason):
    if not condition:
        raise RuntimeError(reason)


def number(value):
    return type(value) in (float, int) and math.isfinite(value) and value >= 0


def distribution(value):
    n, low, high = (value[key] for key in ("n", "p50", "p95"))
    require(type(n) is int and n >= 0 and number(low) and number(high) and low <= high,
            "Invalid latency or frame distribution")
    return {"n": n, "p50": low, "p95": high}


def pane_origin(session, scenario, *, saved=False):
    pty, leaf = session.get("pty"), session.get("leafId")
    origin = session if saved else session.get("origin")
    require(type(pty) is int and pty > 0 and type(leaf) is int and leaf >= 0
            and isinstance(origin, dict), "Missing terminal model observation")
    core, renderer = origin.get("core"), origin.get("renderer")
    model_ms, surface_ms = origin.get("modelReadyMs"), origin.get("surfaceReadyMs")
    failure = origin.get("nativeFailureMs")
    reason, at = origin.get("rendererFallback"), origin.get("rendererFallbackMs")
    require(number(model_ms) and number(surface_ms) and model_ms <= surface_ms,
            "Missing or inconsistent model and surface timings")
    require(renderer in ("ghostty-webgl", "ghostty-webgpu") and core in ("native", "adapted"),
            "Unknown terminal core or renderer")
    if failure is not None:
        require(core == "adapted" and number(failure), "Inconsistent native fallback")
        raise RuntimeError(f"PTY {pty} used adapted after native initialization failed at {failure} ms")
    require(core == scenario.get("expectedCore"), f"Unexpected terminal core on PTY {pty}")
    require((reason is None and at is None) or
            (renderer == "ghostty-webgl" and reason in
             ("webgpu-unavailable", "webgpu-init", "webgpu-attach", "webgpu-recovery")
             and number(at) and at >= surface_ms), "Inconsistent renderer fallback")
    detail = f" ({reason} at {at} ms)" if reason else ""
    require(scenario.get("expectedRenderer") in (None, renderer),
            f"Unexpected renderer on PTY {pty}: {renderer}{detail}")
    return {"pty": pty, "leafId": leaf, "core": core, "renderer": renderer,
            "modelReadyMs": model_ms, "surfaceReadyMs": surface_ms, "nativeFailureMs": failure,
            "rendererFallback": reason, "rendererFallbackMs": at}


def pane_count(scenario, label):
    closed = scenario.get("manualLifecycle") and label in ("closed", "end+10s", "end+30s", "done")
    if label == "shell-ready" or closed:
        return 1
    return {"tabs": 10, "agents-steady": 10, "split-drag": 2}.get(scenario["name"], 1)


def check_panes(panes, expected, renderer):
    ids = [pane["pty"] for pane in panes]
    require(len(panes) == len(set(ids)) == len({p["leafId"] for p in panes}) == expected,
            "Missing or duplicate terminal observation")
    require(all(p["renderer"] == renderer for p in panes), "The active renderer could not be established")
    return ids


def phase(event, app_pid, scenario):
    label = event["phase"]
    require(label != "error", "The page rejected the scenario")
    native = event["native"]
    diag = event["diag"]
    require(native["hostPid"] == app_pid and type(native["browserPid"]) is int and native["browserPid"] > 0,
            "The event came from a different host")
    manual = scenario.get("manualLifecycle", False)
    background = manual and label == "minimized"
    require(not event["interrupted"] and event["refronted"] == 0, "The run was interrupted")
    if background:
        require(native["minimized"] and diag["visibility"] == "hidden", "The window was not minimized")
    else:
        require(native["key"] and native["visible"] and not native["minimized"]
                and diag["hasFocus"] and diag["visibility"] == "visible", "The run lost focus or visibility")
    scale = native["scale"]
    require(number(scale) and scale > 0 and abs(diag["devicePixelRatio"] - scale) < 0.01,
            "Display scale changed")
    if label != "shell-ready" and not background:
        require(abs(native["width"] - 1200 * scale) <= 1 and abs(native["height"] - 800 * scale) <= 1,
                "The window did not keep its requested size")
    sessions = diag["ghosttySessions"]
    expected = pane_count(scenario, label)
    visible = sum(s["visible"] for s in sessions)
    require(len(sessions) == expected
            and all(not s["shellExited"] and not s["startupError"] and not s["rendererError"] for s in sessions)
            and (background or visible == (2 if expected == 2 else 1)), "The live PTY layout changed")
    if label.startswith("switch-"):
        require(any(tab["active"] and tab["id"] == event["tab"] for tab in diag["tabs"]),
                "The requested tab was not active")
    if label == "setup-complete" and scenario["name"] == "fs-churn":
        require(event["expanded"] == scenario["fsSourceDirs"], "The fixture folders were not visible")
    renderers = diag["surfaceBackends"]
    panes = sorted((pane_origin(s, scenario) for s in sessions), key=lambda s: s["pty"])
    require(len(renderers) == 1, "The active renderer could not be established")
    ids = check_panes(panes, expected, renderers[0])
    result = {
        "phase": label, "ptys": expected, "visible": visible, "scale": scale,
        "width": native["width"], "height": native["height"], "webview2": native["webview2"],
        "renderer": renderers[0], "ptyIds": ids, "panes": panes,
    }
    if label in ("minimized", "restored"):
        require(number(event["hiddenMs"]) and event["hiddenMs"] >= 10000, "Short background interval")
        result["hiddenMs"] = event["hiddenMs"]
    if label == "shell-ready":
        points = [event[k] for k in ("driverStartMs", "sessionReadyMs", "inputMs", "observedMs", "uptimeMs")]
        require(all(number(t) for t in points) and points == sorted(points), "Invalid startup times")
        result["webview"] = {k: event[k] for k in
                             ("driverStartMs", "sessionReadyMs", "inputMs", "observedMs", "bufferReads")}
    if label == "echo":
        for key in ("bufferMs", "nextRafMs"):
            result[key] = distribution(event[key])
            require(result[key]["n"] == 30, "Incomplete echo measurement")
        require(event["bufferReads"] >= 30, "Incomplete buffer observations")
        result["bufferReads"] = event["bufferReads"]
    if label in ("echo", "cycles-complete") or label.startswith("drag-") or (
            label == "measure-end" and scenario["name"] == "agents-steady"):
        frames = event.get("smooth")
        require(frames and frames["rafIntervalMs"]["n"] > 0, "Missing animation samples")
        gpu = result["renderer"] == "ghostty-webgpu"
        require(not gpu or frames["frameIntervalMs"]["n"] > 0, "Missing renderer frame samples")
        result["frames"] = {"rafIntervalMs": distribution(frames["rafIntervalMs"])}
        for key in ("frameIntervalMs", "frameCostMs", "rectLagMs"):
            result["frames"][key] = distribution(frames[key]) if gpu and frames[key]["n"] else None
    if label.startswith("drag-"):
        result["drag"] = {key: event["drag"][key] for key in ("beforePx", "afterPx", "beforeCells", "afterCells")}
    return result


def phases(scenario):
    name = scenario["name"]
    if scenario.get("manualLifecycle"):
        body = ["setup", "minimized", "restored", "closed", "end+10s", "end+30s"]
    elif name == "tabs":
        moves = [f"switch-{i + 1}" for i in range(scenario["cycles"])]
        body = ["setup", "baseline", *moves, "cycles-complete", "end+10s", "end+30s"]
    elif name == "split-drag":
        moves = [f"drag-{i + 1}" for i in range(scenario["cycles"])]
        body = ["setup", "baseline", *moves, "resize-settled", "end+10s", "end+30s"]
    else:
        body = ["setup-complete", "measure-start", "measure-end"]
        if name == "idle":
            body.append("echo")
    return ["shell-ready", *body, "done"]


def nodes(sample):
    return {p["pid"] for p in sample["processes"] if p["role"] == "node"}


def metrics(scenario, samples, series):
    require([s["phase"] for s in samples] == phases(scenario), "Missing or out-of-order lab phases")
    for row in samples:
        count = pane_count(scenario, row["phase"])
        panes = row.get("panes")
        require(row.get("ptys") == count and isinstance(panes, list) and len(panes) == count
                and all(isinstance(pane, dict) for pane in panes), "Incomplete saved terminal layout")
        checked = [pane_origin(pane, scenario, saved=True) for pane in panes]
        require(check_panes(checked, count, row["renderer"]) == row.get("ptyIds"), "Terminal IDs do not match")
    by_name = {s["phase"]: s for s in samples}
    loaded = samples[1]
    require(samples[0]["ptyIds"][0] in loaded["ptyIds"], "The first terminal was replaced")
    require(samples[0]["panes"][0] in loaded["panes"], "The first model or surface was replaced")
    agents = nodes(loaded)
    if loaded["ptys"] > 1:
        require(len(agents) == loaded["ptys"] - int(scenario.get("manualLifecycle", False)),
                "Incomplete simulated workload")
    for row in samples:
        expected = samples[0] if row["ptys"] == 1 else loaded
        require(row["ptyIds"] == expected["ptyIds"], "A terminal was replaced")
        require(row["panes"] == expected["panes"], "A model or surface changed during the run")
        require(nodes(row) == (agents if row["ptys"] > 1 else set()), "The simulated workload changed")
    if scenario.get("manualLifecycle"):
        first, last = by_name["end+10s"], by_name["end+30s"]
    else:
        first = by_name.get("measure-start", by_name.get("baseline"))
        last = next(by_name[key] for key in ("measure-end", "cycles-complete", "resize-settled") if key in by_name)
    duration = last["elapsedS"] - first["elapsedS"]
    require(duration > 0 and ("durationS" not in scenario or
            scenario["durationS"] - 0.1 <= duration <= scenario["durationS"] + 2),
            "Interrupted measurement interval")
    require(all(s["scale"] == first["scale"] and s["webview2"] == first["webview2"]
                and s["renderer"] == first["renderer"] for s in samples),
            "Environment changed during measurement")
    end = by_name.get("end+30s", last)
    peak_start = loaded if scenario.get("manualLifecycle") else first
    start_s, end_s = peak_start["elapsedS"], end["elapsedS"]
    points = [s for s in series if start_s < s["elapsedS"] < end_s]
    times = [start_s, *(s["elapsedS"] for s in points), end_s]
    require(len(points) >= 2 and all(0 < b - a < 2.5 for a, b in zip(times, times[1:])),
            "The process sampler missed an interval")
    for row in points:
        running = nodes(row)
        if "restored" in by_name and row["elapsedS"] > by_name["restored"]["elapsedS"]:
            closing = row["elapsedS"] < by_name["closed"]["elapsedS"]
            require(running <= agents if closing else not running, "Unexpected process during tab closure")
        else:
            require(running == agents, "The simulated workload changed")
    cpu = last["cpuSeconds"] - first["cpuSeconds"]
    require(cpu >= 0, "Invalid process CPU time")
    peak_points = points + [s for s in samples if start_s <= s["elapsedS"] <= end_s]
    costs = [row["sampleMs"] for row in series] + [s["sampleMs"] for s in samples]
    active = {
        "elapsedS": round(duration, 3), "cpuPercentOneCore": round(100 * cpu / duration, 3),
        "peakPrivateBytes": max(s["privateBytes"] for s in peak_points),
        "peakProcesses": max(s["processCount"] for s in peak_points),
        "peakHandles": max(s["handles"] for s in peak_points),
        "cpuStartPhase": first["phase"], "cpuEndPhase": last["phase"],
        "endPhase": end["phase"], "endPrivateBytes": end["privateBytes"],
        "endHandles": end["handles"], "endProcesses": end["processCount"],
        "sampleMs": {"n": len(costs), "p50": median(costs), "p95": sorted(costs)[math.ceil(.95 * len(costs)) - 1]},
    }
    if "echo" in by_name:
        active.update({key: by_name["echo"][key] for key in ("bufferMs", "nextRafMs", "bufferReads")})
    return active


def comparison_metrics(report):
    values = metrics(report["config"]["scenarioJson"], report["samples"], report["series"])
    result = {k: v for k, v in {**report["startup"], **values}.items() if number(v)}
    for row in report["samples"]:
        for key, dist in row.get("frames", {}).items():
            if dist:
                values[f"{row['phase']}.{key}"] = dist
    for key, dist in values.items():
        if isinstance(dist, dict):
            for percentile in ("p50", "p95"):
                result[f"{key}.{percentile}"] = dist[percentile]
    return result


def check_arm(reports):
    require(reports, "Missing Windows comparison samples")
    first = reports[0]
    revision, digest = first.get("sourceRevision"), first.get("appBinarySha256")
    require(isinstance(revision, str) and re.fullmatch("[0-9a-f]{40}", revision)
            and isinstance(digest, str) and re.fullmatch("[0-9a-f]{64}", digest),
            "Missing Windows revision or binary digest")
    require(all(run.get("sourceRevision") == revision and run.get("appBinarySha256") == digest
                for run in reports), "Mixed revisions or binaries in a Windows comparison group")


def comparison_key(report):
    require(report.get("platform") == "Windows" and report.get("qualification", {}).get("qualified") is True,
            "Compare qualified Windows runs only")
    require(report["qualification"].get("loopbackChecks") == len(report["samples"]) + 2,
            "Missing network isolation checks")
    sample = report["samples"][0]
    return report["config"], report["environment"], sample["scale"], sample["renderer"], sample["webview2"]
