//! Bounded decoding of indexed SHA-1 Git pack objects.
use crate::git_pack_index::PackIndex;

const LIMIT: usize = 16 * 1024 * 1024;
const MAX_DEPTH: usize = 64;

fn byte(data: &[u8], pos: &mut usize) -> Option<u8> {
    let b = *data.get(*pos)?;
    *pos = pos.checked_add(1)?;
    Some(b)
}

fn varint(data: &[u8], pos: &mut usize) -> Option<usize> {
    let mut n = 0usize;
    let mut shift = 0u32;
    loop {
        let b = byte(data, pos)?;
        let part = (b & 127) as usize;
        if shift >= usize::BITS || part > (usize::MAX >> shift) { return None; }
        n |= part << shift;
        if b & 128 == 0 { return Some(n); }
        shift = shift.checked_add(7)?;
    }
}

fn apply_delta(base: &[u8], delta: &[u8], max: usize, budget: &mut usize, current: &impl Fn() -> bool) -> Option<Vec<u8>> {
    let mut p = 0;
    if varint(delta, &mut p)? != base.len() { return None; }
    let size = varint(delta, &mut p)?;
    if size > max { return None; }
    *budget = budget.checked_sub(size)?;
    let mut out = Vec::new();
    out.try_reserve_exact(size).ok()?;
    while p < delta.len() {
        if !current() { return None; }
        let op = byte(delta, &mut p)?;
        if op & 128 != 0 {
            let mut offset = 0usize;
            let mut len = 0usize;
            for i in 0..4 { if op & (1 << i) != 0 { offset |= (byte(delta, &mut p)? as usize) << (i * 8); } }
            for i in 0..3 { if op & (0x10 << i) != 0 { len |= (byte(delta, &mut p)? as usize) << (i * 8); } }
            if len == 0 { len = 0x10000; }
            let end = offset.checked_add(len)?;
            if out.len().checked_add(len)? > size { return None; }
            out.extend_from_slice(base.get(offset..end)?);
        } else {
            let len = op as usize;
            if len == 0 || out.len().checked_add(len)? > size { return None; }
            let end = p.checked_add(len)?;
            out.extend_from_slice(delta.get(p..end)?);
            p = end;
        }
    }
    (out.len() == size).then_some(out)
}

/// Decode and authenticate a commit or tree, including bounded delta chains.
pub fn decode(pack: &[u8], index: &PackIndex, id: &[u8; 20], max: usize, sha1: impl Fn(&[u8]) -> [u8; 20]) -> Option<(String, Vec<u8>)> {
    decode_kind(pack, index, id, max, &sha1, false, &|| true)
}

/// Decode an authenticated blob, including bounded offset/reference delta chains.
/// The index must have been parsed against these exact pack bytes. Other object
/// types are rejected and no text or path interpretation is performed.
pub fn decode_blob(pack: &[u8], index: &PackIndex, id: &[u8; 20], max: usize, sha1: impl Fn(&[u8]) -> [u8; 20]) -> Option<Vec<u8>> {
    decode_blob_checked(pack,index,id,max,sha1,||true)
}

/// As decode_blob, but aborts between bounded decode and delta steps when
/// the caller's deadline or ownership predicate is no longer current.
pub fn decode_blob_checked(pack: &[u8], index: &PackIndex, id: &[u8;20], max: usize,
    sha1: impl Fn(&[u8]) -> [u8;20], current: impl Fn() -> bool) -> Option<Vec<u8>> {
    let (kind, data) = decode_kind(pack, index, id, max, &sha1, true, &current)?;
    (kind == "blob").then_some(data)
}

