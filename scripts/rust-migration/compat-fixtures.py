"""Stage optional legacy test inputs in this worktree. Requires Python 3.12+.

From the repository root, with the pinned commit available locally:

    python scripts/rust-migration/compat-fixtures.py stage
    python scripts/rust-migration/compat-fixtures.py dependencies
    # After staging the pinned Windows Job helper, for the pilot workflow test:
    python scripts/rust-migration/compat-fixtures.py workflow
    # Run compatibility tests. Do not commit the staged sources.
    python scripts/rust-migration/compat-fixtures.py cleanup

Dependencies needs Node/npm and may download packages. It runs npm ci against
archived manifests in a temporary directory, never against this checkout.
Each operation has a separate local receipt outside Git. Run cleanup even after
a failed stage. Changed files are left for manual review. Use a quiet worktree
and do not run these operations concurrently with tests or other writers.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import stat
import subprocess
import tempfile


ROOT = Path(__file__).resolve().parents[2]
PIN = "de210cc7440fc05b7d69a8f24d47b573887c1320"
# The last pilot controller before ordinary-only workflow admission was introduced.
WORKFLOW_PIN = "294bbeed0d2fcfae699ac962c6bd9cbc803b775f"
WORKFLOW_DIR = "rust/target/workflow-pilot-" + WORKFLOW_PIN[:8]
SOURCES = ("src", "electron", "test/helpers", "reference/patchlight",
           "scripts/native-release/updater.mjs", "scripts/release-assets.mjs", "scripts/offline-muse-sandbox",
           "scripts/rust-migration-fixtures.mjs", "scripts/rust-work-media-runtime-probe.mjs",
           "scripts/build-windows-job.mjs", "scripts/fixtures/personal-native-chat.html",
           "scripts/fixtures/personal-native-collections.html",
           "scripts/fixtures/personal-runtime-meta.html")
MANIFESTS = ("package.json", "package-lock.json")
STATE = Path.home() / ".musebench-compat-fixtures" / hashlib.sha256(
    os.fsencode(os.path.normcase(ROOT))).hexdigest()


def git(*args, data=b""):
    env = {k: v for k, v in os.environ.items() if not k.upper().startswith("GIT_")}
    env.update(GIT_NO_REPLACE_OBJECTS="1", GIT_NO_LAZY_FETCH="1",
               GIT_ALLOW_PROTOCOL="", GIT_OPTIONAL_LOCKS="0")
    return subprocess.run(["git", *args], cwd=ROOT, env=env, input=data,
                          stdout=subprocess.PIPE, check=True).stdout


def archived(paths, revision=None):
    entries = {}
    for record in git("ls-tree", "-rz", revision or PIN, "--", *paths).split(b"\0"):
        if not record:
            continue
        meta, name = record.split(b"\t", 1)
        mode, kind, oid = meta.split()
        if mode not in (b"100644", b"100755") or kind != b"blob":
            raise ValueError(f"Expected regular file: {name!r}")
        entries[name.decode()] = oid
    for prefix in paths:
        if not any(name == prefix or name.startswith(prefix + "/") for name in entries):
            raise ValueError(f"Missing pinned input: {prefix}")
    batch = git("cat-file", "--batch", data=b"\n".join(entries.values()) + b"\n")
    offset = 0
    for name, oid in entries.items():
        end = batch.index(b"\n", offset)
        actual, kind, length = batch[offset:end].split()
        offset = end + 1
        end = offset + int(length)
        if actual != oid or kind != b"blob" or batch[end:end+1] != b"\n":
            raise ValueError(f"Invalid Git response for {name}")
        yield name, batch[offset:end]
        offset = end + 1


class UnsafePath(ValueError):
    pass


def inspect(path):
    try:
        info = path.lstat()
    except FileNotFoundError:
        return None
    if stat.S_ISLNK(info.st_mode) or getattr(info, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT:
        raise UnsafePath(f"Refusing link or junction: {path}")
    if not stat.S_ISDIR(info.st_mode) and not stat.S_ISREG(info.st_mode):
        raise UnsafePath(f"Unexpected file type: {path}")
    return info


def dependencies():
    npm = shutil.which("npm.cmd" if os.name == "nt" else "npm")
    if not npm:
        raise ValueError("npm is required for dependencies")
    with tempfile.TemporaryDirectory(prefix="musebench-fixtures-") as folder:
        temp = Path(folder)
        for name, data in archived(MANIFESTS):
            (temp / name).write_bytes(data)
        subprocess.run([npm, "ci", "--ignore-scripts", "--no-bin-links",
                        "--no-audit", "--no-fund", "--include=dev"],
                       cwd=temp, check=True)
        modules = temp / "node_modules"
        if not inspect(modules) or not modules.is_dir():
            raise ValueError("npm did not create node_modules")
        for parent, dirs, files in modules.walk(on_error=raise_error):
            for name in dirs + files:
                path = parent / name
                if stat.S_ISREG(inspect(path).st_mode):
                    yield path.relative_to(temp).as_posix(), path.read_bytes()


def raise_error(error):
    raise error


def workflow():
    helper = ROOT / "native/bin/MuseBenchJob.exe"
    inspect(helper)
    data = helper.read_bytes()
    if hashlib.sha256(data).hexdigest() != "6adde6e087bbfd9d7feaccb3f50d27d2ec5788b0134a24907a66ad190142393d":
        raise ValueError("Unexpected pilot helper digest")
    yield WORKFLOW_DIR + "/native/bin/MuseBenchJob.exe", data
    for name, data in archived(("src", "electron", "scripts", "reference/patchlight"), WORKFLOW_PIN):
        if name.endswith((".mjs", ".cjs", ".js", ".json", ".html")):
            yield WORKFLOW_DIR + "/" + name, data


def destination(name, action, receipt=None):
    prefixes = SOURCES if action == "stage" else ("node_modules",)
    if action == "workflow":
        prefixes = (WORKFLOW_DIR,)
    parts = name.split("/")
    if (not any(name == p or name.startswith(p + "/") or p.startswith(name + "/")
                for p in prefixes)
            or "\\" in name or ":" in name
            or any(part in ("", ".", "..") or part.lower() == ".git"
                   or part.endswith((" ", ".")) for part in parts)):
        raise ValueError(f"Invalid fixture path: {name!r}")
    parent = ROOT
    for part in parts[:-1]:
        parent /= part
        info = inspect(parent)
        if info is None and receipt is not None:
            parent.mkdir()
            record(receipt, parent, None)
        elif info is not None and not stat.S_ISDIR(info.st_mode):
            raise UnsafePath(f"Expected directory: {parent}")
    return parent / parts[-1]


def record(receipt, path, data):
    info = inspect(path)
    fingerprint = None if data is None else [
        info.st_mode, info.st_mtime_ns, hashlib.sha256(data).hexdigest()]
    receipt.write(json.dumps([path.relative_to(ROOT).as_posix(), info.st_dev,
                              info.st_ino, fingerprint]) + "\n")
    receipt.flush()


def stage(action, journal):
    created = matched = different = 0
    inputs = {"stage": lambda: archived(SOURCES), "workflow": workflow,
              "dependencies": dependencies}[action]()
    with journal.open("x", encoding="utf-8") as receipt:
        for name, data in inputs:
            path = destination(name, action, receipt)
            if inspect(path):
                if path.read_bytes() == data:
                    matched += 1
                elif action == "workflow":
                    raise ValueError(f"Conflicting workflow fixture: {name}")
                else:
                    different += 1
                    if different <= 10:
                        print(f"Preserved differing file: {name}")
                continue
            with path.open("xb") as output:
                output.write(data)
            record(receipt, path, data)
            created += 1
    print(f"{action}: {created} added, {matched} identical, {different} differing files preserved")


def cleanup(action, journal):
    removed = retained = 0
    for row in reversed(journal.read_text(encoding="utf-8").splitlines()):
        name, device, inode, fingerprint = json.loads(row)
        try:
            path = destination(name, action)
            info = inspect(path)
        except UnsafePath as error:
            print(error)
            retained += 1
            continue
        if info is None:
            continue
        if (device, inode) == (info.st_dev, info.st_ino):
            if fingerprint is None and stat.S_ISDIR(info.st_mode):
                if not any(path.iterdir()):
                    path.rmdir()
                continue
            if (stat.S_ISREG(info.st_mode) and info.st_nlink == 1 and fingerprint
                    and fingerprint[:2] == [info.st_mode, info.st_mtime_ns]
                    and fingerprint[2] == hashlib.sha256(path.read_bytes()).hexdigest()):
                path.unlink()
                removed += 1
                continue
        retained += 1
        print(f"Preserved changed fixture: {name}")
    journal.unlink()
    print(f"{action}: {removed} files removed, {retained} changed entries retained")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("action", choices=["stage", "dependencies", "workflow", "cleanup", "public"])
    action = parser.parse_args().action
    if action == "public":
        if os.environ.get("RUNNER_ENVIRONMENT") != "github-hosted":
            raise ValueError("Public fixtures require a disposable hosted runner")
        global PIN, SOURCES
        PIN = "ec5dd1a6284b9e8ed2ce01437685eb49c8ecef62"
        SOURCES = ("src", "electron", "reference/patchlight", "scripts/release-assets.mjs",
                   "scripts/build-windows-job.mjs", "scripts/fixtures/personal-native-chat.html",
                   "scripts/fixtures/personal-native-collections.html")
    for folder in (STATE.parent, STATE):
        if not inspect(folder):
            folder.mkdir()
    for kind in ("stage", "dependencies", "workflow"):
        journal = STATE / (kind + ".jsonl")
        if action == "cleanup":
            if inspect(journal):
                cleanup(kind, journal)
        elif action == kind or (action == "public" and kind in ("stage", "dependencies")):
            if inspect(journal):
                raise ValueError(f"Run cleanup first. Existing receipt: {journal}")
            stage(kind, journal)


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        raise SystemExit(f"Fixture operation stopped: {error}") from error
