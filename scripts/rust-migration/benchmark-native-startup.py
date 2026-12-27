"""Compare packaged Windows standalone builds on private desktops.

python scripts/rust-migration/benchmark-native-startup.py BASE_DIR CANDIDATE_DIR

Emit JSON lines. Each package gets one excluded warmup and a fresh profile
per launch. Startup ends at detection of the first visible main-sized window,
which may precede first paint. Idle memory covers the main process only and
is sampled after a fixed settling interval. Private bytes are committed memory.
"""

import argparse
import ctypes as ct
import hashlib
import json
import math
from pathlib import Path
import statistics
import subprocess
import tempfile
import time
import uuid
import _winapi

from native_private_window import ProcessInfo, StartupInfo, win


class ProcessMemoryCountersEx(ct.Structure):
    _fields_ = [
        ("cb", win.DWORD), ("page_faults", win.DWORD),
        ("peak_working_set", ct.c_size_t), ("working_set", ct.c_size_t),
        ("pool_quotas", ct.c_size_t * 4),
        ("pagefile", ct.c_size_t), ("peak_pagefile", ct.c_size_t),
        ("private_usage", ct.c_size_t),
    ]


ui = ct.WinDLL("user32", use_last_error=True)
kernel = ct.WinDLL("kernel32", use_last_error=True)
ui.CreateDesktopW.restype = win.HANDLE
ui.CloseDesktop.argtypes = [win.HANDLE]
kernel.K32GetProcessMemoryInfo.argtypes = [
    win.HANDLE, ct.POINTER(ProcessMemoryCountersEx), win.DWORD,
]


def measure(process, desktop, start, idle_seconds):
    windows = []

    @ct.WINFUNCTYPE(win.BOOL, win.HWND, win.LPARAM)
    def visit(handle, _):
        window = win.HWND(handle)
        pid = win.DWORD()
        ui.GetWindowThreadProcessId(window, ct.byref(pid))
        rect = win.RECT()
        if (pid.value == process.pid and ui.IsWindowVisible(window)
                and ui.GetWindowRect(window, ct.byref(rect))
                and rect.right - rect.left > 600 and rect.bottom - rect.top > 400):
            windows.append(window)
        return True

    while not windows:
        if _winapi.WaitForSingleObject(process.process, 0) == 0:
            raise RuntimeError(f"Early exit {_winapi.GetExitCodeProcess(process.process)}")
        if time.perf_counter() - start > 20:
            raise TimeoutError("No main window within 20 seconds")
        ui.EnumDesktopWindows(win.HANDLE(desktop), visit, 0)
        if not windows:
            time.sleep(0.001)
    startup_ms = (time.perf_counter() - start) * 1000
    if _winapi.WaitForSingleObject(process.process, round(idle_seconds * 1000)) == 0:
        raise RuntimeError("Process exited before memory sample")
    memory = ProcessMemoryCountersEx(cb=ct.sizeof(ProcessMemoryCountersEx))
    if not kernel.K32GetProcessMemoryInfo(process.process, ct.byref(memory), memory.cb):
        raise ct.WinError(ct.get_last_error())
    if not ui.PostMessageW(windows[0], 0x0010, 0, 0):  # WM_CLOSE
        raise ct.WinError(ct.get_last_error())
    if _winapi.WaitForSingleObject(process.process, 12000) != 0:
        raise TimeoutError("Benchmark window failed to close")
    if _winapi.GetExitCodeProcess(process.process) != 0:
        raise RuntimeError("Benchmark process returned a nonzero exit code")
    return {
        "visible_ms": round(startup_ms, 2),
        "working_set_mib": round(memory.working_set / 2**20, 2),
        "private_mib": round(memory.private_usage / 2**20, 2),
    }


