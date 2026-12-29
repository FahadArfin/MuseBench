"""Rehearse the native demo on disposable desktops, without a live account.

Run with a standalone debug test executable and its expected SHA-256.
Each case reuses that binary, creates a separate profile and prints the path
to its evidence. No provider requests, microphone recording or paid voice.
"""
import argparse
import os
from pathlib import Path
import subprocess
import sys
import uuid

from native_private_window import capture, prepare

HERE = Path(__file__).resolve().parent
CHAT = ("welcome", "project", "quick", "background", "keyboard", "finish-away",
        "cancel", "escape", "reload", "auth")
CASES = CHAT + ("diff", "room", "shell")


def run_case(args, parser, case):
    if case in ("room", "shell"):
        exe, run, target = prepare(parser, args.host, args.sha256, case)
        tag = "MuseBenchProbe" + uuid.uuid4().hex
        os.environ.update(MUSEBENCH_PROBE_DESKTOP=tag, CARGO_TARGET_DIR=str(target),
                          RUST_MIN_STACK="67108864")
        if case == "room":
            os.environ["MUSEBENCH_VISUAL_ROOM"] = "1"
        capture(exe, run, tag, "private_workspace_visuals")
        return
    script = "verify-native-diff.py" if case == "diff" else "verify-native-chat.py"
    flags = [] if case == "diff" else ["--" + case]
    subprocess.run([sys.executable, "-B", HERE / script, args.host, args.sha256, *flags],
                   check=True, timeout=240)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("host", type=Path)
    parser.add_argument("sha256")
    parser.add_argument("--case", choices=CASES, action="append")
    args = parser.parse_args()
    failures = []
    selected = args.case or CASES
    for case in selected:
        print(f"Rehearsing {case}", flush=True)
        try:
            run_case(args, parser, case)
        except (RuntimeError, OSError, subprocess.SubprocessError) as error:
            print(f"FAILED {case} {error}", flush=True)
            failures.append(case)
    print(f"Passed {len(selected)-len(failures)}/{len(selected)}")
    if failures:
        raise SystemExit("Check " + ", ".join(failures))


if __name__ == "__main__":
    main()
