"""Build the historical test helper from a shallow public Windows checkout.

Dot-source the printed env.ps1 only in a disposable regression test process.
The historical event behavior must never be used in a shipping helper.
"""
from pathlib import Path
import runpy
import shutil
import tempfile
from urllib.request import urlopen
from zipfile import ZipFile


PROBES = runpy.run_path(str(Path(__file__).with_name("build-artifact-probes.py")))
ROOT = PROBES["ROOT"]
TOOLSET = (
    "https://api.nuget.org/v3-flatcontainer/microsoft.net.compilers.toolset/"
    "5.13.0/microsoft.net.compilers.toolset.5.13.0.nupkg"
)
TOOLSET_SHA = "972d6829f790377de74906976fccb1b4bc360c14ea450c0eff8c72d4e0398a6c"


def historical_source():
    source = (ROOT / "native/windows-job.cs").read_bytes().replace(b"\r\n", b"\n")
    current = (
        b"        // Identity startup and the run loop wait sequentially on the same thread.\n"
        b"        // Consume each signal so the completed handshake cannot spin the idle loop.\n"
        b"        private readonly AutoResetEvent wake = new AutoResetEvent(false);"
    )
    if source.count(current) != 1:
        raise ValueError("Review changed wake event before rebuilding the historical helper")
    return source.replace(current, b"        private readonly ManualResetEvent wake = new ManualResetEvent(false);")


def compiler_in(folder):
    package = folder / "toolset.nupkg"
    with urlopen(TOOLSET, timeout=90) as response, package.open("xb") as output:
        shutil.copyfileobj(response, output)
    PROBES["verify"](package, TOOLSET_SHA)
    with ZipFile(package) as archive:
        archive.extractall(folder, [name for name in archive.namelist() if name.startswith("tasks/net472/")])
    return folder / "tasks/net472/csc.exe"


def main():
    source = historical_source()
    folder = Path(tempfile.mkdtemp(prefix="mb-artifact-"))
    compiler = compiler_in(folder)
    PROBES["build_helper"](folder, compiler, source)
    env = folder / "env.ps1"
    env.write_text(
        "$env:MUSEBENCH_REBUILT_HELPER_FIXTURE=$PSScriptRoot\n"
        '$env:MUSEBENCH_LG_HELPER=Join-Path $PSScriptRoot "native/bin/MuseBenchJob.exe"\n'
        f"$env:MUSEBENCH_LG_HELPER_SHA256='{PROBES['HELPER_SHA']}'\n",
        encoding="ascii",
    )
    print(env)


if __name__ == "__main__":
    main()
