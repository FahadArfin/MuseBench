"""Prepare the Windows measurement test from reviewed public inputs.

Run after hosted-artifact-probe.py and use the printed receipt path. The
archived graph builder in build-artifact-probes.py remains authoritative for
historical measurements. This fixture exercises package sealing only.
"""
import hashlib
import json
import os
from pathlib import Path
import runpy
import shutil
import subprocess
import sys
import tempfile


COMPAT = runpy.run_path(str(Path(__file__).with_name("compat-fixtures.py")))
PROBES = runpy.run_path(str(Path(__file__).with_name("build-artifact-probes.py")))
ROOT = PROBES["ROOT"]
PUBLIC = "ec5dd1a6284b9e8ed2ce01437685eb49c8ecef62"
HELPER = "native/bin/MuseBenchJob.exe"
# All 6,425 non-helper records from de210cc7's original collector (Git blob
# bytes, no Windows checkout line-ending conversion) and npm
# lockfile on Windows x64, Node 22.14.0. The test substitutes its separately
# pinned ENTRY broker for the helper, and checks every remaining file.
GRAPH_SHA = "52b1c098ed0f01f24bb724979a7e133ea1b3b630a63a901c83ed4964ca31a259"


def stage(folder):
    for paths, revision in [
        (("src", "electron", "scripts", "reference/patchlight", "templates",
          "package.json", "package-lock.json"), PUBLIC),
        (("src", "scripts", "licenses"), "HEAD"),
    ]:
        for name, data in COMPAT["archived"](paths, revision):
            target = folder / name
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(data)
        if revision == PUBLIC:
            patch = ROOT / "test/fixtures/legacy-reference/public-source.patch"
            subprocess.run(["git", "-c", "core.autocrlf=false", "apply", str(patch)],
                           cwd=folder, check=True)
    for overlay in ("legacy-reference", "legacy-reference-measurement"):
        for name in ("src", "electron", "scripts"):
            source = ROOT / "test/fixtures" / overlay / name
            if source.is_dir():
                shutil.copytree(source, folder / name, dirs_exist_ok=True)


def main():
    if "MUSEBENCH_MEASUREMENT_SOURCE_RECEIPT" in os.environ:
        print(os.environ["MUSEBENCH_MEASUREMENT_SOURCE_RECEIPT"])
        return
    helper = Path(os.environ["MUSEBENCH_REBUILT_HELPER_FIXTURE"]) / HELPER
    PROBES["verify"](helper, PROBES["HELPER_SHA"])
    folder = Path(tempfile.mkdtemp(prefix="mb-graph-")).resolve()
    stage(folder)
    (folder / HELPER).parent.mkdir(parents=True)
    shutil.copyfile(helper, folder / HELPER)
    out = folder / "artifacts/rust-migration-continuation"
    out.mkdir(parents=True)
    subprocess.run(["npm.cmd", "ci", "--ignore-scripts", "--no-bin-links",
                    "--no-audit", "--no-fund"], cwd=folder, stdout=sys.stderr, check=True)
    script = """
        import {prepareMeasurementSourceFixture as prepare,
                verifyMeasurementSourceFixture as verify}
            from './scripts/prepare-measurement-source-fixture.mjs';
        await verify(await prepare());
    """
    subprocess.run(["node", "--input-type=module", "-e", script],
                   cwd=folder, stdout=sys.stderr, check=True)
    receipt, = out.glob("measurement-source-*/source-fixture.json")
    files = json.loads(receipt.read_bytes())["files"]
    record, = (f for f in files if f["path"] == HELPER)
    PROBES["verify"](receipt.parent / HELPER, PROBES["HELPER_SHA"])
    if record["sha256"] != PROBES["HELPER_SHA"]:
        raise ValueError("Unexpected measurement helper")
    records = [f for f in files if f["path"] != HELPER]
    data = json.dumps(records, sort_keys=True, separators=(",", ":")).encode()
    if hashlib.sha256(data).hexdigest() != GRAPH_SHA:
        raise ValueError("Measurement dependency closure differs from de210cc7")
    print(receipt)


if __name__ == "__main__":
    main()
