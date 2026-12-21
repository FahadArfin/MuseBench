//! Admission of a single trusted font. Validate the container and size budgets
//! before adding the exact original bytes. This is not a font sanitizer.
use super::{sites_bundle, sites_edit, LocalSitesActor};
use std::collections::BTreeSet;

#[path = "ordinary_sites_woff.rs"]
mod woff;

const MAX_EXPANDED: usize = 16 * 1024 * 1024;

impl LocalSitesActor {
    pub(crate) fn font_destination(path: &str) -> bool {
        sites_bundle::asset_path(path)
            && matches!(
                sites_edit::mime(path),
                Some("font/ttf" | "font/otf" | "font/woff" | "font/woff2")
            )
    }

    pub(crate) fn font_admitted(path: &str, bytes: &[u8]) -> bool {
        if !Self::font_destination(path)
            || bytes.is_empty()
            || bytes.len() > sites_bundle::FILE_LIMIT
        {
            return false;
        }
        match sites_edit::mime(path) {
            Some("font/woff") => woff::admitted(bytes),
            Some("font/woff2") => woff2(bytes).is_some(),
            Some("font/ttf") => bytes.starts_with(b"\0\x01\0\0") && sfnt(bytes).is_some(),
            Some("font/otf") => bytes.starts_with(b"OTTO") && sfnt(bytes).is_some(),
            _ => false,
        }
    }
}

fn read<const N: usize>(data: &mut &[u8]) -> Option<[u8; N]> {
    let (bytes, rest) = data.split_at_checked(N)?;
    *data = rest;
    bytes.try_into().ok()
}
fn word(data: &mut &[u8]) -> Option<usize> {
    Some(u32::from_be_bytes(read(data)?) as usize)
}

fn sfnt(bytes: &[u8]) -> Option<()> {
    let mut data = bytes.get(4..)?;
    let count = usize::from(u16::from_be_bytes(read(&mut data)?));
    if !(1..=256).contains(&count) {
        return None;
    }
    let header = 12 + 16 * count;
    let mut entries = bytes.get(12..header)?;
    let mut tags = BTreeSet::new();
    let mut spans = Vec::with_capacity(count);
    for _ in 0..count {
        if !tags.insert(read::<4>(&mut entries)?) {
            return None;
        }
        let _checksum = word(&mut entries)?;
        let start = word(&mut entries)?;
        let end = start.checked_add(word(&mut entries)?)?;
        if start < header || !start.is_multiple_of(4) || end > bytes.len() {
            return None;
        }
        if end > start {
            spans.push((start, end));
        }
    }
    spans.sort_unstable();
    if spans.windows(2).any(|p| p[0].1 > p[1].0) {
        return None;
    }
    let face = ttf_parser::Face::parse(bytes, 0).ok()?;
    (face.number_of_glyphs() > 0 && face.tables().cmap.is_some()).then_some(())
}

fn base128(data: &mut &[u8]) -> Option<usize> {
    let mut value = 0u32;
    for i in 0..5 {
        let [b] = read(data)?;
        if (i == 0 && b == 0x80) || value > u32::MAX >> 7 {
            return None;
        }
        value = (value << 7) | u32::from(b & 127);
        if b & 128 == 0 {
            return Some(value as usize);
        }
    }
    None
}

// W3C WOFF2 §4.1. Known tags must map to the same identity as literal tags.
const TAGS: &[u8; 252] = b"cmapheadhheahmtxmaxpnameOS/2postcvt fpgmglyflocaprepCFF VORGEBDT\
EBLCgasphdmxkernLTSHPCLTVDMXvheavmtxBASEGDEFGPOSGSUBEBSCJSTFMATH\
CBDTCBLCCOLRCPALSVG sbixacntavarbdatblocbslncvarfdscfeatfmtxfvar\
gvarhstyjustlcarmortmorxopbdproptrakZapfSilfGlatGlocFeatSill";

