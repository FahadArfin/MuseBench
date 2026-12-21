// Pure preview only. Include within git_inventory; no filesystem access.
// The caller must bind the input index, HEAD object and selected path to a
// freshly reviewed checkout before treating these bytes as an admissible plan.
#[cfg(test)]
fn plan_unstage_v2(
    index: &[u8],
    path: &str,
    expected_index: (u32, [u8; 20]),
    head: (u32, [u8; 20]),
) -> Result<Vec<u8>> {
    plan_reviewed_index_change(index, path, Some(expected_index), Some(head))
}

type ReviewedEntry = (u32, [u8; 20]);

fn plan_reviewed_index_change(
    index: &[u8],
    path: &str,
    expected_index: Option<ReviewedEntry>,
    target: Option<ReviewedEntry>,
) -> Result<Vec<u8>> {
    use ring::digest::{digest, SHA1_FOR_LEGACY_USE_ONLY};
    if index.len() > 2 * 1024 * 1024
        || index.len() < 32
        || &index[..4] != b"DIRC"
        || !matches!(u32::from_be_bytes(index[4..8].try_into().map_err(|_| Unsupported)?), 2 | 3 | 4)
        || path.is_empty()
        || path.len() > 1024
        || !path.split('/').all(index_status_component)
        || target == expected_index
        || target.iter().chain(expected_index.iter()).any(|(mode, oid)| {
            !matches!(*mode, 0o100644 | 0o100755) || *oid == [0; 20]
        })
    {
        return Err(Unsupported);
    }
    let mut checked = Inventory::default();
    checked.index_mode(index, false)?;
    let version = u32::from_be_bytes(index[4..8].try_into().map_err(|_| Unsupported)?);
    let end = index.len() - 20;
    let count = u32::from_be_bytes(index[8..12].try_into().map_err(|_| Unsupported)?) as usize;
    if count > 4096 {
        return Err(Unsupported);
    }
    let mut at = 12usize;
    let mut previous: Option<String> = None;
    let mut names = Vec::new();
    let mut offsets = Vec::with_capacity(count + 1);
    for _ in 0..count {
        let body = index.get(at..end).ok_or(Unsupported)?;
        if body.len() < 63 {
            return Err(Unsupported);
        }
        let flags = u16::from_be_bytes([body[60], body[61]]);
        if flags & 0xf000 != 0 {
            return Err(Unsupported);
        }
        let (name, size) = if version == 4 {
            let mut pos = 62usize;
            let mut byte = *body.get(pos).ok_or(Unsupported)?;
            pos += 1;
            let mut remove = usize::from(byte & 127);
            while byte & 128 != 0 {
                byte = *body.get(pos).ok_or(Unsupported)?;
                pos += 1;
                remove = remove.checked_add(1).and_then(|n| n.checked_mul(128))
                    .and_then(|n| n.checked_add(usize::from(byte & 127))).ok_or(Unsupported)?;
            }
            let previous = previous.as_deref().unwrap_or("");
            let prefix = previous.len().checked_sub(remove).ok_or(Unsupported)?;
            let suffix = body.get(pos..).ok_or(Unsupported)?;
            let len = suffix.iter().position(|b| *b == 0).ok_or(Unsupported)?;
            if prefix.checked_add(len).ok_or(Unsupported)? > 1024 { return Err(Unsupported); }
            let suffix = std::str::from_utf8(&suffix[..len]).map_err(|_| Unsupported)?;
            let prefix = previous.get(..prefix).ok_or(Unsupported)?;
            (format!("{prefix}{suffix}"), pos.checked_add(len + 1).ok_or(Unsupported)?)
        } else {
            let len = body[62..].iter().position(|b| *b == 0).ok_or(Unsupported)?;
            let name = std::str::from_utf8(&body[62..62 + len]).map_err(|_| Unsupported)?;
            let size = (62usize.checked_add(len).and_then(|n| n.checked_add(1))
                .ok_or(Unsupported)?).next_multiple_of(8);
            if size > body.len() || body[62 + len..size].iter().any(|b| *b != 0) {
                return Err(Unsupported);
            }
            (name.to_owned(), size)
        };
        if name.len() != usize::from(flags & 0x0fff)
            || name.len() > 1024
            || !name.split('/').all(index_status_component)
            || previous.as_ref().is_some_and(|p| p >= &name)
        {
            return Err(Unsupported);
        }
        let mode = u32::from_be_bytes(body[24..28].try_into().map_err(|_| Unsupported)?);
        let oid: [u8; 20] = body[40..60].try_into().map_err(|_| Unsupported)?;
        if !matches!(mode, 0o100644 | 0o100755) || oid == [0; 20] {
            return Err(Unsupported);
        }
        offsets.push(at);
        names.push(name.clone());
        previous = Some(name);
        at = at.checked_add(size).ok_or(Unsupported)?;
    }
    offsets.push(at);
    if checked.index_blobs.get(path).copied() != expected_index {
        return Err(Stale);
    }
    let requested = path.to_owned();
    if comparison_has_aliases(names.iter().chain(std::iter::once(&requested)))
        || path.match_indices('/').any(|(end, _)| checked.index_blobs.contains_key(&path[..end]))
        || names.iter().any(|name| name.strip_prefix(path).is_some_and(|tail| tail.starts_with('/')))
    {
        return Err(Unsupported);
    }
    // TREE is an optional cache. Validate its envelope and discard it; no
    // stale derived tree information may survive a changed index entry.
    let entries_end = at;
    if at < end {
        let header = index
            .get(at..at.checked_add(8).ok_or(Unsupported)?)
            .filter(|_| at + 8 <= end)
            .ok_or(Unsupported)?;
        if &header[..4] != b"TREE" {
            return Err(Unsupported);
        }
        let length = u32::from_be_bytes(header[4..8].try_into().map_err(|_| Unsupported)?) as usize;
        at = at
            .checked_add(8)
            .and_then(|n| n.checked_add(length))
            .ok_or(Unsupported)?;
        if at != end {
            return Err(Unsupported);
        }
    }
    let pos = names.partition_point(|name| name.as_str() < path);
    let next = pos + usize::from(expected_index.is_some());
    let new_count = count + usize::from(target.is_some()) - usize::from(expected_index.is_some());
    if new_count > 4096 {
        return Err(Unsupported);
    }
    let mut result = index[..offsets[pos]].to_vec();
    result[8..12].copy_from_slice(&(new_count as u32).to_be_bytes());
    if let Some((mode, oid)) = target {
        let mut header = [0u8; 62];
        header[24..28].copy_from_slice(&mode.to_be_bytes());
        header[40..60].copy_from_slice(&oid);
        header[60..62].copy_from_slice(&(path.len() as u16).to_be_bytes());
        result.extend_from_slice(&header);
        if expected_index.is_some() {
            // Preserve the original name encoding when the path has not moved.
            result.extend_from_slice(&index[offsets[pos] + 62..offsets[next]]);
        } else if version == 4 {
            append_v4_name(&mut result, previous_name_len(&names, pos), path);
        } else {
            result.extend_from_slice(path.as_bytes());
            result.resize(offsets[pos] + (63 + path.len()).next_multiple_of(8), 0);
        }
    }
    // Only the immediate successor's compressed path depends on this edit.
    if version == 4 && next < count && target.is_some() != expected_index.is_some() {
        result.extend_from_slice(&index[offsets[next]..offsets[next] + 62]);
        let previous = target.map_or_else(|| previous_name_len(&names, pos), |_| path.len());
        append_v4_name(&mut result, previous, &names[next]);
        result.extend_from_slice(&index[offsets[next + 1]..entries_end]);
    } else {
        result.extend_from_slice(&index[offsets[next]..entries_end]);
    }
    if result.len() + 20 > 2 * 1024 * 1024 {
        return Err(Unsupported);
    }
    let checksum = digest(&SHA1_FOR_LEGACY_USE_ONLY, &result);
    result.extend_from_slice(checksum.as_ref());
    let mut verified = Inventory::default();
    verified.index_mode(&result, false)?;
    match target {
        Some(entry) => { checked.index_blobs.insert(requested, entry); }
        None => { checked.index_blobs.remove(path); }
    }
    if verified.index_blobs != checked.index_blobs {
        return Err(Unsupported);
    }
    Ok(result)
}

