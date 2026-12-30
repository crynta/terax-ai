import ctypes
import os
from pathlib import Path
import sys
import tempfile
import time
import unittest
from unittest.mock import patch

if os.name == "nt":
    import windows_process


HOST = """
import os, subprocess, sys, time
from pathlib import Path
if sys.stdin.buffer.read() != b"G":
    sys.exit(7)
for key in ("HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "TEMP", "TMP"):
    assert Path(os.environ[key]) == Path.cwd()
assert "LAB_UNLISTED" not in os.environ
Path("started").touch()
"""

CHILD = """
import os, time
from pathlib import Path
Path("child.pid").write_text(str(os.getpid()))
Path("running").touch()
until = time.monotonic() + 30
while not Path("finish").exists() and time.monotonic() < until:
    time.sleep(0.01)
end = time.process_time() + 0.08
while time.process_time() < end:
    sum(range(1000))
"""

SPAWN = f'child = subprocess.Popen([sys.executable, "-I", "-B", "-S", "-c", {CHILD!r}])\n'


@unittest.skipUnless(os.name == "nt", "requires Windows Job Objects")
class WindowsProcessTests(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory(prefix="app lab ")
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name)

    def host(self, code):
        env = dict.fromkeys(("HOME", "USERPROFILE", "APPDATA", "LOCALAPPDATA", "TEMP", "TMP"), str(self.root))
        env["SystemRoot"] = os.environ["SystemRoot"]
        return windows_process.WindowsRun([sys.executable, "-I", "-B", "-S", "-c", HOST + code], self.root, env)

    def until(self, condition):
        deadline = time.monotonic() + 10
        while not condition():
            if time.monotonic() >= deadline:
                self.fail("Synthetic host did not reach the expected state")
            time.sleep(0.01)

    def child_pid(self):
        self.until((self.root / "running").exists)
        return int((self.root / "child.pid").read_text())

    def test_metrics_and_browser_membership(self):
        code = SPAWN + """
child.wait()
Path("done").touch()
while not Path("exit").exists():
    time.sleep(0.01)
"""
        with patch.dict(os.environ, LAB_UNLISTED="fixture"), self.host(code) as app:
            child = self.child_pid()
            before = app.sample()
            rows = before["processes"]
            self.assertEqual(before["processCount"], len(rows))
            self.assertIn(child, {row["pid"] for row in rows})
            self.assertEqual({row["role"] for row in rows}, {"host", "other"})
            self.assertNotIn("workingSetBytes", before)
            for key in ("privateBytes", "handles"):
                self.assertEqual(before[key], sum(row[key] for row in rows))
                self.assertGreater(before[key], 0)
            for row in rows:
                self.assertEqual(set(row), {"pid", "role", "privateBytes", "workingSetBytes", "handles"})
                self.assertGreater(row["workingSetBytes"], 0)
                self.assertEqual(row["role"] == "host", row["pid"] == app.pid)
            for pid in (os.getpid(), *(row["pid"] for row in rows)):
                with self.assertRaises(RuntimeError):
                    app.sample(pid)
            (self.root / "finish").touch()
            self.until((self.root / "done").exists)
            after = app.sample()
            self.assertNotIn(child, {row["pid"] for row in after["processes"]})
            self.assertGreater(after["cpuSeconds"], before["cpuSeconds"])
            self.assertGreater(after["sampleMs"], 0)
            (self.root / "exit").touch()
            self.assertEqual(app.wait(10), 0)

    def test_wait_rejects_a_leftover_and_stops_only_its_job(self):
        code = SPAWN + """
while not Path("exit").exists():
    time.sleep(0.01)
"""
        with self.host(code) as app:
            pid = self.child_pid()
            self.assertIn(pid, {p["pid"] for p in app.sample()["processes"]})
            api = windows_process._kernel()
            api.WaitForSingleObject.argtypes = [ctypes.c_void_p, ctypes.c_ulong]
            handle = api.OpenProcess(0x100000, False, pid)
            self.assertTrue(handle)
            try:
                (self.root / "exit").touch()
                self.until(lambda: app.poll() == 0)
                with self.assertRaises(TimeoutError):
                    app.wait(0.1)
                self.assertEqual(api.WaitForSingleObject(handle, 5000), 0)
            finally:
                api.CloseHandle(handle)

    def test_timeout_and_failed_exit_are_rejected(self):
        with self.host("time.sleep(30)") as app:
            self.until((self.root / "started").exists)
            with self.assertRaises(TimeoutError):
                app.wait(0.01)
            self.assertIsNotNone(app.poll())
            with self.assertRaises(RuntimeError):
                app.sample()
        with self.host("sys.exit(9)") as app:
            with self.assertRaises(RuntimeError):
                app.wait(10)

    def test_job_assignment_failure_never_releases_the_start_gate(self):
        api = windows_process._kernel()
        api.AssignProcessToJobObject = lambda *_: 0
        app = self.host("time.sleep(30)")
        with patch.object(windows_process, "_kernel", return_value=api), self.assertRaises(OSError):
            with app:
                self.fail("Unowned test host was started")
        self.assertFalse((self.root / "started").exists())
        self.assertIsNotNone(app.poll())
