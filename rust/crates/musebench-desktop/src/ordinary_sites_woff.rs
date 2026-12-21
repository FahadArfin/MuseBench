//! Bounded WOFF 1 container validation. No file or network access.
use flate2::{Decompress, FlushDecompress, Status};

const LIMIT: usize = 16 * 1024 * 1024;
const MAX_TABLES: usize = 256;

fn u16_at(data: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_be_bytes(
        data.get(offset..offset.checked_add(2)?)?.try_into().ok()?,
    ))
}
fn u32_at(data: &[u8], offset: usize) -> Option<usize> {
    usize::try_from(u32::from_be_bytes(
        data.get(offset..offset.checked_add(4)?)?.try_into().ok()?,
    ))
    .ok()
}
fn padded(n: usize) -> Option<usize> {
    n.checked_add(3).map(|v| v & !3)
}
fn inflate(data: &[u8], size: usize) -> Option<Vec<u8>> {
    if size == 0 || size > LIMIT {
        return None;
    }
    let mut out = vec![0u8; size.checked_add(1)?];
    let mut decoder = Decompress::new(true);
    let status = decoder
        .decompress(data, &mut out, FlushDecompress::Finish)
        .ok()?;
    if status != Status::StreamEnd
        || decoder.total_in() != data.len() as u64
        || decoder.total_out() != size as u64
    {
        return None;
    }
    out.truncate(size);
    Some(out)
}
fn checksum(data: &[u8], head: bool) -> u32 {
    let mut total = 0u32;
    for (i, chunk) in data.chunks(4).enumerate() {
        let mut word = [0u8; 4];
        word[..chunk.len()].copy_from_slice(chunk);
        // OpenType defines the head table checksum with checkSumAdjustment zero.
        if head && i == 2 {
            word = [0; 4];
        }
        total = total.wrapping_add(u32::from_be_bytes(word));
    }
    total
}

fn validate(bytes: &[u8]) -> Option<()> {
    if bytes.len() < 44 || bytes.len() > LIMIT || bytes.get(..4)? != b"wOFF" {
        return None;
    }
    let flavor = bytes.get(4..8)?;
    if flavor != [0, 1, 0, 0] && flavor != b"OTTO" && flavor != b"true" {
        return None;
    }
    if u32_at(bytes, 8)? != bytes.len() || u16_at(bytes, 14)? != 0 {
        return None;
    }
    let count = usize::from(u16_at(bytes, 12)?);
    if count == 0 || count > MAX_TABLES {
        return None;
    }
    let directory = 44usize.checked_add(count.checked_mul(20)?)?;
    if directory > bytes.len() {
        return None;
    }
    let sfnt_size = u32_at(bytes, 16)?;
    if sfnt_size > LIMIT {
        return None;
    }
    let meta = (u32_at(bytes, 24)?, u32_at(bytes, 28)?, u32_at(bytes, 32)?);
    let private = (u32_at(bytes, 36)?, u32_at(bytes, 40)?);
    if (meta.0 == 0) != (meta.1 == 0)
        || (meta.0 == 0) != (meta.2 == 0)
        || (private.0 == 0) != (private.1 == 0)
    {
        return None;
    }
    let mut ranges = vec![(0usize, directory)];
    let mut expanded = 12usize.checked_add(count.checked_mul(16)?)?;
    let mut records = Vec::with_capacity(count);
    let mut last_tag = None;
    for i in 0..count {
        let at = 44 + i * 20;
        let tag: [u8; 4] = bytes.get(at..at + 4)?.try_into().ok()?;
        if last_tag.is_some_and(|old| old >= tag) {
            return None;
        }
        last_tag = Some(tag);
        let offset = u32_at(bytes, at + 4)?;
        let compressed = u32_at(bytes, at + 8)?;
        let original = u32_at(bytes, at + 12)?;
        let expected = u32::try_from(u32_at(bytes, at + 16)?).ok()?;
        if offset % 4 != 0 || compressed == 0 || original == 0 || compressed > original {
            return None;
        }
        let end = offset.checked_add(padded(compressed)?)?;
        if end > bytes.len() {
            return None;
        }
        expanded = expanded.checked_add(padded(original)?)?;
        if expanded > LIMIT {
            return None;
        }
        ranges.push((offset, end));
        records.push((tag, offset, compressed, original, expected));
    }
    if expanded != sfnt_size {
        return None;
    }
    for (offset, len) in [(meta.0, meta.1), private] {
        if offset != 0 {
            if offset % 4 != 0 || offset.checked_add(len)? > bytes.len() {
                return None;
            }
            ranges.push((offset, offset + len));
        }
    }
    ranges.sort_unstable();
    if ranges.windows(2).any(|w| w[0].1 > w[1].0) {
        return None;
    }
    if meta.0 != 0 {
        if expanded.checked_add(meta.2)? > LIMIT {
            return None;
        }
        let _ = inflate(bytes.get(meta.0..meta.0.checked_add(meta.1)?)?, meta.2)?;
    }
    // Rebuild a bounded SFNT and require the established parser to accept it.
    let mut sfnt = vec![0u8; sfnt_size];
    sfnt[..4].copy_from_slice(flavor);
    sfnt[4..6].copy_from_slice(&(count as u16).to_be_bytes());
    let power = 1usize << (usize::BITS - 1 - count.leading_zeros());
    let selector = power.trailing_zeros() as u16;
    sfnt[6..8].copy_from_slice(&((power * 16) as u16).to_be_bytes());
    sfnt[8..10].copy_from_slice(&selector.to_be_bytes());
    sfnt[10..12].copy_from_slice(&(((count - power) * 16) as u16).to_be_bytes());
    let mut cursor = 12 + count * 16;
    for (i, (tag, offset, compressed, original, expected)) in records.into_iter().enumerate() {
        let raw = bytes.get(offset..offset.checked_add(compressed)?)?;
        let decoded = if compressed < original {
            inflate(raw, original)?
        } else {
            raw.to_vec()
        };
        if checksum(&decoded, &tag == b"head") != expected {
            return None;
        }
        let entry = 12 + i * 16;
        sfnt[entry..entry + 4].copy_from_slice(&tag);
        sfnt[entry + 4..entry + 8].copy_from_slice(&expected.to_be_bytes());
        sfnt[entry + 8..entry + 12].copy_from_slice(&(cursor as u32).to_be_bytes());
        sfnt[entry + 12..entry + 16].copy_from_slice(&(original as u32).to_be_bytes());
        sfnt.get_mut(cursor..cursor.checked_add(original)?)?
            .copy_from_slice(&decoded);
        cursor = cursor.checked_add(padded(original)?)?;
    }
    if cursor != sfnt_size || ttf_parser::Face::parse(&sfnt, 0).is_err() {
        return None;
    }
    Some(())
}

