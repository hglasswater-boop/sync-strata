"""Experimental Windows worker lifetime adapter; no CUDA or expert IPC."""
import ctypes as C
from ctypes import wintypes as W
import math
import os
from pathlib import Path
import secrets
import shutil
import subprocess
import tempfile
import time


class _BasicLimit(C.Structure):
    _fields_ = [("PerProcessUserTimeLimit", C.c_longlong), ("PerJobUserTimeLimit", C.c_longlong),
                ("LimitFlags", W.DWORD), ("MinimumWorkingSetSize", C.c_size_t),
                ("MaximumWorkingSetSize", C.c_size_t), ("ActiveProcessLimit", W.DWORD),
                ("Affinity", C.c_size_t), ("PriorityClass", W.DWORD), ("SchedulingClass", W.DWORD)]


class _ExtendedLimit(C.Structure):
    _fields_ = [("BasicLimitInformation", _BasicLimit), ("IoInfo", C.c_ulonglong * 6),
                ("ProcessMemoryLimit", C.c_size_t), ("JobMemoryLimit", C.c_size_t),
                ("PeakProcessMemoryUsed", C.c_size_t), ("PeakJobMemoryUsed", C.c_size_t)]


class _Accounting(C.Structure):
    _fields_ = [("Times", C.c_longlong * 4), ("TotalPageFaultCount", W.DWORD),
                ("TotalProcesses", W.DWORD), ("ActiveProcesses", W.DWORD),
                ("TotalTerminatedProcesses", W.DWORD)]


class _Startup(C.Structure):
    _fields_ = [("cb", W.DWORD), ("lpReserved", W.LPWSTR), ("lpDesktop", W.LPWSTR),
                ("lpTitle", W.LPWSTR), ("dwX", W.DWORD), ("dwY", W.DWORD),
                ("dwXSize", W.DWORD), ("dwYSize", W.DWORD), ("dwXCountChars", W.DWORD),
                ("dwYCountChars", W.DWORD), ("dwFillAttribute", W.DWORD), ("dwFlags", W.DWORD),
                ("wShowWindow", W.WORD), ("cbReserved2", W.WORD), ("lpReserved2", C.c_void_p),
                ("hStdInput", W.HANDLE), ("hStdOutput", W.HANDLE), ("hStdError", W.HANDLE)]


class _ProcessInfo(C.Structure):
    _fields_ = [("hProcess", W.HANDLE), ("hThread", W.HANDLE),
                ("dwProcessId", W.DWORD), ("dwThreadId", W.DWORD)]


