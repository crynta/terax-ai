#!/usr/bin/env python3
"""A pretend Claude Code for testing the phone's Agents view without a real agent.

It sends Terax the same hook calls Claude Code's installed hooks send (through $TERAX_CLI),
writes a Claude-format transcript so the phone shows files, the current step and the last
message, and draws Claude-style menus that the phone can answer.

Run it inside a terminal of the Terax app whose phone access you are testing:

    python3 scripts/fork/fake-agent.py            demo: work, permission, question, finish
    python3 scripts/fork/fake-agent.py work       a long working turn (--seconds, default 90;
                                                  --subagents N runs N subagents, default 2)
    python3 scripts/fork/fake-agent.py permission  stops at a Bash permission request
    python3 scripts/fork/fake-agent.py ask        stops at a multiple-choice question

After a turn it waits for w (work), p (permission), a (ask) or q (quit). Quitting ends the
session, so the agent moves to the Ended lane; closing the tab instead marks it Closed.
"""

import argparse
import atexit
import json
import os
import select
import signal
import subprocess
import sys
import termios
import threading
import time
import tty
import uuid
from pathlib import Path

CLI = os.environ.get("TERAX_CLI")
SESSION = str(uuid.uuid4())
CWD = os.getcwd()
TRANSCRIPT = Path.home() / ".claude" / "projects" / "-terax-fake-agent" / f"{SESSION}.jsonl"

STEPS = [
    ("Read", {"file_path": "src/app.ts"}, "120 lines"),
    ("Grep", {"pattern": "createServer", "path": "src"}, "3 matches"),
    ("Edit", {"file_path": "src/server.ts", "old_string": "a", "new_string": "b"}, "ok"),
    ("Bash", {"command": "pnpm check-types", "description": "Type check"}, "no errors"),
    ("Edit", {"file_path": "src/routes/health.ts", "old_string": "a", "new_string": "b"}, "ok"),
    ("Write", {"file_path": "src/routes/health.test.ts", "content": "test"}, "ok"),
    ("Read", {"file_path": "package.json"}, "40 lines"),
    ("Edit", {"file_path": "src/app.ts", "old_string": "a", "new_string": "b"}, "ok"),
]

QUESTIONS = [
    ("Which database should the demo app use?", ["Postgres", "SQLite", "No database for now"]),
    ("How should failed health checks be reported?", ["Log only", "Return 503", "Both"]),
]

_saved_tty = None
_ended = False
_step = 0
_question = 0


def tty_raw():
    global _saved_tty
    if _saved_tty is None and sys.stdin.isatty():
        _saved_tty = termios.tcgetattr(sys.stdin)
        tty.setcbreak(sys.stdin)


def tty_restore():
    if _saved_tty is not None:
        termios.tcsetattr(sys.stdin, termios.TCSADRAIN, _saved_tty)


def out(text=""):
    sys.stdout.write(text + "\n")
    sys.stdout.flush()


def hook(event, payload=None):
    body = {
        "session_id": SESSION,
        "transcript_path": str(TRANSCRIPT),
        "cwd": CWD,
        "hook_event_name": event,
        **(payload or {}),
    }
    result = subprocess.run(
        [CLI, "hook", "claude", event],
        input=json.dumps(body),
        capture_output=True,
        text=True,
    )
    try:
        return json.loads(result.stdout.strip() or "{}")
    except json.JSONDecodeError:
        return {}


def record(entry):
    entry.setdefault("isSidechain", False)
    entry.setdefault("timestamp", time.strftime("%Y-%m-%dT%H:%M:%S.000Z", time.gmtime()))
    with TRANSCRIPT.open("a") as file:
        file.write(json.dumps(entry) + "\n")


def said_user(text):
    record({"type": "user", "message": {"role": "user", "content": text}})


def said_assistant(text):
    record({
        "type": "assistant",
        "message": {"id": f"m{uuid.uuid4().hex[:8]}", "role": "assistant",
                    "content": [{"type": "text", "text": text}]},
    })


