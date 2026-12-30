import ctypes as c
from ctypes import wintypes as w
import math
from pathlib import Path
import subprocess
import time


KILL_ON_JOB_CLOSE = 0x2000
QUERY_LIMITED_INFORMATION = 0x1000
JOB_ACCOUNTING = 1
JOB_PROCESS_IDS = 3
JOB_EXTENDED_LIMITS = 9


class _BasicLimits(c.Structure):
    _fields_ = [
        ("times", c.c_longlong * 2), ("flags", w.DWORD), ("working_set", c.c_size_t * 2),
        ("active", w.DWORD), ("affinity", c.c_size_t), ("priority", w.DWORD), ("scheduling", w.DWORD),
    ]


class _Limits(c.Structure):
    _fields_ = [("basic", _BasicLimits), ("io", c.c_ulonglong * 6), ("memory", c.c_size_t * 4)]


class _Accounting(c.Structure):
    _fields_ = [
        ("user", c.c_longlong), ("kernel", c.c_longlong), ("period", c.c_longlong * 2),
        ("faults", w.DWORD), ("total", w.DWORD), ("active", w.DWORD), ("terminated", w.DWORD),
    ]


class _Members(c.Structure):
    _fields_ = [("assigned", w.DWORD), ("listed", w.DWORD), ("ids", c.c_size_t * 512)]


class _Memory(c.Structure):
    _fields_ = [
        ("size", w.DWORD), ("faults", w.DWORD), ("peak", c.c_size_t), ("working_set", c.c_size_t),
        ("quota", c.c_size_t * 4), ("pagefile", c.c_size_t * 2), ("private", c.c_size_t),
    ]


def _kernel():
    api = c.WinDLL("kernel32", use_last_error=True)
    api.CreateJobObjectW.argtypes = [c.c_void_p, w.LPCWSTR]
    api.CreateJobObjectW.restype = w.HANDLE
    api.SetInformationJobObject.argtypes = [w.HANDLE, c.c_int, c.c_void_p, w.DWORD]
    api.QueryInformationJobObject.argtypes = [w.HANDLE, c.c_int, c.c_void_p, w.DWORD, c.c_void_p]
    api.AssignProcessToJobObject.argtypes = [w.HANDLE, w.HANDLE]
    api.TerminateJobObject.argtypes = [w.HANDLE, w.UINT]
    api.OpenProcess.argtypes = [w.DWORD, w.BOOL, w.DWORD]
    api.OpenProcess.restype = w.HANDLE
    api.IsProcessInJob.argtypes = [w.HANDLE, w.HANDLE, w.PBOOL]
    api.GetProcessHandleCount.argtypes = [w.HANDLE, w.PDWORD]
    api.K32GetProcessMemoryInfo.argtypes = [w.HANDLE, c.POINTER(_Memory), w.DWORD]
    api.QueryFullProcessImageNameW.argtypes = [w.HANDLE, w.DWORD, w.LPWSTR, w.PDWORD]
    api.CloseHandle.argtypes = [w.HANDLE]
    return api


def _checked(value):
    if not value:
        raise c.WinError(c.get_last_error())
    return value


