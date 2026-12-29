"""Prepare isolated helper fixtures for Windows artifact and launch guard tests.

Run from this repository with Python 3.12+ and the Roslyn compiler used for
the pinned test build. Dot-source the printed PowerShell file afterwards.
Pass --measurement-helper PATH to additionally snapshot the archived Node
graph using that graph's original helper and locked npm dependencies.
This cannot supply the original production build or authorize a release.
"""
import argparse
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import tarfile
import tempfile


ROOT = Path(__file__).resolve().parents[2]
SOURCE = "3d1ea23e2a185866520df627f8de0cf4f510438a"
GRAPH = "de210cc7440fc05b7d69a8f24d47b573887c1320"
SOURCE_SHA = "c19f6bf8d79477ca1c6f01c87a21fb10636e466587277b7df88b90ad83377f11"
HELPER_SHA = "3d7cebaf9dacbccf287f069adef5858e8db13b795070d105ad14cb8a274cc803"
GRAPH_HELPER_SHA = "6adde6e087bbfd9d7feaccb3f50d27d2ec5788b0134a24907a66ad190142393d"


def verify(path, expected):
    if hashlib.sha256(path.read_bytes()).hexdigest() != expected:
        raise ValueError(f"Unexpected fixture hash for {path}")


def git(*args):
    return subprocess.check_output(["git", "--no-replace-objects", *args], cwd=ROOT)


def build_helper(folder, compiler, source_bytes=None):
    native = folder / "native"
    out = native / "bin"
    out.mkdir(parents=True)
    source = native / "windows-job.cs"
    if source_bytes is None:
        source_bytes = git("show", SOURCE + ":native/windows-job.cs")
    source.write_bytes(source_bytes)
    verify(source, SOURCE_SHA)
    exe = out / "MuseBenchJob.exe"
    subprocess.run([compiler, "/nologo", "/target:exe", "/platform:anycpu",
                    "/optimize+", "/deterministic+", "/r:System.Web.Extensions.dll",
                    "/out:bin/MuseBenchJob.exe", source.name], cwd=native, check=True)
    verify(exe, HELPER_SHA)
    receipt = {
        "schemaVersion": 1, "platform": "anycpu", "source": "native/windows-job.cs",
        "sourceSha256": SOURCE_SHA, "exeSha256": HELPER_SHA,
        "compiler": {"path": str(compiler), "sha256": hashlib.sha256(compiler.read_bytes()).hexdigest()},
        "builtAt": datetime.now(timezone.utc).isoformat(),
    }
    (out / "MuseBenchJob.build.json").write_text(json.dumps(receipt), encoding="utf8")


def snapshot(folder, helper):
    archive = folder / "archive.tar"
    git("archive", "-o", str(archive), GRAPH, "--", "src", "electron", "scripts",
        "package.json", "package-lock.json", "licenses", "templates", "reference/patchlight")
    with tarfile.open(archive) as entries:
        for entry in entries:
            if entry.isfile():
                entries.extract(entry, folder, filter="data")
            elif not entry.isdir():
                raise ValueError(f"Unexpected archived file type for {entry.name}")
    archive.unlink()
    (folder / "native/bin").mkdir(parents=True)
    binary = folder / "native/bin/MuseBenchJob.exe"
    shutil.copyfile(helper, binary)
    verify(binary, GRAPH_HELPER_SHA)
    (folder / "artifacts/rust-migration-continuation").mkdir(parents=True)
    subprocess.run(["npm.cmd", "ci", "--ignore-scripts", "--no-bin-links",
                    "--no-audit", "--no-fund"], cwd=folder, check=True)
    script = """
        import {prepareMeasurementSourceFixture as prepare,
                verifyMeasurementSourceFixture as verify}
            from './scripts/prepare-measurement-source-fixture.mjs';
        await verify(await prepare());
    """
    subprocess.run(["node", "--input-type=module", "-e", script], cwd=folder, check=True)
    receipt, = folder.glob("artifacts/rust-migration-continuation/measurement-source-*/source-fixture.json")
    return receipt


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--compiler", type=Path, default=Path(
        "C:/Program Files/Microsoft Visual Studio/18/Community/MSBuild/Current/Bin/Roslyn/csc.exe"))
    parser.add_argument("--measurement-helper", type=Path)
    args = parser.parse_args()
    target = ROOT / "rust/target"
    target.mkdir(exist_ok=True)
    folder = Path(tempfile.mkdtemp(prefix="artifact-probes-", dir=target))
    build_helper(folder, args.compiler.resolve(strict=True))
    lines = [
        "$env:MUSEBENCH_REBUILT_HELPER_FIXTURE=$PSScriptRoot",
        '$env:MUSEBENCH_LG_HELPER=Join-Path $PSScriptRoot "native/bin/MuseBenchJob.exe"',
        f"$env:MUSEBENCH_LG_HELPER_SHA256='{HELPER_SHA}'",
    ]
    if args.measurement_helper:
        receipt = snapshot(folder, args.measurement_helper)
        lines.append(f"$env:MUSEBENCH_MEASUREMENT_SOURCE_RECEIPT=Join-Path $PSScriptRoot '{receipt.relative_to(folder)}'")
    env = folder / "env.ps1"
    env.write_text("\n".join(lines) + "\n", encoding="ascii")
    print(env)


if __name__ == "__main__":
    main()
