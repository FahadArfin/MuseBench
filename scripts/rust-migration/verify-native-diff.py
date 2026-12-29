"""Exercise the Windows standalone review window using two real, local revisions.

Pass the path and SHA-256 of the standalone MuseBenchPilot test host built with
cargo test --locked -p musebench-desktop --features standalone --bin MuseBenchPilot --no-run.
The output is a new subdirectory of the Cargo target. No account or API key is needed.
"""

import argparse
from native_private_window import capture, prepare
import hashlib
import io
import json
import sqlite3
import os
from pathlib import Path
import re
import subprocess
import uuid
import zipfile


PROJECT = "rust/crates/musebench-desktop/src"
BASE = "43fa694ba9a128f9adea89ea7f60b11861bd63ff"
UPDATE = "37216e9e31badfb13ab086819d7d9fc8f6c59cff"
REPO = Path(__file__).resolve().parents[2]


def git(*args):
    return subprocess.check_output(["git", *args], cwd=REPO)


def stage_sources(run):
    """Export only regular source files. Never switch or write to the checkout."""
    stats = git("diff", "--no-ext-diff", "--numstat", BASE, UPDATE, "--", PROJECT)
    rows = [line.split("\t") for line in stats.decode().splitlines()]
    changes = [name.removeprefix(PROJECT + "/") for _, _, name in rows]
    if len(changes) != 5 or not all(re.fullmatch(r"ordinary_\w+\.rs", n) for n in changes):
        raise ValueError("Unexpected reference revisions")
    for folder, commit, paths, count in [
        ("base", BASE, ["ordinary_*.rs"], 725),
        ("update", UPDATE, changes, 5),
    ]:
        dest = run / folder
        dest.mkdir()
        data = git("-c", "core.autocrlf=true", "archive", "--format=zip",
                   f"{commit}:{PROJECT}", "--", *paths)
        with zipfile.ZipFile(io.BytesIO(data)) as archive:
            for member in archive.infolist():
                if re.fullmatch(r"ordinary_[a-z0-9_]+\.rs", member.filename):
                    (dest / member.filename).write_bytes(archive.read(member))
        if len(list(dest.iterdir())) != count:
            raise ValueError(f"Unexpected {folder} source count")
    return sorted((a, d, f"src/{n}") for (a, d, _), n in zip(rows, changes))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("test_host", type=Path)
    parser.add_argument("sha256")
    variants = parser.add_mutually_exclusive_group()
    variants.add_argument("--mixed", action="store_true",
                          help="Also test additions, a deletion, a binary change and pagination")
    variants.add_argument("--uncertain", action="store_true",
                          help="Verify local changes survive unverified Git ignore rules")
    args = parser.parse_args()
    exe, run, target = prepare(parser, args.test_host, args.sha256, "diff")
    expected = stage_sources(run)
    if args.mixed:
        expected += [("2", "0", f"src/zz_added_{i:02}.txt") for i in range(11)]
        expected += [("0", "2", "src/zz_removed.txt"), ("-", "-", "src/zz_logo.bin")]
    tag = "MuseBenchProbe" + uuid.uuid4().hex
    variant = "mixed" if args.mixed else "uncertain" if args.uncertain else "1"
    os.environ.update(MUSEBENCH_PROBE_DESKTOP=tag, MUSEBENCH_VISUAL_DIFF=variant,
                      CARGO_TARGET_DIR=str(target), RUST_MIN_STACK="67108864")
    capture(exe, run, tag, "private_workspace_visuals")
    rows = (run / "git-numstat.tsv").read_text().splitlines()
    if sorted(expected) != sorted(tuple(row.split("\t")) for row in rows):
        raise RuntimeError("The replay does not match the original Git revisions")
    stages = ["summary", "review", "before", "after", "tools"]
    if args.uncertain:
        store = run / "visual-profile" / "source-data"
        connection = sqlite3.connect((store / "musebench.sqlite").as_uri() + "?mode=ro", uri=True)
        try:
            task = json.loads((run / "capture.json").read_text(encoding="utf-8"))
            (record,) = connection.execute(
                "SELECT json FROM run_changes WHERE task_id=? AND run_id=?",
                (task["task"], task["run"])).fetchone()
        finally:
            connection.close()
        digest = hashlib.sha256(b"not-in-saved-report").hexdigest()
        if (json.loads(record).get("nativeSkippedUntracked") is not True
                or any(s in record for s in ["zz_opaque.txt", "not-in-saved-report", digest])
                or (store / "source-objects" / digest).exists()):
            raise RuntimeError("Unsafe or incomplete scoped capture")
    else:
        stages += ["reviewed", "next", "progress", "files", "remaining", "filtered", "filtered-reopen",
                   "stale", "narrow", "untracked", "restored"]
    if args.mixed:
        stages.append("last")
    for stage in stages:
        if (run / f"diff-{stage}.jpg").stat().st_size < 10000:
            raise RuntimeError(f"Incomplete native capture for {stage}")
    print(f"Native review matched all {len(expected)} Git changes.")


if __name__ == "__main__":
    main()