class WindowsRun:
    def __init__(self, command: list[str], cwd: Path, env: dict[str, str]):
        if not command or not Path(command[0]).is_absolute() or not cwd.is_absolute():
            raise ValueError("The test host and its working directory must be absolute")
        self._command = command
        self._cwd = cwd
        self._env = env
        self._process = None
        self._job = None
        self._returncode = None
        self.pid = None

    def __enter__(self):
        if self.pid is not None:
            raise RuntimeError("Start a fresh job for each run")
        self._api = api = _kernel()
        self._job = _checked(api.CreateJobObjectW(None, None))
        try:
            limits = _Limits()
            limits.basic.flags = KILL_ON_JOB_CLOSE
            _checked(api.SetInformationJobObject(self._job, JOB_EXTENDED_LIMITS, c.byref(limits), c.sizeof(limits)))
            self._process = subprocess.Popen(
                self._command, cwd=self._cwd, env=self._env, stdin=subprocess.PIPE, bufsize=0,
                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, creationflags=subprocess.CREATE_NO_WINDOW,
            )
            self.pid = self._process.pid
            with self._process.stdin as gate:
                _checked(api.AssignProcessToJobObject(self._job, int(self._process._handle)))
                if gate.write(b"G") != 1:
                    raise RuntimeError("The test host did not accept the startup signal")
            return self
        except BaseException:
            self._close()
            raise

    def _query(self, kind, value):
        job = self._job
        if not job:
            raise RuntimeError("The test job is closed")
        _checked(self._api.QueryInformationJobObject(job, kind, c.byref(value), c.sizeof(value), None))
        return value

    def _members(self):
        info = self._query(JOB_PROCESS_IDS, _Members())
        ids = sorted(info.ids[:info.listed])
        if len(set(ids)) != info.assigned or info.assigned != info.listed:
            raise RuntimeError("Incomplete process list for the test job")
        return ids

    def _read(self, pid):
        api = self._api
        handle = _checked(api.OpenProcess(QUERY_LIMITED_INFORMATION, False, pid))
        try:
            member = w.BOOL()
            _checked(api.IsProcessInJob(handle, self._job, c.byref(member)))
            if not member.value:
                raise RuntimeError("Process left the test job")
            role = "host" if pid == self.pid else "other"
            if role == "other":
                image = c.create_unicode_buffer(32768)
                length = w.DWORD(len(image))
                _checked(api.QueryFullProcessImageNameW(handle, 0, image, c.byref(length)))
                role = {"msedgewebview2.exe": "webview2", "node.exe": "node"}.get(
                    Path(image.value).name.lower(), "other")
            memory = _Memory(size=c.sizeof(_Memory))
            handles = w.DWORD()
            _checked(api.K32GetProcessMemoryInfo(handle, c.byref(memory), memory.size))
            _checked(api.GetProcessHandleCount(handle, c.byref(handles)))
            return dict(pid=pid, role=role, privateBytes=memory.private,
                        workingSetBytes=memory.working_set, handles=handles.value)
        finally:
            api.CloseHandle(handle)

    def sample(self, browser_pid: int | None = None):
        start = time.perf_counter()
        for _ in range(3):
            ids = self._members()
            if self.pid not in ids or self.poll() is not None:
                raise RuntimeError("The test host exited during sampling")
            try:
                rows = [self._read(pid) for pid in ids]
            except OSError:
                if ids != self._members():
                    continue
                raise
            cpu = self._query(JOB_ACCOUNTING, _Accounting())
            if cpu.active != len(rows) or ids != self._members():
                continue
            if browser_pid is not None and not any(
                row["pid"] == browser_pid and row["role"] == "webview2" for row in rows
            ):
                raise RuntimeError("WebView2 browser does not belong to the test job")
            return dict(cpuSeconds=(cpu.user + cpu.kernel) / 10_000_000,
                        privateBytes=sum(row["privateBytes"] for row in rows),
                        handles=sum(row["handles"] for row in rows), processCount=len(rows),
                        processes=rows, sampleMs=(time.perf_counter() - start) * 1000)
        raise RuntimeError("The test process list changed during sampling")

    def poll(self):
        return self._process.poll() if self._process else self._returncode

    def _drain(self, deadline):
        while self._query(JOB_ACCOUNTING, _Accounting()).active:
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise TimeoutError("Test descendants did not exit")
            time.sleep(min(remaining, 0.02))

    def wait(self, timeout):
        try:
            if not math.isfinite(timeout) or timeout < 0:
                raise ValueError("A finite timeout is required")
            deadline = time.monotonic() + timeout
            try:
                code = self._process.wait(timeout=timeout)
            except subprocess.TimeoutExpired:
                raise TimeoutError("The test host did not exit") from None
            if code:
                raise RuntimeError(f"The test host exited with code {code}")
            self._drain(deadline)
            return code
        except BaseException:
            self._close()
            raise

    def _close(self):
        if self._job is None:
            return
        try:
            if self._process:
                if self._query(JOB_ACCOUNTING, _Accounting()).active:
                    _checked(self._api.TerminateJobObject(self._job, 1))
                elif self.poll() is None:
                    self._process.kill()
                self._process.wait(timeout=5)
                self._drain(time.monotonic() + 5)
        finally:
            self._api.CloseHandle(self._job)
            self._job = None
            if self._process:
                self._returncode = self._process.returncode
                self._process = None

    def __exit__(self, *exc):
        self._close()
