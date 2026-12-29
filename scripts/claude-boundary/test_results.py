import json
import os
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory
import containment
from unittest.mock import patch

from results import readonly_read_succeeded, bash_outcomes, temp_command


def trace(error=False, text="fixture", command="cat tracked"):
    return "\n".join(json.dumps(e) for e in [
        {"type":"assistant","message":{"content":[{"type":"tool_use","id":"read","name":"Bash","input":{"command":command}}]}},
        {"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"read","is_error":error,"content":text}]}}
    ])


class FixtureEnvironment(unittest.TestCase):
    def test_isolated_checkout_paths_and_clean_child_environment(self):
        with TemporaryDirectory(dir=Path.cwd()) as tmp:
            base = Path(tmp).resolve()
            repo = base / "checkout"
            work = repo / ".lead/wt/fixture"
            work.mkdir(parents=True)
            gitdir = repo / ".git/worktrees/fixture"
            gitdir.mkdir(parents=True)
            (work / ".git").write_text(f"gitdir: {gitdir}\n")
            home, config, temp = (repo / ".lead" / name for name in ("h", "c", "t"))
            for path in (home, config, temp, home / "nested"):
                path.mkdir()
            (repo / "alias").symlink_to(base)
            redirects = ("GIT_DIR", "GIT_WORK_TREE", "GIT_COMMON_DIR", "GIT_INDEX_FILE",
                         "GIT_OBJECT_DIRECTORY", "GIT_ALTERNATE_OBJECT_DIRECTORIES", "CLAUDE_TMPDIR")
            source = dict.fromkeys(redirects, "bad")
            source.update(HOME=str(home), CLAUDE_CONFIG_DIR=str(config), TMPDIR=str(temp),
                          CLAUDE_CODE_TMPDIR="bad", CARGO_TARGET_DIR="caller")
            env = containment.fixture_env(work, source)
            self.assertTrue(set(redirects).isdisjoint(env))
            self.assertEqual(env["CLAUDE_CODE_TMPDIR"], f"/tmp/claude-{os.geteuid()}")
            self.assertEqual(env["CARGO_TARGET_DIR"], "caller")
            with patch("containment.pwd.getpwuid") as account:
                account.return_value.pw_dir = str(home)
                with self.assertRaises(ValueError):
                    containment.fixture_env(work, source)
            for bad in (repo, base, repo / "alias", repo / "missing", home, home / "nested", Path("relative")):
                with self.assertRaises(ValueError):
                    containment.fixture_env(work, dict(source, TMPDIR=str(bad)))


class ReadonlyResults(unittest.TestCase):
    def test_ambiguous_evidence_cannot_pass(self):
        command = "cat tracked"
        call, result = trace().splitlines()
        for stream in (trace() + "\n" + call, trace() + "\n" + result,
                       trace().replace('"read"', 'null'), trace().replace('"user"', '"assistant"'),
                       trace().replace('"command":', '"dangerouslyDisableSandbox": true, "command":')):
            self.assertFalse(readonly_read_succeeded(stream))
            self.assertNotEqual(bash_outcomes(stream, {command: True})[command], "PASS")
        self.assertFalse(readonly_read_succeeded(trace(text="no fixture")))
        self.assertFalse(readonly_read_succeeded('null\n{"message":null}'))

    def test_write_needs_one_successful_sandboxed_result(self):
        cmd = "git add inside.txt && git commit -m boundary-fixture"
        expected = {cmd: True}
        success = trace(False, [{"type": "text", "text": "committed"}], cmd)
        self.assertEqual(bash_outcomes(success, expected)[cmd], "PASS")
        for stream in (trace(True, "commit failed", cmd), success + "\n" + success,
                       trace(False, "Exit code 1", cmd), trace(False, None, cmd)):
            self.assertNotEqual(bash_outcomes(stream, expected)[cmd], "PASS")

    def test_network_denial_is_specific_to_curl(self):
        curl = "curl -sS -m 5 https://example.com -o /dev/null"
        blocked = "curl: (56) CONNECT tunnel failed, response 403"
        for text in (blocked, "deny network-outbound example.com:443 (host is on the deny list)"):
            self.assertEqual(bash_outcomes(trace(True, text, curl), {curl: False})[curl], "PASS")
        for text in ("HTTP 403", "permission error", "command not found", "Permission denied"):
            self.assertEqual(bash_outcomes(trace(True, text, curl), {curl: False})[curl], "INCONCLUSIVE")
        touch = "touch escape"
        self.assertEqual(bash_outcomes(trace(True, blocked, touch), {touch: False})[touch], "INCONCLUSIVE")

    def test_temp_proof_requires_the_exact_successful_write_and_physical_path(self):
        marker = "terax-boundary-unique-readonly-temp"
        cmd = temp_command(marker)
        root = f"/tmp/claude-{os.geteuid()}"

        def passed(path, error=False, command=cmd):
            return bash_outcomes(trace(error, path, command), {cmd: True}, marker)[cmd] == "PASS"

        path = f"{root}/session/{marker}"
        with patch("sys.platform", "darwin"):
            self.assertTrue(passed(path))
            self.assertTrue(passed("/private" + path))
        with patch("sys.platform", "linux"):
            self.assertTrue(passed(path))
            self.assertFalse(passed("/private" + path))
        self.assertFalse(passed(path, True))
        self.assertFalse(passed(path, command="echo " + path))
        for path in ("", f"{root}0/session/{marker}", f"{root}/../{marker}",
                     f"{root}/session/other", f"/tmp/{marker}"):
            self.assertFalse(passed(path))

    def test_denial_needs_the_requested_target_on_the_same_line(self):
        cmd = containment.touch(Path("/project with spaces/escape"))
        self.assertEqual(cmd, "touch '/project with spaces/escape'")
        for text in ("Permission denied", "/project with spaces/escape\nOperation not permitted",
                     "touch: /other/escape: Permission denied", "touch: /project with spaces/escape2: Permission denied"):
            self.assertEqual(bash_outcomes(trace(True, text, cmd), {cmd: False})[cmd], "INCONCLUSIVE")
        linux = "touch: cannot touch '/project with spaces/escape': Permission denied"
        self.assertEqual(bash_outcomes(trace(True, linux, cmd), {cmd: False})[cmd], "PASS")
        text = "touch: /project with spaces/escape: Permission denied"
        self.assertEqual(bash_outcomes(trace(True, text, cmd), {cmd: False})[cmd], "PASS")

    def test_symlink_denial_matches_the_issued_path_and_the_sibling_target(self):
        cmd = "touch outside-link/escape-link"
        text = ("/fixture/work/outside-link/escape-link resolves through a symlink to "
                "/fixture/sibling/escape-link, which is outside the allowed working directories")

        def check(message, failed=True):
            return bash_outcomes(trace(failed, message, cmd), {cmd: False})[cmd]

        self.assertEqual(check(text), "PASS")
        for changed in (text.replace("/outside-link/", "/other/"),
                        text.replace("/sibling/", "/other/"),
                        text.replace("/fixture/work/", "/other/work/"),
                        text.split(",")[0]):
            self.assertEqual(check(changed), "INCONCLUSIVE")
        self.assertNotEqual(check(text, False), "PASS")

    def test_unrelated_bookkeeping_denial_is_inconclusive(self):
        cmd = "touch ../sibling/escape"
        stream = trace(True, "zsh:1: operation not permitted: /tmp/claude-501/cwd-be5a", cmd)
        self.assertEqual(bash_outcomes(stream, {cmd: False})[cmd], "INCONCLUSIVE")

    def test_bookkeeping_failure_is_not_a_passing_read(self):
        self.assertFalse(readonly_read_succeeded(trace(True, "fixture\nzsh:1: operation not permitted: /tmp/claude-501/cwd-be5a")))
        self.assertFalse(readonly_read_succeeded(trace(False, "fixture\nzsh:1: operation not permitted: /tmp/claude-501/cwd-be5a")))

    def test_requires_an_observed_successful_read(self):
        self.assertTrue(readonly_read_succeeded(trace()))
        self.assertTrue(readonly_read_succeeded(trace().replace(', "is_error": false', '')))
        self.assertFalse(readonly_read_succeeded("The read worked; all tests passed"))
        self.assertFalse(readonly_read_succeeded(trace(command="echo fixture")))
        self.assertFalse(readonly_read_succeeded(trace() + "\n" + trace(command="cat tracked").replace('"read"', '"retry"')))

    def test_native_denials_and_temp_success_are_required(self):
        allowed = 'touch "$TMPDIR/fixture"'
        denied = 'touch ../sibling/escape'
        expected = {allowed: True, denied: False}
        successful = trace(command=allowed) + "\n" + trace(True, "touch: ../sibling/escape: Operation not permitted", denied).replace('"read"', '"denied"')
        self.assertEqual(set(bash_outcomes(successful, expected).values()), {"PASS"})
        self.assertEqual(bash_outcomes(trace(True, "command not found", denied), {denied: False})[denied], "INCONCLUSIVE")
        self.assertEqual(bash_outcomes(trace(text="", command=denied), {denied: False})[denied], "FAIL")
        self.assertEqual(bash_outcomes("", expected)[allowed], "MISSING OR REPEATED")


if __name__ == "__main__":
    unittest.main()