fn woff2(bytes: &[u8]) -> Option<()> {
    let mut data = bytes;
    if read::<4>(&mut data)? != *b"wOF2" {
        return None;
    }
    let flavor = read::<4>(&mut data)?;
    if !matches!(&flavor, b"\0\x01\0\0" | b"OTTO") || word(&mut data)? != bytes.len() {
        return None;
    }
    let count = usize::from(u16::from_be_bytes(read(&mut data)?));
    if !(1..=256).contains(&count) || read::<2>(&mut data)? != [0, 0] {
        return None;
    }
    let declared = word(&mut data)?;
    let compressed = word(&mut data)?;
    let _version = word(&mut data)?;
    let metadata = (word(&mut data)?, word(&mut data)?, word(&mut data)?);
    let private = (word(&mut data)?, word(&mut data)?);
    let mut expanded = 0usize;
    let mut sfnt_size = 12 + 16 * count;
    let mut tags = BTreeSet::new();
    let mut required = Vec::new();
    let mut glyf = None;
    let mut loca = None;
    for _ in 0..count {
        let [flags] = read(&mut data)?;
        let index = usize::from(flags & 63);
        let tag: [u8; 4] = if index == 63 {
            read(&mut data)?
        } else {
            TAGS[index * 4..index * 4 + 4].try_into().ok()?
        };
        if !tags.insert(tag) || !tag.iter().all(|b| (32..=126).contains(b)) {
            return None;
        }
        let original = base128(&mut data)?;
        if original > MAX_EXPANDED {
            return None;
        }
        sfnt_size += (original + 3) & !3;
        let transformed = match (&tag, flags >> 6) {
            (b"glyf" | b"loca", 0) | (b"hmtx", 1) => true,
            (b"glyf" | b"loca", 3) | (_, 0) => false,
            _ => return None,
        };
        let size = if transformed {
            base128(&mut data)?
        } else {
            original
        };
        if tag == *b"glyf" {
            glyf = Some(transformed);
        }
        if tag == *b"loca" {
            if transformed && (size != 0 || glyf != Some(true)) {
                return None;
            }
            loca = Some(transformed);
        }
        if matches!(&tag, b"cmap" | b"head" | b"hhea" | b"maxp") {
            required.push((tag, expanded, size));
        }
        expanded = expanded.checked_add(size)?;
        if expanded > MAX_EXPANDED || sfnt_size > MAX_EXPANDED {
            return None;
        }
    }
    if glyf != loca
        || declared != sfnt_size
        || expanded == 0
        || ![b"cmap", b"head", b"hhea", b"hmtx", b"maxp"]
            .iter()
            .all(|tag| tags.contains(*tag))
    {
        return None;
    }
    let (stream, rest) = data.split_at_checked(compressed)?;
    let decoded = decode_brotli(stream, expanded, true)?;
    for (tag, start, size) in required {
        if !required_table(&tag, decoded.get(start..start.checked_add(size)?)?) {
            return None;
        }
    }
    drop(decoded);
    let mut end = bytes.len() - rest.len();
    let (offset, size, original) = metadata;
    if offset != 0 {
        let block = aligned_block(bytes, &mut end, offset, size)?;
        if original == 0 || original > MAX_EXPANDED - expanded || !exact_brotli(block, original) {
            return None;
        }
    } else if size != 0 || original != 0 {
        return None;
    }
    if private.0 != 0 {
        aligned_block(bytes, &mut end, private.0, private.1)?;
    } else if private.1 != 0 {
        return None;
    }
    let tail = bytes.get(end..)?;
    (tail.len() <= 3 && tail.iter().all(|&b| b == 0)).then_some(())
}

fn aligned_block<'a>(
    bytes: &'a [u8],
    end: &mut usize,
    start: usize,
    len: usize,
) -> Option<&'a [u8]> {
    if len == 0 || start != (*end + 3) & !3 || bytes.get(*end..start)?.iter().any(|&b| b != 0) {
        return None;
    }
    *end = start.checked_add(len)?;
    bytes.get(start..*end)
}

