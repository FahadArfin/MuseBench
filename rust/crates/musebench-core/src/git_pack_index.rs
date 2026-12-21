//! Bounded inventory for SHA-1 Git pack index version 2 files.
use flate2::Crc;

const LIMIT: usize = 16 * 1024 * 1024;
const MAX_RECORDS: usize = 65_536;

pub struct PackIndex {
    by_id: Vec<([u8; 20], usize)>,
    by_offset: Vec<(usize, [u8; 20], usize)>,
}

fn be32(bytes: &[u8]) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.try_into().ok()?))
}

impl PackIndex {
    pub fn parse(idx: &[u8], pack: &[u8], sha1: impl Fn(&[u8]) -> [u8; 20]) -> Option<Self> {
        if idx.len().checked_add(pack.len())? > LIMIT || idx.len() < 8 + 1024 + 40 || pack.len() < 32 {
            return None;
        }
        if &idx[..8] != b"\xfftOc\0\0\0\x02" || &pack[..4] != b"PACK" || be32(&pack[4..8])? != 2 {
            return None;
        }
        let n = be32(&idx[8 + 255 * 4..8 + 256 * 4])? as usize;
        if n > MAX_RECORDS || be32(&pack[8..12])? as usize != n { return None; }
        let expected = (8usize + 1024 + 40).checked_add(n.checked_mul(28)?)?;
        if idx.len() != expected { return None; } // Excludes the optional large-offset table.
        let names = 8 + 1024;
        let crcs = names + n * 20;
        let offsets = crcs + n * 4;
        let trailer = offsets + n * 4;
        if sha1(&idx[..idx.len() - 20]) != idx[idx.len() - 20..] ||
            sha1(&pack[..pack.len() - 20]) != pack[pack.len() - 20..] ||
            idx[trailer..trailer + 20] != pack[pack.len() - 20..] { return None; }
        let mut by_id = Vec::with_capacity(n);
        let mut by_offset = Vec::with_capacity(n);
        let mut counts = [0usize; 256];
        for i in 0..n {
            let id: [u8; 20] = idx[names + i * 20..names + (i + 1) * 20].try_into().ok()?;
            if by_id.last().is_some_and(|(prev, _)| prev >= &id) { return None; }
            counts[id[0] as usize] += 1;
            let raw = be32(&idx[offsets + i * 4..offsets + (i + 1) * 4])?;
            if raw & 0x8000_0000 != 0 { return None; }
            let offset = raw as usize;
            if offset < 12 || offset >= pack.len() - 20 { return None; }
            by_id.push((id, offset));
            by_offset.push((offset, id, i));
        }
        let mut sum = 0usize;
        for (i, count) in counts.iter().enumerate() {
            sum += count;
            if be32(&idx[8 + i * 4..12 + i * 4])? as usize != sum { return None; }
        }
        by_offset.sort_unstable_by_key(|e| e.0);
        if n > 0 && by_offset[0].0 != 12 { return None; }
        if n == 0 && pack.len() != 32 { return None; }
        let mut entries = Vec::with_capacity(n);
        for i in 0..n {
            let (start, id, ordinal) = by_offset[i];
            let end = by_offset.get(i + 1).map_or(pack.len() - 20, |e| e.0);
            if start >= end { return None; }
            let mut crc = Crc::new();
            crc.update(&pack[start..end]);
            if crc.sum() != be32(&idx[crcs + ordinal * 4..crcs + (ordinal + 1) * 4])? { return None; }
            entries.push((start, id, end));
        }
        Some(Self { by_id, by_offset: entries })
    }

    pub fn offset(&self, id: &[u8; 20]) -> Option<usize> {
        self.by_id.binary_search_by_key(id, |entry| entry.0).ok().map(|i| self.by_id[i].1)
    }
    pub fn entry(&self, offset: usize) -> Option<([u8; 20], usize)> {
        self.by_offset.binary_search_by_key(&offset, |entry| entry.0).ok().map(|i| (self.by_offset[i].1, self.by_offset[i].2))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // Deterministic test callback; production supplies the platform SHA-1 implementation.
    fn sha1(bytes: &[u8]) -> [u8; 20] {
        let mut out = [0u8; 20];
        for (i, byte) in bytes.iter().enumerate() {
            let slot = i % 20;
            out[slot] = out[slot].wrapping_mul(31).wrapping_add(*byte);
        }
        out
    }
    fn fixture() -> (Vec<u8>, Vec<u8>) {
        let mut pack = b"PACK\0\0\0\x02\0\0\0\x02".to_vec();
        pack.extend_from_slice(b"abcde");
        let digest = sha1(&pack); pack.extend_from_slice(&digest);
        let mut idx = b"\xfftOc\0\0\0\x02".to_vec();
        for i in 0..256 { idx.extend_from_slice(&(if i == 0 { 1u32 } else { 2u32 }).to_be_bytes()); }
        idx.extend_from_slice(&[0;20]); idx.extend_from_slice(&[1;20]);
        for bytes in [&b"abc"[..], &b"de"[..]] { let mut crc = Crc::new(); crc.update(bytes); idx.extend_from_slice(&crc.sum().to_be_bytes()); }
        idx.extend_from_slice(&12u32.to_be_bytes()); idx.extend_from_slice(&15u32.to_be_bytes());
        idx.extend_from_slice(&digest); let sum = sha1(&idx); idx.extend_from_slice(&sum);
        (idx, pack)
    }
    fn resign(idx: &mut [u8]) { let n = idx.len(); let digest = sha1(&idx[..n-20]); idx[n-20..].copy_from_slice(&digest); }
    #[test] fn inventories_and_rejects_corruption() {
        let (idx, pack) = fixture(); let parsed = PackIndex::parse(&idx, &pack, sha1).unwrap();
        assert_eq!(parsed.offset(&[1;20]), Some(15)); assert_eq!(parsed.entry(12), Some(([0;20], 15))); assert_eq!(parsed.entry(13), None);
        let mut bad = idx.clone(); bad[8] ^= 1; resign(&mut bad); assert!(PackIndex::parse(&bad, &pack, sha1).is_none());
        let mut bad = idx.clone(); bad[8+1024+40] ^= 1; resign(&mut bad); assert!(PackIndex::parse(&bad, &pack, sha1).is_none());
        let mut bad = idx.clone(); bad[8+1024+40+8] |= 0x80; resign(&mut bad); assert!(PackIndex::parse(&bad, &pack, sha1).is_none());
        let mut bad = pack.clone(); bad[12] ^= 1; assert!(PackIndex::parse(&idx, &bad, sha1).is_none());
        assert!(PackIndex::parse(&idx[..idx.len()-1], &pack, sha1).is_none());
    }
}