def tool_started(name, args):
    tool_id = f"t{uuid.uuid4().hex[:8]}"
    if "file_path" in args:
        args = {**args, "file_path": os.path.join(CWD, "demo", args["file_path"])}
    record({
        "type": "assistant",
        "message": {"id": f"m{uuid.uuid4().hex[:8]}", "role": "assistant",
                    "content": [{"type": "tool_use", "id": tool_id, "name": name, "input": args}]},
    })
    return tool_id


def tool_finished(tool_id, text, error=False):
    record({
        "type": "user",
        "message": {"role": "user", "content": [
            {"type": "tool_result", "tool_use_id": tool_id, "content": text, "is_error": error}]},
    })


def key_ready(timeout):
    return bool(select.select([sys.stdin], [], [], timeout)[0])


def read_key():
    char = os.read(sys.stdin.fileno(), 1).decode(errors="ignore")
    if char != "\x1b":
        return char
    if not key_ready(0.05):
        return "esc"
    rest = os.read(sys.stdin.fileno(), 2).decode(errors="ignore")
    return {"[A": "up", "[B": "down"}.get(rest, "")


def menu(lines, options, hint, stop=None):
    """Draws a Claude-style menu, erased once answered, and returns the chosen index (None once
    stop() is true)."""
    selected = 0
    drawn = 0

    def draw():
        nonlocal drawn
        if drawn:
            sys.stdout.write(f"\x1b[{drawn}A\x1b[J")
        rows = list(lines)
        for index, label in enumerate(options):
            pointer = "❯" if index == selected else " "
            rows.append(f" {pointer} {index + 1}. {label}")
        rows += ["", f" {hint}"]
        sys.stdout.write("\n".join(rows) + "\n")
        sys.stdout.flush()
        drawn = len(rows)

    def done(result):
        sys.stdout.write(f"\x1b[{drawn}A\x1b[J")
        sys.stdout.flush()
        return result

    draw()
    while True:
        if stop and stop():
            return done(None)
        if not key_ready(0.1):
            continue
        key = read_key()
        if key == "up":
            selected = (selected - 1) % len(options)
        elif key == "down":
            selected = (selected + 1) % len(options)
        elif key.isdigit() and 1 <= int(key) <= len(options):
            selected = int(key) - 1
            draw()
            return done(selected)
        elif key in ("\n", "\r"):
            return done(selected)
        elif key == "esc":
            return done(len(options) - 1)
        draw()


SUBAGENTS = ["Explore the PTY hub", "Review the diff", "Find the flaky test", "Check the docs",
             "Map the call sites", "Benchmark the parser", "Audit the API", "Scan for TODOs",
             "Read the changelog", "Trace the watch loop", "Inspect the CSS", "Draft the summary"]


def work(seconds, subagents=0):
    global _step
    deadline = time.time() + seconds
    running = []
    for index in range(subagents):
        name = SUBAGENTS[index % len(SUBAGENTS)]
        out(f"\u25cf Task({name})")
        running.append(tool_started("Task", {"description": name, "prompt": name}))
    if running:
        out(f"  {len(running)} subagents running")
    while time.time() < deadline:
        name, args, result = STEPS[_step % len(STEPS)]
        _step += 1
        shown = args.get("file_path") or args.get("command") or args.get("pattern")
        out(f"● {name}({shown})")
        tool_id = tool_started(name, dict(args))
        time.sleep(min(2.5, max(0.2, deadline - time.time())))
        tool_finished(tool_id, result)
        out(f"  └ {result}")
        if _step % 3 == 0:
            note = f"Step {_step} done; moving on to the next file."
            said_assistant(note)
            out(note)
        time.sleep(0.5)
        if running and time.time() > deadline - seconds / 3:
            tool_finished(running.pop(), "done")
    for tool_id in running:
        tool_finished(tool_id, "done")
    if subagents:
        out(f"  {subagents} subagents finished")


def start_turn(prompt):
    out()
    out(f"> {prompt}")
    said_user(prompt)
    hook("UserPromptSubmit", {"prompt": prompt})


def finish_turn(summary):
    said_assistant(summary)
    out()
    out(summary)
    hook("Stop", {"stop_hook_active": False, "last_assistant_message": summary})


