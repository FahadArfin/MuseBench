"""Verify a frozen standalone Rust source archive and Git bundle without running artifacts."""

import argparse
import hashlib
import io
import json
import os
from pathlib import Path, PurePosixPath
import re
import stat
import subprocess
from zipfile import ZipFile


ROOT = Path(__file__).resolve().parents[2]
HASH = re.compile(r"[0-9a-f]{64}\Z")
COMMIT = re.compile(r"[0-9a-f]{40}\Z")
MAX_ARCHIVE = 256 * 1024 * 1024
MAX_MEMBER = 32 * 1024 * 1024
MAX_INDEX = 16 * 1024 * 1024
MAX_FILES = 50_000
MAX_TOTAL = 512 * 1024 * 1024


def require(condition, message):
    if not condition:
        raise ValueError(message)


def digest(data):
    return hashlib.sha256(data).hexdigest()


def git(*args, data=None):
    environment = {key: value for key, value in os.environ.items()
                   if not key.upper().startswith("GIT_")}
    environment.update(GIT_NO_REPLACE_OBJECTS="1", GIT_NO_LAZY_FETCH="1",
                       GIT_OPTIONAL_LOCKS="0", GIT_TERMINAL_PROMPT="0",
                       GIT_ALLOW_PROTOCOL="", GIT_CONFIG_COUNT="0")
    result = subprocess.run(["git", "--no-pager", *args], cwd=ROOT,
                            env=environment, input=data, capture_output=True,
                            check=True, timeout=60)
    return result.stdout


def canonical(path):
    require(path.is_absolute() and path.resolve(strict=True) == path,
            "An existing canonical absolute path is required")
    for part in (path, *path.parents):
        require(not part.is_symlink() and not part.is_junction(),
                "Linked source evidence path: " + str(part))
    return path


def read_file(path, maximum):
    canonical(path)
    before = path.stat()
    require(stat.S_ISREG(before.st_mode) and before.st_nlink == 1
            and 0 < before.st_size <= maximum, "Invalid evidence file: " + path.name)
    with path.open("rb") as handle:
        held = os.fstat(handle.fileno())
        require(os.path.samestat(before, held), "Evidence identity changed: " + path.name)
        data = handle.read(maximum + 1)
        after = os.fstat(handle.fileno())
    final = path.stat()
    canonical(path)
    require(len(data) == before.st_size and os.path.samestat(held, after)
            and os.path.samestat(before, final) and final.st_nlink == 1
            and after.st_size == before.st_size == final.st_size
            and after.st_mtime_ns == before.st_mtime_ns == final.st_mtime_ns
            and after.st_ctime_ns == held.st_ctime_ns and before.st_ctime_ns == final.st_ctime_ns,
            "Evidence changed during read: " + path.name)
    return data


def unique_object(pairs):
    result = {}
    for key, value in pairs:
        require(key not in result, "Duplicate JSON key: " + key)
        result[key] = value
    return result


def decode_json(data):
    return json.loads(data.decode("utf-8-sig"), object_pairs_hook=unique_object)


def safe_name(name):
    require(isinstance(name, str) and 0 < len(name) <= 2048
            and not re.search(r'[\\:\x00-\x1f\x7f<>"|?*]', name)
            and PurePosixPath(name).as_posix() == name and not name.startswith("/"),
            "Unsafe source path: " + repr(name))
    require(all(part not in ("", ".", "..") and not part.endswith((".", " "))
                and not re.match(r"(?i)^(con|prn|aux|nul|com[1-9]|lpt[1-9])(?:\.|$)", part)
                for part in name.split("/")), "Unsafe source component: " + name)
    return name


def rust_name(name):
    safe_name(name)
    require(name.startswith("rust/") and not any(
        part.lower() in ("uninstall.exe", "installer-manifest.json", "compile-inputs.json")
        for part in name.split("/")), "Unexpected non-source content: " + name)
    return name


def nul_fields(raw):
    require(not raw or raw.endswith(b"\0"), "Invalid Git NUL-delimited response")
    return raw[:-1].split(b"\0") if raw else []


def committed_tree(commit):
    files = {}
    folded = set()
    for row in nul_fields(git("ls-tree", "-rz", "--full-tree", commit, "--", "rust")):
        header, filename = row.split(b"\t", 1)
        mode, kind, blob = header.decode("ascii").split()
        name = rust_name(filename.decode("utf-8", errors="strict"))
        require(mode in ("100644", "100755") and kind == "blob" and COMMIT.fullmatch(blob)
                and name.casefold() not in folded, "Unsupported or aliased Git tree entry: " + name)
        folded.add(name.casefold())
        files[name] = blob
    require(0 < len(files) <= MAX_FILES, "Invalid tracked Rust tree size")
    return files


