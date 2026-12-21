import json
import math
import os
import statistics
import subprocess
import sys

TEST = "modules::pty::native::model::tests::native_metadata_pair"


def measure(binary, arm):
    p = subprocess.run([binary, TEST, "--ignored", "--exact", "--nocapture",
                        "--test-threads=1", "--color=never"],
                       capture_output=True, text=True, timeout=60)
    if p.returncode or "test result: ok. 1 passed; 0 failed; 0 ignored;" not in p.stdout:
        with open(f"failed-{arm}.log", "x") as log:
            log.write(p.stdout + p.stderr)
        where = next((line.split("native_metadata_pair.rs:")[1].split(":")[0]
                      for line in p.stderr.splitlines() if "native_metadata_pair.rs:" in line), "")
        detail = f" at line {where}" if where.isdecimal() else ""
        raise ValueError(f"expected one successful test{detail}")
    lines = [s.removeprefix("NATIVE_PAIR ") for s in p.stderr.splitlines()
             if s.startswith("NATIVE_PAIR ")]
    if len(lines) != 1:
        raise ValueError("expected one measurement")
    r = json.loads(lines[0])
    if r["value_control"] is not (arm == "A"):
        raise ValueError("wrong implementation")
    if (r["warmup"], r["frames"], r["duplicate_frames"], r["idle_frames"]) != (32, 128, 0, 0):
        raise ValueError("unexpected workload")
    if r["idle_ns"] < 10**9 or r["idle_process_ticks"] < 0 or r["bytes"] <= 0:
        raise ValueError("invalid counters")
    on, off = r["trailers"]
    if 2004 not in on["modes"] or 2004 in off["modes"] or r["probe"]["search"]["totalMatches"] != 1:
        raise ValueError("invalid mode or search result")
    for path in ("changed", "duplicate"):
        data = r[path]
        xs = sorted(data["samples_ns"])
        if len(xs) != 128 or data["n"] != 128 or xs[0] < 0 or (
            statistics.median(xs), xs[121]
        ) != (data["median_ns"], data["p95_ns"]):
            raise ValueError("invalid sample statistics")
    return r


def stats(xs):
    return dict(median=statistics.median(xs), p95=sorted(xs)[math.ceil(.95 * len(xs)) - 1],
                sample_sd=round(statistics.stdev(xs), 4))


def main(a, b):
    hz = os.sysconf("SC_CLK_TCK")
    bins = {"A": a, "B": b}
    pairs = []
    reference = None
    with open("pairs.jsonl", "x") as out:
        for i in range(20):
            pair = {}
            for arm in ("AB" if i % 2 == 0 else "BA"):
                try:
                    r = measure(bins[arm], arm)
                    semantic = json.dumps([r["trailers"], r["probe"], r["bytes"]], sort_keys=True)
                    if reference is not None and semantic != reference:
                        raise ValueError("metadata or byte count mismatch")
                    reference = semantic
                except (ValueError, KeyError, TypeError, OSError, subprocess.TimeoutExpired) as e:
                    reason = str(e) if type(e) is ValueError else type(e).__name__
                    sys.exit(f"pair {i+1} arm {arm} failed ({reason})")
                print(json.dumps(dict(pair=i+1, arm=arm, hz=hz, **r)), file=out, flush=True)
                pair[arm] = {k: r[k] for k in ("first_changed_ns", "idle_process_ticks", "idle_ns")}
                pair[arm]["idle_core_pct"] = 100e9 * r["idle_process_ticks"] / hz / r["idle_ns"]
                for path in ("changed", "duplicate"):
                    for key in ("median_ns", "p95_ns"):
                        pair[arm][path + "." + key] = r[path][key]
            pairs.append(pair)
    print(f"20 pairs, {hz} ticks/s, {r['bytes']} bytes per 128 changes, semantic checks passed")
    for key in pairs[0]["A"]:
        a_vals, b_vals = ([p[arm][key] for p in pairs] for arm in "AB")
        delta = [y - x for x, y in zip(a_vals, b_vals)]
        print(key, json.dumps({"A": stats(a_vals), "B": stats(b_vals), "B-A": stats(delta)}))


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit("usage: python3 pair.py /path/to/A /path/to/B")
    main(*sys.argv[1:])