def permission():
    command = "pnpm test --filter demo"
    payload = {
        "tool_name": "Bash",
        "tool_input": {"command": command, "description": "Run the demo app's tests"},
        "permission_suggestions": [{
            "type": "addRules",
            "rules": [{"toolName": "Bash", "ruleContent": "pnpm test:*"}],
            "behavior": "allow",
            "destination": "localSettings",
        }],
    }
    tool_id = tool_started("Bash", payload["tool_input"])
    answer = {}
    waiting = threading.Thread(target=lambda: answer.update(hook("PermissionRequest", payload)))
    waiting.start()
    out()
    picked = menu(
        [" Bash command", "", f"   {command}", "   Run the demo app's tests", "",
         " Do you want to proceed?"],
        ["Yes", "Yes, and don't ask again for pnpm test commands",
         "No, and tell Claude what to do differently (esc)"],
        "Esc to cancel",
        stop=lambda: not waiting.is_alive(),
    )
    waiting.join()
    decision = answer.get("hookSpecificOutput", {}).get("decision", {})
    behavior = decision.get("behavior")
    if behavior is None:
        behavior = "deny" if picked == 2 else "allow"
        where = "at the Mac"
    else:
        where = "from the phone"
    remembered = " and remembered the rule" if decision.get("updatedPermissions") or picked == 1 else ""
    out()
    out(f"Answered {where}: {behavior}{remembered}")
    if behavior == "allow":
        out(f"● Bash({command})")
        time.sleep(3)
        tool_finished(tool_id, "24 passed")
        out("  └ 24 passed")
    else:
        tool_finished(tool_id, decision.get("message") or "The user denied this command", error=True)


def ask():
    global _question
    text, options = QUESTIONS[_question % len(QUESTIONS)]
    _question += 1
    hook("Notification", {"message": "Claude has a question for you",
                          "notification_type": "elicitation_dialog"})
    out()
    picked = menu([text], options, "Enter to select · ↑/↓ to navigate · Esc to cancel")
    out()
    out(f"Answer: {options[picked]}")
    said_assistant(f"Going with {options[picked]}.")


def end_session(*_):
    global _ended
    if not _ended:
        _ended = True
        hook("SessionEnd", {"reason": "prompt_input_exit"})
        TRANSCRIPT.unlink(missing_ok=True)
    tty_restore()


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("scenario", nargs="?", default="demo", choices=["demo", "work", "permission", "ask"])
    parser.add_argument("--seconds", type=int, default=90, help="length of the work scenario")
    parser.add_argument("--subagents", type=int, default=2, help="subagents to run while working (0-12)")
    args = parser.parse_args()
    if not CLI or not os.environ.get("TERAX_PANE_ID"):
        sys.exit("Run this inside a Terax terminal: TERAX_CLI and TERAX_PANE_ID are not set.")

    TRANSCRIPT.parent.mkdir(parents=True, exist_ok=True)
    atexit.register(end_session)
    signal.signal(signal.SIGINT, lambda *_: sys.exit(0))
    signal.signal(signal.SIGHUP, lambda *_: sys.exit(0))
    tty_raw()

    out("fake claude (Terax phone test)  session " + SESSION[:8])
    hook("SessionStart", {"source": "startup"})

    scenario = args.scenario
    while True:
        if scenario == "work":
            start_turn("Add a health check endpoint to the demo app")
            work(args.seconds, max(0, min(12, args.subagents)))
            finish_turn(f"Added the health check. Touched {_step} steps; tests pass.")
        elif scenario == "permission":
            start_turn("Run the demo app's tests")
            work(6)
            permission()
            finish_turn("Done with the test run.")
        elif scenario == "ask":
            start_turn("Set up storage for the demo app")
            work(6)
            ask()
            work(6)
            finish_turn("Storage is set up.")
        elif scenario == "demo":
            start_turn("Add a health check endpoint and test it")
            work(15, max(0, min(12, args.subagents)))
            permission()
            work(6)
            ask()
            work(6)
            finish_turn("Health check added and tested.")
        out()
        out(" [w] work   [p] permission   [a] ask   [q] quit")
        while True:
            key = read_key() if key_ready(None) else ""
            scenario = {"w": "work", "p": "permission", "a": "ask"}.get(key)
            if key == "q":
                return
            if scenario:
                break


if __name__ == "__main__":
    main()
