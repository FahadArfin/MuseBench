"""Archive an offline Windows standalone build and recheck every manifest entry."""
from pathlib import Path
import hashlib, json, sys, zipfile

# Transport limits match verify-portable.py. Refuse an archive before publishing
# its final name if its receiver could not admit the same bounded inventory.
MIB = 1024 * 1024
MAX_ARCHIVE = 128 * MIB
MAX_CONTENT = 512 * MIB
MAX_MANIFEST = 8 * MIB
MAX_ENTRIES = 10000

def require(ok, message):
    if not ok:
        raise ValueError(message)

def sha(data):
    return hashlib.sha256(data).hexdigest()

def read(path):
    return json.loads(path.read_bytes().decode('utf-8-sig'))

def unique(records):
    result = {}
    for r in records:
        name = r["path"]
        require(name not in result, "duplicate path " + name)
        result[name] = r
    return result

def main(folder):
    head = read(folder / "candidate.json")
    package = read(folder / "standalone-package.json")
    build = read(Path(read(folder / "standalone-build.json")["receiptFile"]))
    directory = Path(package["directory"])
    root = directory.resolve(strict=True)
    require(root == directory and not directory.is_junction(), "redirected package")
    manifest = directory / "manifest.json"
    require(manifest.is_file() and manifest.stat().st_size <= MAX_MANIFEST, "manifest too large or missing")
    with manifest.open("rb") as source:
        manifest_bytes = source.read(MAX_MANIFEST + 1)
    require(len(manifest_bytes) <= MAX_MANIFEST, "manifest too large")
    require(sha(manifest_bytes) == package["manifestSha256"], "manifest changed")
    index = json.loads(manifest_bytes.decode("utf-8-sig"))
    commit = head["sourceCommit"]
    require(len(commit)==40 and all(c in "0123456789abcdef" for c in commit), "bad commit")
    for item in (index, build, package):
        require(item["sourceCommit"] == commit and item["executableFlavor"] == "standalone-workspace", "wrong build")
    require(build["sourceInputsStable"] and build["standaloneGraph"] == package["standaloneGraph"], "build changed")
    graph = build["standaloneGraph"]
    sidebar = graph.get("metaSidebar", {})
    require(graph["appScriptInputs"] == 1
            and sidebar.get("path") == "rust/crates/musebench-desktop/src/ordinary_meta_rail.js"
            and sidebar.get("sha256") == "aab3943d0d425ff6084906ed450a6422a5c9b180e6c2a7df441d5f9cad5a2c99",
            "unexpected app script")
    src = folder / "MuseBench-rust-source.zip"
    require(sha(src.read_bytes()) == head["archiveSha256"], "source changed")
    with zipfile.ZipFile(src) as z:
        files = json.loads(z.read("rust-source-index.json"))["files"]
        require(len(z.namelist()) == len(files)+1 and z.testzip() is None, "bad source ZIP")
        for name, record in files.items():
            require(sha(z.read(name)) == record["sha256"], name)
        for f in build["files"]:
            name = "rust/" + f["path"]
            require(files[name]["sha256"] == f["sha256"] and files[name]["bytes"] == f["bytes"], name)
    entries = unique(index["files"])
    require(len(entries) == package["files"] and "manifest.json" not in entries, "manifest mismatch")
    entries["manifest.json"] = dict(sha256=package["manifestSha256"], bytes=len(manifest_bytes))
    require(1 < len(entries) <= MAX_ENTRIES, "payload file count exceeds portable limit")
    require(all(type(record["bytes"]) is int and record["bytes"] >= 0 for record in entries.values()),
            "invalid payload size")
    unpacked_bytes = sum(record["bytes"] for record in entries.values())
    require(unpacked_bytes <= MAX_CONTENT, "payload content exceeds portable limit")
    require(entries["MuseBenchPilot.exe"]["sha256"] == package["executableSha256"] == build["executable"]["sha256"], "executable changed")
    require(len({n.casefold() for n in entries}) == len(entries), "case collision")
    actual = set()
    for path in root.rglob("*"):
        require(not path.is_symlink() and not path.is_junction() and path.resolve() == path, "alias")
        if path.is_file():
            actual.add(path.relative_to(root).as_posix())
    require(actual == set(entries), "unlisted or missing payload")
    for name, record in entries.items():
        require((root / name).stat().st_size == record["bytes"], "payload size changed: " + name)
    output = folder / ("MuseBench-Windows-x64-" + commit[:8] + ".zip")
    pending = output.with_suffix(".partial")
    require(not output.exists(), "existing archive")
    with zipfile.ZipFile(pending, "x", zipfile.ZIP_DEFLATED, compresslevel=6) as z:
        for name in sorted(entries):
            z.write(root / name, name)
    require(pending.stat().st_size <= MAX_ARCHIVE, "compressed archive exceeds portable limit")
    with zipfile.ZipFile(pending) as z:
        archived = z.infolist()
        require(len(archived) == len(entries) and set(z.namelist()) == actual, "archive names")
        require(sum(item.file_size for item in archived) == unpacked_bytes, "archive content size changed")
        for name, record in entries.items():
            item = z.getinfo(name)
            require(item.file_size == record["bytes"], "archive size changed: " + name)
            with z.open(item) as source:
                digest = hashlib.file_digest(source, "sha256").hexdigest()
            require(digest == record["sha256"], name)
    require(pending.stat().st_size <= MAX_ARCHIVE, "compressed archive exceeds portable limit")
    pending.rename(output)
    portable = dict(filename=output.name, bytes=output.stat().st_size, sha256=sha(output.read_bytes()), sourceCommit=commit,
                    manifestSha256=package["manifestSha256"], executableSha256=package["executableSha256"],
                    executableBytes=entries["MuseBenchPilot.exe"]["bytes"], fileCount=len(entries),
                    unpackedBytes=unpacked_bytes, scope="Unsigned local Windows x64 standalone")
    report = dict(portable=portable, archivedFiles=len(files), inputCount=len(build["files"]), archiveSha256=head["archiveSha256"], standaloneGraph=build["standaloneGraph"])
    for name, value in [("portable",portable),("package-source-readback",report)]:
        with (folder / (name + ".json")).open("x",encoding="utf8") as f:
            json.dump(value,f,indent=2)
    print(json.dumps(portable))

if __name__ == "__main__":
    main(Path(sys.argv[1]).resolve(strict=True))
