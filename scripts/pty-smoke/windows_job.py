"""Own only the disposable test host and its descendants."""

import ctypes as c
from ctypes import wintypes as w
import subprocess
import time

JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE = 0x2000
JOB_OBJECT_EXTENDED_LIMIT_INFORMATION = 9
JOB_OBJECT_BASIC_ACCOUNTING_INFORMATION = 1
PROCESS_SET_QUOTA = 0x100
PROCESS_TERMINATE = 1


class BasicLimits(c.Structure):
    _fields_ = [
        ("time", c.c_longlong * 2), ("flags", w.DWORD),
        ("minimum", c.c_size_t), ("maximum", c.c_size_t),
        ("active", w.DWORD), ("affinity", c.c_size_t),
        ("priority", w.DWORD), ("scheduling", w.DWORD),
    ]


class ExtendedLimits(c.Structure):
    _fields_ = [
        ("basic", BasicLimits), ("io", c.c_ulonglong * 6),
        ("memory", c.c_size_t * 4),
    ]


class Accounting(c.Structure):
    _fields_ = [
        ("time", c.c_longlong * 4), ("faults", w.DWORD), ("total", w.DWORD),
        ("active", w.DWORD), ("terminated", w.DWORD),
    ]


def _kernel():
    api = c.WinDLL("kernel32", use_last_error=True)
    api.CreateJobObjectW.argtypes = [c.c_void_p, w.LPCWSTR]
    api.CreateJobObjectW.restype = w.HANDLE
    api.SetInformationJobObject.argtypes = [w.HANDLE, c.c_int, c.c_void_p, w.DWORD]
    api.QueryInformationJobObject.argtypes = [w.HANDLE, c.c_int, c.c_void_p, w.DWORD, c.c_void_p]
    api.OpenProcess.argtypes = [w.DWORD, w.BOOL, w.DWORD]
    api.OpenProcess.restype = w.HANDLE
    api.AssignProcessToJobObject.argtypes = [w.HANDLE, w.HANDLE]
    api.TerminateJobObject.argtypes = [w.HANDLE, w.UINT]
    api.CloseHandle.argtypes = [w.HANDLE]
    return api


def _checked(value):
    if not value:
        raise c.WinError(c.get_last_error())
    return value


def _empty(api, job, timeout):
    end = time.monotonic() + timeout
    info = Accounting()
    while True:
        _checked(api.QueryInformationJobObject(
            job, JOB_OBJECT_BASIC_ACCOUNTING_INFORMATION, c.byref(info), c.sizeof(info), None,
        ))
        if not info.active:
            return True
        if time.monotonic() >= end:
            return False
        time.sleep(0.05)


def run_host(command, root, env, timeout):
    api = _kernel()
    job = _checked(api.CreateJobObjectW(None, None))
    process = None
    try:
        limits = ExtendedLimits()
        limits.basic.flags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        _checked(api.SetInformationJobObject(
            job, JOB_OBJECT_EXTENDED_LIMIT_INFORMATION, c.byref(limits), c.sizeof(limits),
        ))
        process = subprocess.Popen(
            command, cwd=root, env=env, stdin=subprocess.PIPE, stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL, creationflags=subprocess.CREATE_NO_WINDOW,
        )
        handle = _checked(api.OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, False, process.pid))
        try:
            _checked(api.AssignProcessToJobObject(job, handle))
        finally:
            api.CloseHandle(handle)
        process.communicate(b"G", timeout=timeout)
        if process.returncode:
            raise RuntimeError("The test host failed or refused its profile.")
        if not _empty(api, job, 10):
            raise RuntimeError("Processes were still running after the smoke window closed.")
    finally:
        try:
            if process is not None:
                if process.stdin and not process.stdin.closed:
                    process.stdin.close()
                if process.poll() is None:
                    process.kill()
                    process.wait(timeout=5)
                if not _empty(api, job, 0):
                    _checked(api.TerminateJobObject(job, 1))
                    if not _empty(api, job, 5):
                        raise RuntimeError("The smoke job did not stop.")
        finally:
            api.CloseHandle(job)