fn previous_name_len(names: &[String], pos: usize) -> usize {
    pos.checked_sub(1).map_or(0, |i| names[i].len())
}

fn append_v4_name(out: &mut Vec<u8>, remove: usize, name: &str) {
    // Git's offset encoding subtracts one from the high part. The 1024-byte
    // name limit bounds the removal count to at most two encoded bytes.
    if remove >= 128 {
        out.push(0x80 | ((remove >> 7) - 1) as u8);
    }
    out.push((remove & 127) as u8);
    out.extend_from_slice(name.as_bytes());
    out.push(0);
}

#[cfg(test)]
mod git_index_plan_tests {
    use super::*;
    use ring::digest::{digest, SHA1_FOR_LEGACY_USE_ONLY};

    #[cfg(windows)]
    #[::core::prelude::v1::test]
    fn git_generated_index_versions_and_tree_round_trip() {
        use std::{fs, path::{Path, PathBuf}, process::Command};
        struct Fixture(PathBuf);
        impl Drop for Fixture {
            fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
        }
        let mut random = [0u8; 16];
        getrandom::fill(&mut random).unwrap();
        let root = std::env::temp_dir().join(format!("musebench-index-fixture-{}",
            random.iter().map(|byte| format!("{byte:02x}")).collect::<String>()));
        fs::create_dir(&root).unwrap();
        let fixture = Fixture(root);
        let repo = fixture.0.join("repo");
        let empty = fixture.0.join("empty");
        fs::create_dir(&repo).unwrap();
        fs::create_dir(&empty).unwrap();
        let git = |dir: &Path, args: &[&str], index: Option<&Path>| {
            let mut command = Command::new(r"C:\Program Files\Git\cmd\git.exe");
            command.current_dir(dir).env_clear()
                .env("SystemRoot", std::env::var_os("SystemRoot").unwrap())
                .env("HOME", &empty).env("TEMP", &empty).env("TMP", &empty)
                .env("GIT_CONFIG_NOSYSTEM", "1").env("GIT_CONFIG_GLOBAL", "NUL")
                .env("GIT_TEMPLATE_DIR", &empty).env("GIT_TERMINAL_PROMPT", "0")
                .args(["-c", "core.autocrlf=false", "-c", "gc.auto=0"])
                .args(args);
            if let Some(index) = index { command.env("GIT_INDEX_FILE", index); }
            let output = command.output().unwrap();
            assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
            String::from_utf8(output.stdout).unwrap()
        };
        git(&repo, &["init", "-q", "--object-format=sha1"], None);
        fs::create_dir(repo.join("src")).unwrap();
        fs::write(repo.join("src/a.txt"), b"first fixture\n").unwrap();
        fs::write(repo.join("src/c.txt"), b"second fixture\n").unwrap();
        git(&repo, &["add", "--", "src/a.txt", "src/c.txt"], None);
        let scratch = fixture.0.join("reviewed-index");
        for version in ["2", "3", "4"] {
            git(&repo, &["update-index", "--index-version", version], None);
            git(&repo, &["write-tree"], None);
            let mut index = fs::read(repo.join(".git/index")).unwrap();
            // Git can normalize v3 to v2 when there are no extended flags.
            // Both versions use identical entries for this fixture.
            if version == "3" && index[4..8] == 2u32.to_be_bytes() {
                index[4..8].copy_from_slice(&3u32.to_be_bytes());
                let end = index.len() - 20;
                let checksum = digest(&SHA1_FOR_LEGACY_USE_ONLY, &index[..end]);
                index[end..].copy_from_slice(checksum.as_ref());
            }
            assert_eq!(u32::from_be_bytes(index[4..8].try_into().unwrap()), version.parse::<u32>().unwrap());
            assert!(index.windows(4).any(|bytes| bytes == b"TREE"));
            let mut before = Inventory::default();
            before.index_mode(&index, false).unwrap();
            let first = before.index_blobs["src/a.txt"];
            let second = before.index_blobs["src/c.txt"];
            for (path, old, new) in [
                ("src/a.txt", Some(first), Some(second)),
                ("src/a.txt", Some(first), None),
                ("src/b.txt", None, Some(first)),
            ] {
                let planned = plan_reviewed_index_change(&index, path, old, new).unwrap();
                fs::write(&scratch, &planned).unwrap();
                let lines = git(&repo, &["ls-files", "--stage"], Some(&scratch));
                let mut expected = before.index_blobs.clone();
                match new { Some(entry) => { expected.insert(path.to_owned(), entry); }, None => { expected.remove(path); } }
                let expected_lines: Vec<_> = expected.iter().map(|(name, (mode, oid))| {
                    let hash = oid.iter().map(|byte| format!("{byte:02x}")).collect::<String>();
                    format!("{mode:06o} {hash} 0\t{name}")
                }).collect();
                let mut actual: Vec<_> = lines.lines().map(str::to_owned).collect();
                actual.sort();
                let mut expected_lines = expected_lines;
                expected_lines.sort();
                assert_eq!(actual, expected_lines);
            }
        }
    }
    fn fixture(names: &[&str]) -> Vec<u8> {
        let mut b = b"DIRC\0\0\0\x02".to_vec();
        b.extend_from_slice(&(names.len() as u32).to_be_bytes());
        for name in names {
            let start = b.len();
            b.extend_from_slice(&[7; 24]);
            b.extend_from_slice(&0o100644u32.to_be_bytes());
            b.extend_from_slice(&[7; 12]);
            b.extend_from_slice(&[1; 20]);
            b.extend_from_slice(&(name.len() as u16).to_be_bytes());
            b.extend_from_slice(name.as_bytes());
            b.push(0);
            while (b.len() - start) % 8 != 0 {
                b.push(0);
            }
        }
        let sum = digest(&SHA1_FOR_LEGACY_USE_ONLY, &b);
        b.extend_from_slice(sum.as_ref());
        b
    }
    fn plan(b: &[u8], name: &str) -> Result<Vec<u8>> {
        plan_unstage_v2(b, name, (0o100644, [1; 20]), (0o100755, [2; 20]))
    }
    #[::core::prelude::v1::test]
    fn changes_only_selected_entry_and_recomputes_checksum() {
        let b = fixture(&["a.txt", "b.txt"]);
        let out = plan(&b, "b.txt").unwrap();
        let second = 12 + (62usize + 5 + 1).next_multiple_of(8);
        assert_eq!(&out[..second], &b[..second]);
        assert_eq!(&out[second..second + 24], &[0; 24]);
        assert_eq!(&out[second + 24..second + 28], &0o100755u32.to_be_bytes());
        assert_eq!(&out[second + 40..second + 60], &[2; 20]);
        assert_eq!(
            &out[out.len() - 20..],
            digest(&SHA1_FOR_LEGACY_USE_ONLY, &out[..out.len() - 20]).as_ref()
        );
        assert!(Inventory::default().index_mode(&out, false).is_ok());
    }
    #[::core::prelude::v1::test]
    fn discards_bounded_tree_cache_and_preserves_entries() {
        let b = fixture(&["a.txt", "b.txt"]);
        let baseline = plan(&b, "b.txt").unwrap();
        let mut cached = b[..b.len() - 20].to_vec();
        cached.extend_from_slice(b"TREE\0\0\0\x03abc");
        let sum = digest(&SHA1_FOR_LEGACY_USE_ONLY, &cached);
        cached.extend_from_slice(sum.as_ref());
        assert_eq!(plan(&cached, "b.txt").unwrap(), baseline);
    }
    #[::core::prelude::v1::test]
    fn previews_v3_and_prefix_compressed_v4_entries() {
        let mut v3 = fixture(&["a.txt", "b.txt"]);
        v3[4..8].copy_from_slice(&3u32.to_be_bytes());
        let end = v3.len() - 20;
        let sum = digest(&SHA1_FOR_LEGACY_USE_ONLY, &v3[..end]);
        v3[end..].copy_from_slice(sum.as_ref());
        assert!(plan(&v3, "b.txt").is_ok());

        let mut v4 = b"DIRC\0\0\0\x04".to_vec();
        v4.extend_from_slice(&2u32.to_be_bytes());
        for (name, encoded) in [("src/a.txt", b"\0src/a.txt\0".as_slice()),
                                ("src/b.txt", b"\x05b.txt\0".as_slice())] {
            v4.extend_from_slice(&[7; 24]);
            v4.extend_from_slice(&0o100644u32.to_be_bytes());
            v4.extend_from_slice(&[7; 12]);
            v4.extend_from_slice(&[1; 20]);
            v4.extend_from_slice(&(name.len() as u16).to_be_bytes());
            v4.extend_from_slice(encoded);
        }
        let sum = digest(&SHA1_FOR_LEGACY_USE_ONLY, &v4);
        v4.extend_from_slice(sum.as_ref());
        let entry = Some((0o100644, [1; 20]));
        let long = format!("src/a{}", "x".repeat(150));
        let expanded = plan_reviewed_index_change(&v4, &long, None, entry).unwrap();
        let restored = plan_reviewed_index_change(&expanded, &long, entry, None).unwrap();
        let removed = plan_reviewed_index_change(&restored, "src/a.txt", entry, None).unwrap();
        let mut check = Inventory::default();
        check.index_mode(&removed, false).unwrap();
        assert_eq!(check.index_blobs.len(), 1);
        assert_eq!(check.index_blobs.get("src/b.txt").copied(), entry);
        let output = plan(&v4, "src/b.txt").unwrap();
        assert!(Inventory::default().index_mode(&output, false).is_ok());
        assert_eq!(&output[4..8], &4u32.to_be_bytes());
        let second = 12 + 62 + 1 + "src/a.txt".len() + 1;
        assert_eq!(&output[second + 40..second + 60], &[2; 20]);
    }
    #[::core::prelude::v1::test]
    fn adds_and_removes_entries_without_changing_siblings() {
        let entry = Some((0o100644, [1; 20]));
        for name in ["a", "c", "z"] {
            let original = fixture(&["b", "d"]);
            let inserted = plan_reviewed_index_change(&original, name, None, entry).unwrap();
            assert_eq!(plan_reviewed_index_change(&inserted, name, entry, None).unwrap(), original);
        }
        let index = fixture(&["dir/file", "other"]);
        for name in ["dir", "DIR/new", "other/file", "other"] {
            assert!(plan_reviewed_index_change(&index, name, None, entry).is_err());
        }
    }
    #[::core::prelude::v1::test]
    fn v4_multibyte_prefix_removal_and_invalid_offsets() {
        let first = format!("{}x", "a".repeat(130));
        let mut v4 = b"DIRC\0\0\0\x04".to_vec();
        v4.extend_from_slice(&2u32.to_be_bytes());
        for (name, encoded) in [(first.as_str(), [vec![0], first.as_bytes().to_vec(), vec![0]].concat()),
                                ("aab", vec![0x80, 0x01, b'b', 0])] {
            v4.extend_from_slice(&[7; 24]);
            v4.extend_from_slice(&0o100644u32.to_be_bytes());
            v4.extend_from_slice(&[7; 12]);
            v4.extend_from_slice(&[1; 20]);
            v4.extend_from_slice(&(name.len() as u16).to_be_bytes());
            v4.extend_from_slice(&encoded);
        }
        let sum = digest(&SHA1_FOR_LEGACY_USE_ONLY, &v4);
        v4.extend_from_slice(sum.as_ref());
        assert!(plan(&v4, "aab").is_ok());
        // 130 bytes plus the terminal x was 131; 132 cannot be removed.
        let second = 12 + 62 + 1 + first.len() + 1;
        v4[second + 63] = 4;
        let end = v4.len() - 20;
        let sum = digest(&SHA1_FOR_LEGACY_USE_ONLY, &v4[..end]);
        v4[end..].copy_from_slice(sum.as_ref());
        assert!(plan(&v4, "aab").is_err());
    }
    #[::core::prelude::v1::test]
    fn rejects_unsafe_stale_and_unsupported_inputs() {
        let b = fixture(&["a.txt"]);
        assert!(plan(&b, "../a.txt").is_err());
        assert!(plan(&b, "missing").is_err());
        assert!(plan_unstage_v2(&b, "a.txt", (0o100644, [3; 20]), (0o100644, [2; 20])).is_err());
        assert!(plan_unstage_v2(&b, "a.txt", (0o100644, [1; 20]), (0o100644, [1; 20])).is_err());
        assert!(plan(&fixture(&["A.txt", "a.txt"]), "a.txt").is_err());
        assert!(plan(&fixture(&["b.txt", "a.txt"]), "a.txt").is_err());
        assert!(plan(&fixture(&[".env"]), ".env").is_err());
        let mut corrupt = b.clone();
        corrupt[12] ^= 1;
        assert!(plan(&corrupt, "a.txt").is_err());
        let mut extension = b[..b.len() - 20].to_vec();
        extension.extend_from_slice(b"TREE\0\0\0\0");
        let sum = digest(&SHA1_FOR_LEGACY_USE_ONLY, &extension);
        extension.extend_from_slice(sum.as_ref());
        assert!(plan(&extension, "a.txt").is_ok());
        let mut bad = b[..b.len() - 20].to_vec();
        bad.extend_from_slice(b"TREE\0\0\0\x02x");
        let sum = digest(&SHA1_FOR_LEGACY_USE_ONLY, &bad);
        bad.extend_from_slice(sum.as_ref());
        assert!(plan(&bad, "a.txt").is_err());
        let mut other = b[..b.len() - 20].to_vec();
        other.extend_from_slice(b"UNTR\0\0\0\0");
        let sum = digest(&SHA1_FOR_LEGACY_USE_ONLY, &other);
        other.extend_from_slice(sum.as_ref());
        assert!(plan(&other, "a.txt").is_err());
        let mut duplicate = b[..b.len() - 20].to_vec();
        duplicate.extend_from_slice(b"TREE\0\0\0\0TREE\0\0\0\0");
        let sum = digest(&SHA1_FOR_LEGACY_USE_ONLY, &duplicate);
        duplicate.extend_from_slice(sum.as_ref());
        assert!(plan(&duplicate, "a.txt").is_err());
        let mut flags = b[..b.len() - 20].to_vec();
        flags[12 + 60] |= 0x80;
        let sum = digest(&SHA1_FOR_LEGACY_USE_ONLY, &flags);
        flags.extend_from_slice(sum.as_ref());
        assert!(plan(&flags, "a.txt").is_err());
    }
}
