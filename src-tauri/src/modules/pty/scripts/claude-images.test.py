#!/usr/bin/env python3
"""Exercise the native shell shims with real TTYs and a fixture executable."""
import os
import pathlib
import pty
import shutil
import subprocess
import tempfile

SCRIPTS = pathlib.Path(__file__).resolve().parent
SWITCH = "CLAUDE_CODE_FORCE_TERMINAL_IMAGES"

def run(shell, extra, expected, custom=False, pipe=False, missing=False):
    with tempfile.TemporaryDirectory() as home:
        stub = pathlib.Path(home) / "claude"
        stub.write_text("""#!/bin/sh
test "$TERAX_PANE_ID" = 73 && test "$TERAX_CONTROL_TOKEN" = fixture-hook || exit 9
test "${CLAUDE_CODE_IMAGE_THUMBNAILS-unset}" = "${EXPECTED_THUMBNAILS-unset}" || exit 10
printf 'switch=<%s> marker=%s arg=%s\\n' "${CLAUDE_CODE_FORCE_TERMINAL_IMAGES-unset}" "${TERAX_DIRECT_IMAGES-unset}" "$1"
""")
        stub.chmod(0o700)
        env = dict(HOME=home, TERAX_PANE_ID="73", TERAX_CONTROL_TOKEN="fixture-hook", TERM="xterm-256color", PATH=home+":/bin:/usr/bin", **extra)
        if shell == "fish":
            argv = ["fish", "--no-config", "-c"]
            code = "function claude; echo custom; end\n" if custom else ""
            code += (SCRIPTS / "claude-images.fish").read_text()
        else:
            env["TERAX_DIRECT_IMAGES"] = "1"
            argv = [shell, "-f", "-c"]
            code = "claude() { echo custom; }\n" if custom else ""
            code += (SCRIPTS / "claude-images.sh").read_text()
        if missing:
            stub.unlink()
            code += "\nfunctions -q claude; and exit 11\necho missing\n" if shell == "fish" else "\n! type claude >/dev/null 2>&1 || exit 11\necho missing\n"
        else:
            code += "\nclaude 'one two'\ncommand claude plain\n"
        argv[0] = shutil.which(shell)
        master, slave = pty.openpty()
        try:
            proc = subprocess.run(argv+[code], stdin=slave, stdout=subprocess.PIPE if pipe else slave,
                                  stderr=subprocess.PIPE, env=env, timeout=5, check=True)
            out = proc.stdout if pipe else os.read(master, 2048)
        finally:
            os.close(slave)
            os.close(master)
        first = "custom" if custom else "switch=<"+expected+"> marker=unset arg=one two"
        second = "switch=<"+extra.get(SWITCH,"unset")+"> marker=unset arg=plain"
        lines = ["missing"] if missing else [first, second]
        assert out.decode().splitlines() == lines, (shell,extra,out,proc.stderr)

for shell in ("zsh","bash","fish"):
    if not shutil.which(shell):
        print("skip",shell)
        continue
    run(shell, {}, "1")
    run(shell, {}, "unset", missing=True)
    run(shell, {"CLAUDE_CODE_IMAGE_THUMBNAILS":"0", "EXPECTED_THUMBNAILS":"0"}, "1")
    run(shell, {}, "unset", pipe=True)
    run(shell, {}, "unset", custom=True)
    for value in ("0","","user"):
        run(shell, {SWITCH:value}, value)
    for key in ("TERAX_MANAGED_WORKER","TMUX","STY","ZELLIJ","ZELLIJ_SESSION_NAME","SSH_TTY","SSH_CLIENT","SSH_CONNECTION"):
        run(shell, {key:"fixture"}, "unset")
    print("ok",shell)