pub(super) fn admitted(bytes: &[u8]) -> bool {
    validate(bytes).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    fn sample() -> Vec<u8> {
        // Synthetic minimal tables accepted by the SFNT parser, with one
        // genuinely compressed WOFF table; no font files are read.
        let mut head = vec![0u8; 54];
        head[18..20].copy_from_slice(&1000u16.to_be_bytes());
        let hhea = vec![0u8; 36];
        let maxp = vec![0, 0, 0x50, 0, 0, 1];
        let mut out = vec![0u8; 104];
        out[..4].copy_from_slice(b"wOFF");
        out[4..8].copy_from_slice(&[0, 1, 0, 0]);
        out[12..14].copy_from_slice(&3u16.to_be_bytes());
        let tables = [(*b"head", head), (*b"hhea", hhea), (*b"maxp", maxp)];
        let size = 12 + 3 * 16 + 56 + 36 + 8;
        out[16..20].copy_from_slice(&(size as u32).to_be_bytes());
        for (i, (tag, raw)) in tables.into_iter().enumerate() {
            let mut encoder =
                flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
            encoder.write_all(&raw).unwrap();
            let encoded = encoder.finish().unwrap();
            let payload = if encoded.len() < raw.len() {
                encoded
            } else {
                raw.clone()
            };
            let at = 44 + i * 20;
            let offset = out.len();
            out[at..at + 4].copy_from_slice(&tag);
            out[at + 4..at + 8].copy_from_slice(&(offset as u32).to_be_bytes());
            out[at + 8..at + 12].copy_from_slice(&(payload.len() as u32).to_be_bytes());
            out[at + 12..at + 16].copy_from_slice(&(raw.len() as u32).to_be_bytes());
            out[at + 16..at + 20].copy_from_slice(&checksum(&raw, &tag == b"head").to_be_bytes());
            out.extend_from_slice(&payload);
            out.resize(padded(out.len()).unwrap(), 0);
        }
        let len = out.len() as u32;
        out[8..12].copy_from_slice(&len.to_be_bytes());
        out
    }
    #[::core::prelude::v1::test]
    fn accepts_bounded_woff_and_rejects_overlaps_and_corruption() {
        let font = sample();
        assert!(admitted(&font));
        let mut bad = font.clone();
        bad[68..72].copy_from_slice(&104u32.to_be_bytes());
        assert!(!admitted(&bad));
        let mut bad = font.clone();
        bad[16..20].copy_from_slice(&u32::MAX.to_be_bytes());
        assert!(!admitted(&bad));
        let mut bad = font.clone();
        bad[60] ^= 1;
        assert!(!admitted(&bad));
        let mut bad = font;
        bad[24..28].copy_from_slice(&104u32.to_be_bytes());
        bad[28..32].copy_from_slice(&4u32.to_be_bytes());
        bad[32..36].copy_from_slice(&8u32.to_be_bytes());
        assert!(!admitted(&bad));
    }
}