class _WindowsJob:
    def __init__(self):
        if os.name != "nt":
            raise OSError("Windows Job Object required")
        k = C.WinDLL("kernel32", use_last_error=True)
        self.job = self.process = None
        self.assigned = False
        signatures = {
            "CreateJobObjectW": (W.HANDLE, [C.c_void_p, W.LPCWSTR]),
            "SetInformationJobObject": (W.BOOL, [W.HANDLE, C.c_int, C.c_void_p, W.DWORD]),
            "QueryInformationJobObject": (W.BOOL, [W.HANDLE, C.c_int, C.c_void_p, W.DWORD, C.c_void_p]),
            "CreateProcessW": (W.BOOL, [W.LPCWSTR, W.LPWSTR, C.c_void_p, C.c_void_p, W.BOOL,
                                         W.DWORD, C.c_void_p, W.LPCWSTR, C.POINTER(_Startup), C.POINTER(_ProcessInfo)]),
            "AssignProcessToJobObject": (W.BOOL, [W.HANDLE, W.HANDLE]),
            "ResumeThread": (W.DWORD, [W.HANDLE]),
            "WaitForSingleObject": (W.DWORD, [W.HANDLE, W.DWORD]),
            "TerminateJobObject": (W.BOOL, [W.HANDLE, W.UINT]),
            "TerminateProcess": (W.BOOL, [W.HANDLE, W.UINT]),
            "CloseHandle": (W.BOOL, [W.HANDLE]),
        }
        for name, (result, args) in signatures.items():
            fn = getattr(k, name)
            fn.restype, fn.argtypes = result, args
        self.k = k

    @staticmethod
    def _check(ok):
        if not ok:
            raise C.WinError(C.get_last_error())

    def start(self, argv, env):
        self.job = self.k.CreateJobObjectW(None, None)
        self._check(self.job)
        limits = _ExtendedLimit()
        limits.BasicLimitInformation.LimitFlags = 0x2000  # KILL_ON_JOB_CLOSE
        self._check(self.k.SetInformationJobObject(self.job, 9, C.byref(limits), C.sizeof(limits)))
        startup = _Startup(cb=C.sizeof(_Startup))
        info = _ProcessInfo()
        command = C.create_unicode_buffer(subprocess.list2cmdline(argv))
        block = C.create_unicode_buffer("\0".join(f"{key}={value}" for key, value in sorted(env.items(), key=lambda x: x[0].upper())) + "\0")
        flags = 0x4 | 0x400 | 0x08000000  # SUSPENDED, UNICODE_ENVIRONMENT, NO_WINDOW
        self._check(self.k.CreateProcessW(argv[0], command, None, None, False, flags,
                                         block, None, C.byref(startup), C.byref(info)))
        self.process = info.hProcess
        try:
            self._check(self.k.AssignProcessToJobObject(self.job, self.process))
            self.assigned = True
            self._check(self.k.ResumeThread(info.hThread) != 0xffffffff)
        except Exception:
            self.terminate()
            raise
        finally:
            self.k.CloseHandle(info.hThread)

    def status(self):
        root = False
        if self.process:
            result = self.k.WaitForSingleObject(self.process, 0)
            if result not in (0, 258):
                self._check(False)
            root = result == 258
        if not self.assigned:
            return root, root
        info = _Accounting()
        self._check(self.k.QueryInformationJobObject(self.job, 1, C.byref(info), C.sizeof(info), None))
        return root, info.ActiveProcesses > 0

    def terminate(self):
        if self.assigned:
            self._check(self.k.TerminateJobObject(self.job, 1))
        elif self.process and self.status()[0]:
            self._check(self.k.TerminateProcess(self.process, 1))

    def close(self):
        for name in ("process", "job"):
            handle = getattr(self, name)
            if handle:
                self._check(self.k.CloseHandle(handle))
                setattr(self, name, None)


class JobWorker:
    def __init__(self, argv, *, start_timeout=30, stop_timeout=2, kill_timeout=5, backend_factory=_WindowsJob):
        if not argv or not all(isinstance(arg, str) and "\0" not in arg for arg in argv) or not os.path.isabs(argv[0]):
            raise ValueError("absolute executable path required")
        if not all(type(t) in (int, float) and math.isfinite(t) and t > 0 for t in (start_timeout, stop_timeout, kill_timeout)):
            raise ValueError("positive finite timeouts required")
        self.argv = tuple(argv)
        self.start_timeout, self.stop_timeout, self.kill_timeout = start_timeout, stop_timeout, kill_timeout
        self.backend_factory = backend_factory
        self._job = self._directory = None

    @staticmethod
    def _wait(timeout, predicate):
        deadline = time.monotonic() + timeout
        while True:
            if predicate():
                return True
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                return False
            time.sleep(min(0.01, remaining))

    def start(self, env):
        if self._job is not None:
            raise RuntimeError("worker already started")
        self._job = self.backend_factory()
        self._directory = Path(tempfile.mkdtemp(prefix="strata-helper-"))
        nonce = secrets.token_hex(16)
        ready, stop = self._directory / "ready", self._directory / "stop"
        self._job.start(self.argv, dict(env, STRATA_HELPER_READY=str(ready),
                                       STRATA_HELPER_STOP=str(stop), STRATA_HELPER_NONCE=nonce))

        def is_ready():
            if self.exited() is not False:
                return False
            try:
                with ready.open("rb") as stream:
                    return stream.read(33) == nonce.encode("ascii")
            except OSError:
                return False

        return self._wait(self.start_timeout, is_ready)

    def exited(self):
        if self._job is None:
            return True
        root, active = self._job.status()
        if root and active:
            return False
        if root or active:
            return None
        self._job.close()
        self._job = None
        if self._directory is not None:
            shutil.rmtree(self._directory, ignore_errors=True)
            self._directory = None
        return True

    def stop(self):
        def done():
            try:
                return self.exited() is True
            except OSError:
                return False

        if done():
            return
        if self._directory is not None:
            try:
                (self._directory / "stop").touch()
            except OSError:
                pass
        if self._wait(self.stop_timeout, done):
            return
        self._job.terminate()
        if not self._wait(self.kill_timeout, done):
            raise TimeoutError("worker tree exit not confirmed")
