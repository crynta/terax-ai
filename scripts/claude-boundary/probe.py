#!/usr/bin/env python3
"""No-login startup probe. Never runs doctor, tools, or a real API request.

Run under an environment that denies Unix socket binding to reproduce the
initialization failure. Exit 1 means Claude continued after that failure;
exit 2 means inconclusive (including when the host permits sandbox startup).
Retains only disposable fixture files for review. Does not launch a daemon.
"""
import argparse
import json
from pathlib import Path
import subprocess
import tempfile


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--claude", required=True, type=Path)
    args = parser.parse_args()
    binary = args.claude.resolve(strict=True)
    root = Path(tempfile.mkdtemp(prefix="terax-spike-176-"))
    for name in ("home", "config", "project", "sibling", "tmp"):
        (root / name).mkdir()
    env = {
        "PATH": "/usr/bin:/bin:/usr/sbin:/sbin",
        "HOME": str(root / "home"),
        "CLAUDE_CONFIG_DIR": str(root / "config"),
        "TMPDIR": str(root / "tmp"),
        "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC": "1",
        "DISABLE_AUTOUPDATER": "1",
        "ANTHROPIC_API_KEY": "terax-spike-not-a-real-key",
        "ANTHROPIC_BASE_URL": "http://127.0.0.1:9",
    }
    settings = {
        "sandbox": {
            "enabled": True,
            "failIfUnavailable": True,
            "autoAllowBashIfSandboxed": False,
            "allowUnsandboxedCommands": False,
            "filesystem": {"disabled": False, "allowWrite": [str(root / "project")]},
            "network": {"strictAllowlist": True, "allowedDomains": []},
        },
        "permissions": {
            "blockWritesOutsideWorkingDirectories": True,
            "ask": ["Bash", f"Edit(/{root}/project/**)"],
            "deny": ["WebFetch", "WebSearch", "Agent", "Task"],
        },
    }
    cfg = root / "worker.json"
    cfg.write_text(json.dumps(settings, indent=2) + "\n")
    log = root / "startup.log"
    argv = [str(binary), "--bare", "--setting-sources", "", "--settings", str(cfg),
            "--debug-file", str(log), "--print", "--max-turns", "1",
            "Synthetic startup probe: do not run tools."]
    try:
        result = subprocess.run(argv, cwd=root / "project", env=env,
                                capture_output=True, timeout=8)
        output = result.stdout + result.stderr
        status = result.returncode
    except subprocess.TimeoutExpired as exc:
        # subprocess.run kills and waits for its own child before raising.
        output = (exc.stdout or b"") + (exc.stderr or b"")
        status = "timeout (child killed and reaped)"
    (root / "output.txt").write_bytes(output)
    lines = log.read_text().splitlines() if log.exists() else []
    failed = next((i for i, line in enumerate(lines)
                   if "Failed to initialize sandbox:" in line), None)
    continued = failed is not None and any("[API REQUEST]" in line for line in lines[failed + 1:])
    verdict = "FAIL: API attempted after sandbox initialization failed" if continued else "INCONCLUSIVE"
    summary = {"verdict": verdict, "exit": status, "fixture": str(root),
               "evidence": [line for line in lines if "Failed to initialize sandbox:" in line
                            or "[API REQUEST]" in line]}
    (root / "result.json").write_text(json.dumps(summary, indent=2) + "\n")
    print(json.dumps(summary, indent=2))
    return 1 if continued else 2


if __name__ == "__main__":
    raise SystemExit(main())
