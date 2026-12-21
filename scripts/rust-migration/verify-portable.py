"""Check a copied native Windows ZIP against an independently supplied SHA-256.

Requires Python 3.11+. Does not extract files, run MuseBench, or validate signatures.
"""
import argparse
import hashlib
import io
import json
from pathlib import Path
import re
import stat
import zipfile

MIB = 1024 * 1024
MAX_ARCHIVE = 128 * MIB
MAX_CONTENT = 512 * MIB


def require(ok, message):
    if not ok:
        raise ValueError(message)


def distinct(pairs):
    result = {}
    for key, value in pairs:
        require(key not in result, "Duplicate manifest key")
        result[key] = value
    return result


def verify(path, expected):
    require(re.fullmatch("[0-9a-fA-F]{64}", expected), "Supply an independent ZIP SHA-256")
    require(path.is_file() and path.stat().st_size <= MAX_ARCHIVE, "Invalid ZIP size or type")
    with path.open("rb") as source:
        data = source.read(MAX_ARCHIVE + 1)
    digest = hashlib.sha256(data).hexdigest()
    require(len(data) <= MAX_ARCHIVE and digest == expected.lower(), "ZIP SHA-256 mismatch")
    with zipfile.ZipFile(io.BytesIO(data)) as archive:
        entries = archive.infolist()
        total = sum(item.file_size for item in entries)
        require(1 < len(entries) <= 10000 and total <= MAX_CONTENT, "Unexpected payload bounds")
        names = set()
        for item in entries:
            name = item.filename
            require(item.orig_filename == name and item.compress_type == zipfile.ZIP_DEFLATED
                    and not item.flag_bits & 1 and not stat.S_ISLNK(item.external_attr >> 16)
                    and re.fullmatch(r"[A-Za-z0-9_. /@+-]+", name), "Unexpected ZIP entry")
            for part in name.split("/"):
                require(part and not part.endswith((" ", ".")) and not re.fullmatch(
                    r"(?i:con|prn|aux|nul|com[0-9]|lpt[0-9])", part.split(".")[0].rstrip()),
                    "Invalid Windows path")
            require(name.lower() not in names, "Duplicate Windows path")
            names.add(name.lower())
        manifest = archive.getinfo("manifest.json")
        require(manifest.file_size <= 8 * MIB, "Manifest too large")
        raw = archive.read(manifest)
        index = json.loads(raw, object_pairs_hook=distinct)
        require(index["schemaVersion"] == 2 and index["target"] == "x86_64-pc-windows-msvc"
                and index["executableFlavor"] == "standalone-workspace"
                and re.fullmatch("[0-9a-f]{40}", index["sourceCommit"]), "Unexpected package")
        rows = index["files"]
        require(isinstance(rows, list) and len(rows) == len(entries) - 1, "File count mismatch")
        remaining = set(archive.namelist()) - {"manifest.json"}
        exe = None
        for row in rows:
            name = row["path"]
            require(name in remaining, "Duplicate or missing manifest member")
            remaining.remove(name)
            item = archive.getinfo(name)
            require(type(row["bytes"]) is int and row["bytes"] == item.file_size, "Size mismatch")
            with archive.open(item) as source:
                actual = hashlib.file_digest(source, "sha256").hexdigest()
            require(actual == row["sha256"], "Payload hash mismatch")
            if name == "MuseBenchPilot.exe":
                exe = actual
        require(not remaining and exe, "Incomplete standalone package")
        return dict(sourceCommit=index["sourceCommit"], sha256=digest, fileCount=len(entries),
                    unpackedBytes=total, executableSha256=exe,
                    manifestSha256=hashlib.sha256(raw).hexdigest(),
                    signatureVerified=False, runtimeTested=False)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path)
    parser.add_argument("sha256")
    args = parser.parse_args()
    try:
        print(json.dumps(verify(args.archive, args.sha256), indent=2))
    except (OSError, KeyError, ValueError, TypeError, zipfile.BadZipFile) as error:
        parser.error(str(error))