def blob_id(data):
    hash_value = hashlib.sha1()
    hash_value.update(f"blob {len(data)}\0".encode("ascii"))
    hash_value.update(data)
    return hash_value.hexdigest()


def crlf_permissions(commit, names):
    if not names:
        return {}
    raw = git("check-attr", f"--source={commit}", "-z", "--stdin", "text", "eol",
              data=b"".join(name.encode("utf-8") + b"\0" for name in names))
    fields = nul_fields(raw)
    require(len(fields) == len(names) * 6, "Invalid committed attribute response")
    attributes = {}
    for index in range(0, len(fields), 3):
        name, attribute, value = (part.decode("utf-8", errors="strict")
                                  for part in fields[index:index + 3])
        require(name in names and attribute in ("text", "eol"), "Unexpected Git attribute response")
        attributes.setdefault(name, {})[attribute] = value
    require(all(set(attributes.get(name, {})) == {"text", "eol"} for name in names),
            "Incomplete Git attributes")
    return attributes


def verify(folder, expected_commit):
    require(COMMIT.fullmatch(expected_commit), "A full lowercase Git commit is required")
    canonical(folder)
    require(folder.is_dir(), "A frozen candidate directory is required")
    candidate_bytes = read_file(folder / "candidate.json", MAX_INDEX)
    candidate = decode_json(candidate_bytes)
    require(isinstance(candidate, dict) and set(candidate) == {"sourceCommit", "parent", "staged", "archiveSha256"}
            and candidate["sourceCommit"] == expected_commit
            and isinstance(candidate["parent"], str) and COMMIT.fullmatch(candidate["parent"])
            and isinstance(candidate["archiveSha256"], str) and HASH.fullmatch(candidate["archiveSha256"]),
            "Invalid frozen candidate receipt")
    parent = candidate["parent"]
    require(git("cat-file", "-t", expected_commit).strip() == b"commit"
            and git("rev-parse", "--show-object-format").strip() == b"sha1"
            and git("show", "-s", "--format=%H %P", expected_commit).decode("ascii").strip()
            == f"{expected_commit} {parent}", "Candidate Git commit or parent mismatch")
    staged = candidate["staged"]
    require(isinstance(staged, list) and len(staged) <= MAX_FILES
            and all(isinstance(name, str) and safe_name(name) for name in staged)
            and len(set(staged)) == len(staged), "Invalid reviewed source change inventory")
    delta = [row.decode("utf-8", errors="strict") for row in nul_fields(git(
        "diff-tree", "--no-commit-id", "--name-only", "--no-renames", "-r", "-z", parent, expected_commit))]
    require(set(delta) == set(staged), "Candidate change inventory differs from committed parent delta")
    tracked = committed_tree(expected_commit)

    archive = read_file(folder / "MuseBench-rust-source.zip", MAX_ARCHIVE)
    require(digest(archive) == candidate["archiveSha256"], "Source archive hash differs from receipt")
    with ZipFile(io.BytesIO(archive)) as zipped:
        infos = zipped.infolist()
        require(len(infos) == len(tracked) + 1, "Unexpected ZIP entry count")
        entries = {}
        folded = set()
        for entry in infos:
            name = safe_name(entry.filename)
            mode = (entry.external_attr >> 16) & 0xFFFF
            require(not entry.is_dir() and not entry.flag_bits & 1
                    and stat.S_IFMT(mode) in (0, stat.S_IFREG)
                    and not entry.external_attr & 0x400
                    and name.casefold() not in folded
                    and entry.file_size <= (MAX_INDEX if name == "rust-source-index.json" else MAX_MEMBER),
                    "Unsafe or oversized ZIP entry: " + name)
            folded.add(name.casefold())
            entries[name] = entry
        require(set(entries) == set(tracked) | {"rust-source-index.json"},
                "ZIP source membership differs from tracked Rust tree")
        index_bytes = zipped.read(entries["rust-source-index.json"])
        index = decode_json(index_bytes)
        require(isinstance(index, dict) and set(index) == {"sourceCommit", "base", "files"}
                and index["sourceCommit"] == expected_commit and index["base"] == parent
                and isinstance(index["files"], dict) and set(index["files"]) == set(tracked),
                "Source index commit, parent or membership mismatch")
        total = 0
        exact = 0
        normalized = []
        for name, blob in tracked.items():
            row = index["files"][name]
            entry = entries[name]
            require(isinstance(row, dict) and set(row) == {"bytes", "sha256"}
                    and type(row["bytes"]) is int and 0 <= row["bytes"] == entry.file_size
                    and isinstance(row["sha256"], str) and HASH.fullmatch(row["sha256"]),
                    "Invalid indexed source record: " + name)
            total += entry.file_size
            require(total <= MAX_TOTAL, "Uncompressed source budget exceeded")
            contents = zipped.read(entry)
            require(len(contents) == row["bytes"] and digest(contents) == row["sha256"],
                    "ZIP source bytes differ from index: " + name)
            if blob_id(contents) == blob:
                exact += 1
                continue
            # The only accepted conversion is Windows text CRLF to committed
            # LF. Reject binary content and all other drift. Existing bare LF/CR
            # is preserved so mixed line endings must still match the Git blob.
            contents.decode("utf-8", errors="strict")
            require(b"\r\n" in contents and b"\0" not in contents
                    and blob_id(contents.replace(b"\r\n", b"\n")) == blob,
                    "Archived source differs from committed Git bytes: " + name)
            normalized.append(name)
        attributes = crlf_permissions(expected_commit, normalized)
        for name in normalized:
            require(attributes[name]["text"] != "unset" and attributes[name]["eol"] != "lf",
                    "CRLF conversion conflicts with committed attributes: " + name)

    bundle_path = folder / "standalone-source.bundle"
    bundle = read_file(bundle_path, MAX_ARCHIVE)
    header, separator, pack = bundle.partition(b"\n\n")
    require(separator and len(header) <= MAX_INDEX and len(pack) >= 32 and pack.startswith(b"PACK"),
            "Missing Git bundle pack")
    lines = header.split(b"\n")
    require(lines[0] in (b"# v2 git bundle", b"# v3 git bundle"), "Unsupported Git bundle format")
    if lines[0] == b"# v3 git bundle":
        require(lines[1:2] == [b"@object-format=sha1"], "Unsupported Git bundle object format")
        lines = lines[2:]
    else:
        lines = lines[1:]
    require(len(lines) == 2 and lines[0].startswith(b"-" + parent.encode("ascii") + b" ")
            and lines[1] == expected_commit.encode("ascii") + b" HEAD",
            "Git bundle prerequisite or HEAD differs from exact candidate")
    require(hashlib.sha1(pack[:-20]).digest() == pack[-20:], "Git bundle pack trailer digest mismatch")
    require(git("bundle", "list-heads", str(bundle_path)).decode("ascii").strip()
            == f"{expected_commit} HEAD", "Source bundle HEAD mismatch")
    git("bundle", "verify", str(bundle_path))
    # Verification reads the bundle path; ensure the exact bytes stayed stable.
    require(read_file(bundle_path, MAX_ARCHIVE) == bundle, "Source bundle changed during verification")
    return {
        "schemaVersion": 1, "scope": "independent-local-source-archive-readback-only",
        "sourceCommit": expected_commit, "parentCommit": parent,
        "candidateReceiptSha256": digest(candidate_bytes), "reviewedChangedPaths": len(delta),
        "rustSourceArchive": {
            "bytes": len(archive), "sha256": digest(archive), "zipEntries": len(infos),
            "indexSha256": digest(index_bytes), "indexedRustFiles": len(tracked),
            "uncompressedIndexedBytes": total, "indexedFileSizeAndSha256Verified": True,
            "exactTrackedRustPathMembership": True, "gitBlobExactBytes": exact,
            "gitBlobCRLFNormalizationOnly": len(normalized), "gitBlobUnmatched": 0,
        },
        "gitSourceBundle": {"bytes": len(bundle), "sha256": digest(bundle),
                            "head": expected_commit, "requiredParent": parent,
                            "packTrailerVerified": True, "localBundleVerifyPassed": True},
        "buildExecuted": False, "artifactExecuted": False, "packageVerified": False,
        "installerVerified": False, "publicationAvailable": False,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("candidate_directory", type=Path)
    parser.add_argument("expected_commit")
    args = parser.parse_args()
    print(json.dumps(verify(args.candidate_directory, args.expected_commit), indent=2))


if __name__ == "__main__":
    main()