def launch(exe, idle_seconds, returning=False):
    # Ordinary profiles reject system-managed directories such as %TEMP%.
    base = Path(__file__).resolve().parents[2] / "rust" / "target"
    base.mkdir(parents=True, exist_ok=True)
    temp = tempfile.TemporaryDirectory(prefix="mbbench-", dir=base)
    try:
        profile = Path(temp.name) / "profile"
        if returning:
            launch_once(exe, idle_seconds, profile, "--new-native-data-dir")
        mode = "--existing-native-data-dir" if returning else "--new-native-data-dir"
        return launch_once(exe, idle_seconds, profile, mode)
    finally:
        # WebView2 can briefly hold the profile lock after the UI process exits.
        for attempt in range(41):
            try:
                temp.cleanup()
                break
            except PermissionError:
                if attempt == 40:
                    raise
                time.sleep(0.25)


def launch_once(exe, idle_seconds, profile, mode):
    tag = "MuseBenchBench" + uuid.uuid4().hex
    command = ct.create_unicode_buffer(subprocess.list2cmdline([
        str(exe), "--ordinary-code", mode, str(profile),
    ]))
    startup = StartupInfo(cb=ct.sizeof(StartupInfo), desktop=tag)
    process = ProcessInfo()
    desktop = ui.CreateDesktopW(tag, None, None, 0, 0x10000000, None)
    if not desktop:
        raise ct.WinError(ct.get_last_error())
    try:
        start = time.perf_counter()
        if not kernel.CreateProcessW(str(exe), command, None, None, False,
                                     subprocess.CREATE_NO_WINDOW, None, str(exe.parent),
                                     ct.byref(startup), ct.byref(process)):
            raise ct.WinError(ct.get_last_error())
        _winapi.CloseHandle(process.thread)
        try:
            return measure(process, desktop, start, idle_seconds)
        finally:
            if _winapi.WaitForSingleObject(process.process, 0) != 0:
                _winapi.TerminateProcess(process.process, 1)
                _winapi.WaitForSingleObject(process.process, 5000)
            _winapi.CloseHandle(process.process)
    finally:
        ui.CloseDesktop(desktop)


def emit(**fields):
    print(json.dumps(fields), flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("packages", type=Path, nargs="+")
    parser.add_argument("--runs", type=int, default=5, help="Measured runs per build (default 5)")
    parser.add_argument("--idle-seconds", type=float, default=3, help="Wait after window appears (default 3)")
    parser.add_argument("--returning", action="store_true",
                        help="Initialize and close each disposable profile before timing its reopen")
    args = parser.parse_args()
    if args.runs < 1 or not math.isfinite(args.idle_seconds) or not 0 < args.idle_seconds <= 3600:
        parser.error("Use positive runs and an idle interval of up to 3600 seconds")
    samples = {}
    for package in args.packages:
        folder = package.resolve(strict=True)
        exe = folder / "MuseBenchPilot.exe"
        manifest = json.loads((folder / "manifest.json").read_bytes())
        if exe in samples or exe.is_symlink() or manifest["executableFlavor"] != "standalone-workspace":
            parser.error(f"Expected a distinct standalone package at {folder}")
        with exe.open("rb") as binary:
            digest = hashlib.file_digest(binary, "sha256").hexdigest()
        if not any(f["path"] == exe.name and f["sha256"] == digest for f in manifest["files"]):
            parser.error(f"Manifest executable hash mismatch at {folder}")
        emit(package=str(folder), commit=manifest["sourceCommit"], sha256=digest,
             runs=args.runs, idle_seconds=args.idle_seconds, returning=args.returning)
        samples[exe] = []
    for index in range(args.runs + 1):
        for exe in reversed(samples) if index % 2 else samples:
            sample = launch(exe, args.idle_seconds, args.returning)
            emit(package=str(exe.parent), run=index, warmup=index == 0, **sample)
            if index:
                samples[exe].append(sample)
    for exe, rows in samples.items():
        emit(package=str(exe.parent), median={
            key: statistics.median(row[key] for row in rows) for key in rows[0]
        })


if __name__ == "__main__":
    main()
