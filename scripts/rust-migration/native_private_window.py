"""Run an explicitly selected native test host on a separate Windows desktop."""

import ctypes as ct
from ctypes import wintypes as win
import hashlib
import os
import re
import subprocess
import uuid


def prepare(parser, test_host, sha256, prefix, *, proof_parent=None):
    exe = test_host.resolve(strict=True)
    if os.name != "nt" or not re.fullmatch(r"MuseBenchPilot-[a-f0-9]+\.exe", exe.name):
        parser.error("Use the standalone Windows test executable")
    with exe.open("rb") as binary:
        if hashlib.file_digest(binary, "sha256").hexdigest() != sha256.lower():
            parser.error("Test host SHA-256 mismatch")
    # Cargo 1.100+ puts test hosts under debug/build/<crate>/<hash>/out.
    # Keep disposable profiles outside build intermediates on both layouts.
    if proof_parent is not None:
        target = proof_parent.resolve(strict=True)
    elif (exe.parent.name == "out" and exe.parents[2].name == "musebench-desktop"
          and exe.parents[3].name == "build" and exe.parents[4].name == "debug"
          and re.fullmatch(r"[0-9a-f]{16}", exe.parents[1].name)):
        target = exe.parents[5]
    else:
        target = exe.parents[2]
    run = target / "private-window-proofs" / f"{prefix}-{uuid.uuid4().hex[:12]}" / "run"
    run.mkdir(parents=True)
    print(run, flush=True)
    for key in list(os.environ):
        if key.startswith(("GIT_", "MUSEBENCH_VISUAL_", "MB_TEST_")):
            del os.environ[key]
    return exe, run, target


class StartupInfo(ct.Structure):
    _fields_ = [
        ("cb", win.DWORD), ("reserved", win.LPWSTR), ("desktop", win.LPWSTR),
        ("title", win.LPWSTR), ("placement", win.DWORD * 7), ("flags", win.DWORD),
        ("show", win.WORD), ("length", win.WORD), ("data", ct.c_void_p),
        ("stdin", win.HANDLE), ("stdout", win.HANDLE), ("stderr", win.HANDLE),
    ]


class ProcessInfo(ct.Structure):
    _fields_ = [("process", win.HANDLE), ("thread", win.HANDLE),
                ("pid", win.DWORD), ("tid", win.DWORD)]


def capture(exe, run, tag, test):
    import _winapi
    import msvcrt

    ui = ct.WinDLL("user32", use_last_error=True)
    ui.CreateDesktopW.restype = win.HANDLE
    ui.CloseDesktop.argtypes = [win.HANDLE]
    kernel = ct.WinDLL("kernel32", use_last_error=True)
    desk = ui.CreateDesktopW(tag, None, None, 0, 0x10000000, None)
    if not desk:
        raise ct.WinError(ct.get_last_error())
    try:
        with (run / "test.log").open("xb") as log:
            handle = msvcrt.get_osfhandle(log.fileno())
            os.set_handle_inheritable(handle, True)
            si = StartupInfo(cb=ct.sizeof(StartupInfo), desktop=tag,
                             flags=subprocess.STARTF_USESTDHANDLES, stdout=handle, stderr=handle)
            pi = ProcessInfo()
            command = subprocess.list2cmdline([str(exe), "--ignored", "--test-threads=1",
                                              "--nocapture", test])
            if not kernel.CreateProcessW(str(exe), ct.create_unicode_buffer(command), None, None,
                                         True, subprocess.CREATE_NEW_CONSOLE, None, str(run),
                                         ct.byref(si), ct.byref(pi)):
                raise ct.WinError(ct.get_last_error())
            _winapi.CloseHandle(pi.thread)
            try:
                if _winapi.WaitForSingleObject(pi.process, 180000) != 0:
                    _winapi.TerminateProcess(pi.process, 1)
                    _winapi.WaitForSingleObject(pi.process, 5000)
                    raise TimeoutError("The private window test timed out")
                if _winapi.GetExitCodeProcess(pi.process) != 0:
                    raise RuntimeError(f"Private window test failed, see {run / 'test.log'}")
            finally:
                _winapi.CloseHandle(pi.process)
    finally:
        ui.CloseDesktop(desk)