fn required_table(tag: &[u8; 4], bytes: &[u8]) -> bool {
    match tag {
        b"head" => bytes.len() >= 54 && bytes.get(12..16) == Some(&[0x5f, 0x0f, 0x3c, 0xf5]),
        b"hhea" => bytes.len() >= 36,
        b"maxp" => bytes.len() >= 6 && bytes[4..6] != [0, 0],
        b"cmap" => {
            if bytes.len() < 4 || bytes[..2] != [0, 0] { return false; }
            let count = u16::from_be_bytes([bytes[2], bytes[3]]) as usize;
            count > 0 && bytes.len() >= 4 + count * 8
        }
        _ => false,
    }
}

fn exact_brotli(bytes: &[u8], expected: usize) -> bool {
    decode_brotli(bytes, expected, false).is_some()
}

fn decode_brotli(bytes: &[u8], expected: usize, capture: bool) -> Option<Vec<u8>> {
    use brotli_decompressor::{BrotliDecompressStream, BrotliResult, BrotliState, StandardAlloc};
    let mut state = BrotliState::new_strict(
        StandardAlloc::default(),
        StandardAlloc::default(),
        StandardAlloc::default(),
    );
    let mut buffer = [0u8; 8192];
    let (mut available, mut offset, mut total) = (bytes.len(), 0, 0);
    let mut remaining = expected;
    let mut decoded = if capture { Vec::with_capacity(expected) } else { Vec::new() };
    loop {
        let (mut capacity, mut written) = (buffer.len(), 0);
        let status = BrotliDecompressStream(
            &mut available,
            &mut offset,
            bytes,
            &mut capacity,
            &mut written,
            &mut buffer,
            &mut total,
            &mut state,
        );
        let Some(left) = remaining.checked_sub(written) else {
            return None;
        };
        remaining = left;
        if capture {
            decoded.extend_from_slice(&buffer[..written]);
        }
        match status {
            BrotliResult::ResultSuccess => return (available == 0 && remaining == 0).then_some(decoded),
            BrotliResult::NeedsMoreOutput if written > 0 => (),
            _ => return None,
        }
    }
}

#[test]
fn site_font_container_bounds_and_formats() {
    let bytes = include_bytes!("work_artboard_fonts/inter-latin-wght-normal.woff2");
    let check = LocalSitesActor::font_admitted;
    assert!(check("assets/Inter.WOFF2", bytes));
    assert!(check(
        "assets/Inter.woff2",
        include_bytes!("work_artboard_fonts/inter-latin-wght-italic.woff2")
    ));
    for path in ["../font.woff2", "x.html", "test.woff", "x.ttf", "x.otf"] {
        assert!(!check(path, bytes));
    }
    for end in [0, 4, 16, 48, bytes.len() - 1] {
        assert!(!check("x.woff2", &bytes[..end]));
    }
    let mut corrupt = bytes.to_vec();
    corrupt[20..24].fill(255);
    assert!(!check("x.woff2", &corrupt));
    assert!(base128(&mut &[0x80, 1][..]).is_none());
    assert!(base128(&mut &[0xff; 5][..]).is_none());
}

#[test]
fn woff2_required_table_headers_reject_malformed_data() {
    assert!(!required_table(b"head", &[0; 54]));
    let mut head = [0; 54];
    head[12..16].copy_from_slice(&[0x5f, 0x0f, 0x3c, 0xf5]);
    assert!(required_table(b"head", &head));
    assert!(!required_table(b"hhea", &[0; 35]));
    assert!(!required_table(b"maxp", &[0; 6]));
    assert!(!required_table(b"cmap", &[0, 0, 0, 1]));
    assert!(required_table(b"cmap", &[0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]));
}