fn decode_kind(pack: &[u8], index: &PackIndex, id: &[u8; 20], max: usize, sha1: &impl Fn(&[u8]) -> [u8; 20], blob: bool, current: &impl Fn() -> bool) -> Option<(String, Vec<u8>)> {
    if max > LIMIT { return None; }
    fn resolve(pack: &[u8], index: &PackIndex, offset: usize, max: usize, sha1: &impl Fn(&[u8]) -> [u8; 20], seen: &mut Vec<usize>, budget: &mut usize, blob: bool, current: &impl Fn() -> bool) -> Option<(String, Vec<u8>)> {
        if !current() { return None; }
        if seen.len() >= MAX_DEPTH || seen.contains(&offset) { return None; }
        seen.push(offset);
        let (expected, end) = index.entry(offset)?;
        if end > pack.len().checked_sub(20)? || offset >= end { return None; }
        let entry = pack.get(offset..end)?;
        let mut p = 0;
        let first = byte(entry, &mut p)?;
        let kind = (first >> 4) & 7;
        let mut size = (first & 15) as usize;
        let mut shift = 4u32;
        let mut b = first;
        while b & 128 != 0 {
            b = byte(entry, &mut p)?;
            let part = (b & 127) as usize;
            if shift >= usize::BITS || part > (usize::MAX >> shift) { return None; }
            size |= part << shift;
            shift = shift.checked_add(7)?;
        }
        if size > LIMIT || ((kind == 1 || kind == 2 || kind == 3) && size > max) { return None; }
        *budget = budget.checked_sub(size)?;
        let base = match kind {
            1 | 2 if !blob => None,
            3 if blob => None,
            6 => {
                let mut c = byte(entry, &mut p)?;
                let mut distance = (c & 127) as usize;
                while c & 128 != 0 {
                    c = byte(entry, &mut p)?;
                    distance = distance.checked_add(1)?.checked_mul(128)?.checked_add((c & 127) as usize)?;
                }
                if distance == 0 { return None; }
                Some(offset.checked_sub(distance)?)
            }
            7 => {
                let end_id = p.checked_add(20)?;
                let base_id: &[u8; 20] = entry.get(p..end_id)?.try_into().ok()?;
                p = end_id;
                Some(index.offset(base_id)?)
            }
            _ => return None,
        };
        let raw = crate::bounded_compression::decode_zlib(entry.get(p..)?, size)?;
        if raw.len() != size || !current() { return None; }
        let (name, data) = if let Some(base_offset) = base {
            let (name, data) = resolve(pack, index, base_offset, max, sha1, seen, budget, blob, current)?;
            (name, apply_delta(&data, &raw, max, budget, current)?)
        } else {
            if size > max { return None; }
            ((match kind { 1 => "commit", 2 => "tree", 3 => "blob", _ => return None }).to_string(), raw)
        };
        let mut typed = format!("{} {}\0", name, data.len()).into_bytes();
        typed.extend_from_slice(&data);
        if !current() || sha1(&typed) != expected || !current() { return None; }
        seen.pop();
        Some((name, data))
    }
    let mut budget = LIMIT;
    resolve(pack, index, index.offset(id)?, max, sha1, &mut Vec::new(), &mut budget, blob, current)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn test_delta(base: &[u8], delta: &[u8], max: usize) -> Option<Vec<u8>> {
        apply_delta(base, delta, max, &mut LIMIT.to_owned(), &|| true)
    }
    #[test]
    fn delta_copy_insert_and_bounds() {
        assert_eq!(test_delta(b"hello", &[5, 6, 0x90, 5, 1, b'!'], 6).as_deref(), Some(b"hello!".as_slice()));
        assert!(test_delta(b"hello", &[5, 6, 0x90, 6], 6).is_none());
        assert!(test_delta(b"hello", &[4, 1, 1, b'x'], 6).is_none());
        assert!(test_delta(b"hello", &[5, 1, 0], 6).is_none());
        assert!(test_delta(b"hello", &[5, 2, 1, b'x'], 6).is_none());
        assert!(test_delta(b"hello", &[5, 6, 0x90, 5, 1, b'!'], 5).is_none());
        assert!(varint(&[0xff; 20], &mut 0).is_none());
        let mut budget = 5;
        assert!(apply_delta(b"hello", &[5, 6, 0x90, 5, 1, b'!'], 6, &mut budget, &|| true).is_none());
    }
}

#[cfg(test)]
mod pack_tests {
    use super::*;
    use std::io::Write;
    fn hash(data: &[u8]) -> [u8; 20] {
        let mut out = [0u8; 20];
        for (i, b) in data.iter().enumerate() { out[i % 20] = out[i % 20].wrapping_mul(31).wrapping_add(*b); }
        out
    }
    fn fixture() -> (Vec<u8>, Vec<u8>, [u8;20]) {
        let content = b"tree data";
        let id = hash(b"tree 9\0tree data");
        let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(content).unwrap();
        let mut entry = vec![0x29]; entry.extend(encoder.finish().unwrap());
        let mut pack = b"PACK\0\0\0\x02\0\0\0\x01".to_vec(); pack.extend(&entry);
        let sum = hash(&pack); pack.extend(sum);
        let mut idx = b"\xfftOc\0\0\0\x02".to_vec();
        for i in 0..256 { idx.extend_from_slice(&(u32::from(i >= id[0] as usize)).to_be_bytes()); }
        idx.extend(id); let mut crc = flate2::Crc::new(); crc.update(&entry); idx.extend(crc.sum().to_be_bytes());
        idx.extend(12u32.to_be_bytes()); idx.extend(sum); let digest = hash(&idx); idx.extend(digest);
        (pack, idx, id)
    }
    #[test]
    fn indexed_tree_and_digest_verification() {
        let (pack, idx, id) = fixture();
        let index = PackIndex::parse(&idx, &pack, hash).unwrap();
        assert_eq!(decode(&pack, &index, &id, 9, hash), Some(("tree".into(), b"tree data".to_vec())));
        assert!(decode(&pack, &index, &id, 8, hash).is_none());
        assert!(decode(&pack, &index, &id, 9, |_| [0;20]).is_none());
        let mut corrupted = pack.clone(); corrupted[13] ^= 1;
        assert!(decode(&corrupted, &index, &id, 9, hash).is_none());
    }
}

#[cfg(test)]
mod delta_pack_tests {
    use super::*;
    use std::io::Write;

