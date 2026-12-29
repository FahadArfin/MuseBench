"""Install the reviewed test overlay only in a disposable Windows checkout."""
import hashlib
import json
import os
from pathlib import Path
import shutil
import tempfile
import subprocess

ROOT = Path(__file__).resolve().parents[2]
FIXTURES = ROOT / "test/fixtures"


def overlay():
    source = FIXTURES / "legacy-reference"
    subprocess.run(["git", "-c", "core.autocrlf=false", "apply", "--whitespace=nowarn", str(source / "public-source.patch")],
                   cwd=ROOT, check=True)
    for directory in ("src", "scripts", "electron", "test"):
        for file in (source / directory).rglob("*.mjs"):
            dest = ROOT / file.relative_to(source)
            dest.parent.mkdir(exist_ok=True, parents=True)
            with dest.open("xb") as output:
                output.write(file.read_bytes())


def pilot():
    source = FIXTURES / "legacy-pilot"
    files = json.loads((source / "files.json").read_text("utf8"))
    target = ROOT / "rust/target/workflow-pilot-294bbeed"
    with tempfile.TemporaryDirectory(prefix="mb-pilot-") as folder:
        build_pilot(source, files, Path(folder))
        # rust-cache may restore a previous pilot alongside the Cargo outputs.
        # Never overlay fresh files on cached inputs or run the cached helper.
        if target.exists():
            with tempfile.TemporaryDirectory(dir=target.parent) as old:
                target.rename(Path(old) / "cached")
        shutil.copytree(folder, target)


def build_pilot(source, files, target):
    for name in files:
        dest = target / name
        dest.parent.mkdir(exist_ok=True, parents=True)
        dest.write_bytes((ROOT / name).read_bytes().replace(b"\r\n", b"\n"))
    # Use an isolated work tree so git apply does not filter paths under rust/target.
    subprocess.run(["git", "-c", "core.autocrlf=false", "apply", "--whitespace=nowarn", str(source / "pilot.patch")],
                   env={**os.environ, "GIT_CEILING_DIRECTORIES": str(target.parent)},
                   cwd=target, check=True)
    for name, digest in files.items():
        if hashlib.sha256((target / name).read_bytes()).hexdigest() != digest:
            raise ValueError(f"Unexpected pilot input {name}")
    helper = "native/bin/MuseBenchJob.exe"
    (target / helper).parent.mkdir(parents=True)
    shutil.copyfile(ROOT / helper, target / helper)


if __name__ == "__main__":
    if os.environ.get("RUNNER_ENVIRONMENT") != "github-hosted":
        raise SystemExit("Only run in disposable hosted checkouts")
    overlay()
    if os.environ.get("MUSEBENCH_REGRESSION_SUITE") == "integration":
        pilot()