    fn hash(data: &[u8]) -> [u8; 20] {
        let mut out = [0u8; 20];
        for (i, b) in data.iter().enumerate() { out[i % 20] = out[i % 20].wrapping_mul(31).wrapping_add(*b); }
        out
    }
    fn compressed(data: &[u8]) -> Vec<u8> {
        let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        encoder.write_all(data).unwrap();
        encoder.finish().unwrap()
    }
    fn make_pack(entries: Vec<([u8; 20], Vec<u8>)>) -> (Vec<u8>, Vec<u8>) {
        let mut pack = b"PACK\0\0\0\x02".to_vec();
        pack.extend((entries.len() as u32).to_be_bytes());
        let mut records = Vec::new();
        for (id, entry) in entries {
            let offset = pack.len() as u32;
            let mut crc = flate2::Crc::new(); crc.update(&entry);
            records.push((id, offset, crc.sum()));
            pack.extend(entry);
        }
        let pack_sum = hash(&pack); pack.extend(pack_sum);
        records.sort_unstable_by_key(|r| r.0);
        let mut idx = b"\xfftOc\0\0\0\x02".to_vec();
        for i in 0..256 { idx.extend((records.iter().filter(|r| r.0[0] as usize <= i).count() as u32).to_be_bytes()); }
        for r in &records { idx.extend(r.0); }
        for r in &records { idx.extend(r.2.to_be_bytes()); }
        for r in &records { idx.extend(r.1.to_be_bytes()); }
        idx.extend(pack_sum); let idx_sum = hash(&idx); idx.extend(idx_sum);
        (pack, idx)
    }
    fn base_entry() -> Vec<u8> {
        let mut entry = vec![0x23]; entry.extend(compressed(b"abc")); entry
    }
    fn delta_entry(kind: u8, reference: &[u8]) -> Vec<u8> {
        let mut entry = vec![(kind << 4) | 6];
        entry.extend(reference); entry.extend(compressed(&[3, 4, 0x90, 3, 1, b'!'])); entry
    }
    #[test]
    fn resolves_offset_and_reference_deltas() {
        let base_id = hash(b"tree 3\0abc");
        let target_id = hash(b"tree 4\0abc!");
        let base = base_entry();
        assert!(base.len() < 128);
        for delta in [delta_entry(6, &[base.len() as u8]), delta_entry(7, &base_id)] {
            let (pack, idx) = make_pack(vec![(base_id, base.clone()), (target_id, delta)]);
            let index = PackIndex::parse(&idx, &pack, hash).unwrap();
            assert_eq!(decode(&pack, &index, &target_id, 4, hash), Some(("tree".into(), b"abc!".to_vec())));
            assert!(decode(&pack, &index, &target_id, 3, hash).is_none());
        }
    }
    #[test]
    fn blob_objects_and_deltas_keep_type_identity_and_bounds() {
        let base_id = hash(b"blob 3\0abc");
        let target_id = hash(b"blob 4\0abc!");
        let mut base = vec![0x33]; base.extend(compressed(b"abc"));
        for delta in [delta_entry(6, &[base.len() as u8]), delta_entry(7, &base_id)] {
            let (pack, idx) = make_pack(vec![(base_id, base.clone()), (target_id, delta)]);
            let index = PackIndex::parse(&idx, &pack, hash).unwrap();
            assert_eq!(decode_blob(&pack, &index, &base_id, 3, hash).as_deref(), Some(b"abc".as_slice()));
            assert_eq!(decode_blob(&pack, &index, &target_id, 4, hash).as_deref(), Some(b"abc!".as_slice()));
            assert!(decode_blob(&pack, &index, &target_id, 3, hash).is_none());
            assert!(decode_blob(&pack, &index, &target_id, 4, |_| [0;20]).is_none());
            assert!(decode(&pack, &index, &target_id, 4, hash).is_none());
            assert!(decode_blob_checked(&pack, &index, &target_id, 4, hash, || false).is_none());
            let mut corrupt = pack.clone(); corrupt[13] ^= 1;
            assert!(decode_blob(&corrupt, &index, &target_id, 4, hash).is_none());
        }
        let tree_id = hash(b"tree 3\0abc");
        let (pack, idx) = make_pack(vec![(tree_id, base_entry())]);
        let index = PackIndex::parse(&idx, &pack, hash).unwrap();
        assert!(decode_blob(&pack, &index, &tree_id, 3, hash).is_none());
        assert!(decode_blob(&pack, &index, &tree_id, LIMIT + 1, hash).is_none());
    }

    #[test]
    fn rejects_missing_and_cyclic_bases() {
        let target_id = hash(b"tree 4\0abc!");
        let missing = [0x42; 20];
        for reference in [missing, target_id] {
            let (pack, idx) = make_pack(vec![(target_id, delta_entry(7, &reference))]);
            let index = PackIndex::parse(&idx, &pack, hash).unwrap();
            assert!(decode(&pack, &index, &target_id, 4, hash).is_none());
            assert!(decode_blob_checked(&pack, &index, &target_id, 4, hash, || false).is_none());
        }
        let (pack, idx) = make_pack(vec![(target_id, delta_entry(6, &[1]))]);
        let index = PackIndex::parse(&idx, &pack, hash).unwrap();
        assert!(decode(&pack, &index, &target_id, 4, hash).is_none());
    }
}
