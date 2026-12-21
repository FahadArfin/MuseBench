//! In-memory, single-disk ZIP32/ZIP64 reader for stored and raw-DEFLATE entries.
//! Validate the complete directory and local ranges before inflating anything.
//! Entry names are only selectors and are never converted to filesystem paths.
use super::{attachments::Assets, deadline_check, DECODED_BYTES};
use flate2::{Crc, Decompress, FlushDecompress, Status};
use sha2::{Digest, Sha256};
use std::{collections::HashSet, time::Instant};

const BAD: &str = "Invalid or unsupported ZIP export.";
const TOO_LARGE: &str = "ZIP exceeds the 32 MiB decoded-text limit.";
const CHUNK: usize = 32 * 1024;
const MAX16: usize = u16::MAX as usize;
const MAX32: usize = u32::MAX as usize;
const ZIP64: usize = 45;
const DUPLICATE: &str = "ZIP contains duplicate entry paths. Choose an unmodified export.";

pub(super) struct Entry<'a> {
    pub(super) name: &'a [u8],
    bytes: &'a [u8],
    pub(super) size: usize,
    crc: usize,
    deflated: bool,
}

fn field(bytes: &[u8], offset: usize, len: usize) -> Result<&[u8], String> {
    bytes.get(offset..offset.checked_add(len).ok_or(BAD)?).ok_or_else(|| BAD.into())
}

fn word(bytes: &[u8], pos: usize) -> Result<usize, String> {
    Ok(u16::from_le_bytes(field(bytes, pos, 2)?.try_into().map_err(|_| BAD)?) as usize)
}

fn dword(bytes: &[u8], pos: usize) -> Result<usize, String> {
    Ok(u32::from_le_bytes(field(bytes, pos, 4)?.try_into().map_err(|_| BAD)?) as usize)
}

fn qword(bytes: &[u8], pos: usize) -> Result<usize, String> {
    let value = u64::from_le_bytes(field(bytes, pos, 8)?.try_into().map_err(|_| BAD)?);
    usize::try_from(value).map_err(|_| BAD.into())
}

// ZIP64 may appear even in a small export. Follow the locator only at its
// prescribed position and require the legacy and extended records to agree.
fn bounds(bytes: &[u8]) -> Result<(usize, usize, usize), String> {
    let last = bytes.len().checked_sub(22).ok_or(BAD)?;
    let mut ends = (last.saturating_sub(MAX16)..=last).rev().filter(|&p| {
        &bytes[p..p + 4] == b"PK\x05\x06"
            && word(bytes, p + 20).is_ok_and(|comment| p + 22 + comment == bytes.len())
    });
    let end = ends.next().ok_or(BAD)?;
    if ends.next().is_some() {
        return Err(BAD.into());
    }
    let disk = word(bytes, end + 4)?;
    let directory_disk = word(bytes, end + 6)?;
    let on_disk = word(bytes, end + 8)?;
    let count = word(bytes, end + 10)?;
    let size = dword(bytes, end + 12)?;
    let offset = dword(bytes, end + 16)?;
    let locator = end.checked_sub(20).filter(|&p| &bytes[p..p + 4] == b"PK\x06\x07");
    let (count, start, length, stop) = if let Some(pos) = locator {
        if dword(bytes, pos + 4)? != 0 || dword(bytes, pos + 16)? != 1 {
            return Err(BAD.into());
        }
        let start64 = qword(bytes, pos + 8)?;
        let record = bytes.get(start64..pos).ok_or(BAD)?;
        // The fixed v1 record is sufficient for ordinary single-disk exports.
        // Reject extensible/encrypted directory records we cannot interpret.
        if record.len() != 56 || field(record, 0, 4)? != b"PK\x06\x06"
            || qword(record, 4)? != 44 || word(record, 14)? != ZIP64
            || dword(record, 16)? != 0 || dword(record, 20)? != 0
        {
            return Err(BAD.into());
        }
        let entries = qword(record, 32)?;
        let length = qword(record, 40)?;
        let start = qword(record, 48)?;
        if !matches!(disk, 0 | MAX16) || !matches!(directory_disk, 0 | MAX16)
            || qword(record, 24)? != entries
            || (count != MAX16 && count != entries)
            || (on_disk != MAX16 && on_disk != entries)
            || (size != MAX32 && size != length)
            || (offset != MAX32 && offset != start)
        {
            return Err(BAD.into());
        }
        (entries, start, length, start64)
    } else {
        if disk != 0 || directory_disk != 0 || on_disk != count || size == MAX32 || offset == MAX32 {
            return Err(BAD.into());
        }
        (count, offset, size, end)
    };
    if count > 10_000 {
        return Err("ZIP exceeds the 10,000-entry limit.".into());
    }
    if start.checked_add(length) != Some(stop) {
        return Err(BAD.into());
    }
    Ok((count, start, stop))
}

fn separator(b: u8) -> bool {
    matches!(b, b'/' | b'\\')
}

// Paths remain inert. Compare complete paths without retaining another copy of
// every filename in the archive. Fold ASCII case and Windows separators.
fn path_key(name: &[u8], directory: bool) -> Result<[u8; 32], String> {
    let name = if directory {
        let (&last, rest) = name.split_last().ok_or(BAD)?;
        if !separator(last) { return Err(BAD.into()); }
        rest
    } else {
        name
    };
    if name.split(|&b| separator(b)).any(|part| {
        part.is_empty() || matches!(part.last().copied(), Some(b'.' | b' '))
            || part.iter().any(|&b| b.is_ascii_control() || b == b':')
    }) {
        return Err(BAD.into());
    }
    let mut hash = Sha256::new();
    let mut block = [0; 1024];
    for slice in name.chunks(block.len()) {
        for (out, &b) in block.iter_mut().zip(slice) {
            *out = if separator(b) { b'/' } else { b.to_ascii_lowercase() };
        }
        hash.update(&block[..slice.len()]);
    }
    Ok(hash.finalize().into())
}

fn is_conversation(name: &[u8]) -> bool {
    let leaf = name.rsplit(|&b| b == b'/' || b == b'\\').next().unwrap_or_default();
    let prefix = b"conversations";
    if leaf.len() < prefix.len() + 5
        || !leaf[..prefix.len()].eq_ignore_ascii_case(prefix)
        || !leaf[leaf.len() - 5..].eq_ignore_ascii_case(b".json")
    {
        return false;
    }
    let suffix = &leaf[prefix.len()..leaf.len() - 5];
    suffix.is_empty()
        || (suffix.len() >= 2
            && matches!(suffix[0], b'-' | b'_')
            && suffix[1..].iter().all(u8::is_ascii_digit))
}

struct Header {
    size: usize,
    packed: usize,
    offset: usize,
    wide_sizes: bool,
}

// ZIP64 extra field values occur in sentinel order, independently in the
// central and local headers. Never substitute one header's values for the other.
fn header(
    mut bytes: &[u8], name: &[u8], version: usize,
    size: usize, packed: usize, offset: usize, disk: usize,
) -> Result<Header, String> {
    let mut extended = None;
    let mut unicode_name = false;
    while !bytes.is_empty() {
        let kind = word(bytes, 0)?;
        let len = word(bytes, 2)?;
        let value = field(bytes, 4, len)?;
        match kind {
            1 => {
                if extended.replace(value).is_some() { return Err(BAD.into()); }
            }
            0x7075 => {
                let mut crc = Crc::new();
                crc.update(name);
                if unicode_name || value.first() != Some(&1)
                    || dword(value, 1)? != crc.sum() as usize || value.get(5..) != Some(name)
                    || std::str::from_utf8(name).is_err()
                {
                    return Err(BAD.into());
                }
                unicode_name = true;
            }
            _ => {}
        }
        bytes = &bytes[len + 4..];
    }
    let wide_sizes = size == MAX32 || packed == MAX32;
    let needs_extension = wide_sizes || offset == MAX32 || disk == MAX16;
    if extended.is_some() != needs_extension || (needs_extension && version != ZIP64) {
        return Err(BAD.into());
    }
    let data = extended.unwrap_or_default();
    let mut pos = 0;
    let mut read = |value| -> Result<usize, String> {
        if value != MAX32 { return Ok(value); }
        let wide = qword(data, pos)?;
        pos += 8;
        Ok(wide)
    };
    let size = read(size)?;
    let packed = read(packed)?;
    let offset = read(offset)?;
    let disk = if disk == MAX16 {
        let n = dword(data, pos)?;
        pos += 4;
        n
    } else {
        disk
    };
    if pos != data.len() || disk != 0 {
        return Err(BAD.into());
    }
    Ok(Header { size, packed, offset, wide_sizes })
}

fn descriptor(bytes: &[u8], crc: usize, h: &Header, wide: bool) -> Result<usize, String> {
    // The signature is optional and a CRC can have exactly the same bits.
    let width = if wide { 8 } else { 4 };
    let read = |p| if wide { qword(bytes, p) } else { dword(bytes, p) };
    let matches = |p| {
        dword(bytes, p).ok() == Some(crc)
            && read(p + 4).ok() == Some(h.packed)
            && read(p + 4 + width).ok() == Some(h.size)
    };
    let signed = bytes.starts_with(b"PK\x07\x08") && matches(4);
    match (matches(0), signed) {
        (true, false) => Ok(4 + 2 * width),
        (false, true) => Ok(8 + 2 * width),
        _ => Err(BAD.into()),
    }
}

fn directory(bytes: &[u8], deadline: Instant) -> Result<Vec<Entry<'_>>, String> {
    let (count, start, end) = bounds(bytes)?;
    let local_data = &bytes[..start];
    let mut central = &bytes[start..end];
    let mut names = HashSet::with_capacity(count);
    let mut sections = Vec::with_capacity(count);
    let mut selected = Vec::new();
    let mut expanded = 0;
    for _ in 0..count {
        deadline_check(deadline)?;
        if field(central, 0, 4)? != b"PK\x01\x02" {
            return Err(BAD.into());
        }
        let flags = word(central, 8)?;
        let method = word(central, 10)?;
        let crc = dword(central, 16)?;
        let name_len = word(central, 28)?;
        let extra_len = word(central, 30)?;
        let comment_len = word(central, 32)?;
        let attrs = dword(central, 38)?;
        let kind = (attrs >> 16) & 0xf000;
        let name = field(central, 46, name_len)?;
        let dir = name.last().copied().is_some_and(separator);
        let h = header(
            field(central, 46 + name_len, extra_len)?, name, word(central, 6)?,
            dword(central, 24)?, dword(central, 20)?, dword(central, 42)?, word(central, 34)?,
        )?;
        let Header { size, packed, offset, .. } = h;
        if !matches!(kind, 0 | 0x4000 | 0x8000)
            || (dir && (kind == 0x8000 || size != 0))
            || (!dir && (kind == 0x4000 || attrs & 0x10 != 0))
            || !matches!(method, 0 | 8)
            || flags & !(0x0800 | 8 | 6) != 0
            || (method == 0 && (packed != size || flags & 6 != 0))
            || size >= MAX32
            || (flags & 0x0800 != 0 && std::str::from_utf8(name).is_err())
        {
            return Err(BAD.into());
        }
        if !names.insert(path_key(name, dir)?) {
            return Err(DUPLICATE.into());
        }
        central = central.get(46 + name_len + extra_len + comment_len..).ok_or(BAD)?;

        let local = local_data.get(offset..).ok_or(BAD)?;
        if field(local, 0, 4)? != b"PK\x03\x04"
            || word(local, 6)? != flags
            || word(local, 8)? != method
            || word(local, 26)? != name_len
            || field(local, 30, name_len)? != name
        {
            return Err(BAD.into());
        }
        let local_extra = word(local, 28)?;
        let local_size = dword(local, 22)?;
        let local_packed = dword(local, 18)?;
        if (local_size == MAX32) != (local_packed == MAX32) {
            return Err(BAD.into());
        }
        let local_header = header(
            field(local, 30 + name_len, local_extra)?, name, word(local, 4)?,
            local_size, local_packed, 0, 0,
        )?;
        let data = 30 + name_len + local_extra;
        let payload = field(local, data, packed)?;
        let mut stop = data + packed;
        for (actual, expected) in [
            (dword(local, 14)?, crc), (local_header.packed, packed), (local_header.size, size),
        ] {
            if actual != expected && (flags & 8 == 0 || actual != 0) {
                return Err(BAD.into());
            }
        }
        if flags & 8 != 0 {
            stop += descriptor(&local[stop..], crc, &h, h.wide_sizes || local_header.wide_sizes)?;
        }
        sections.push((offset, offset + stop));
        if !dir && is_conversation(name) {
            if size > DECODED_BYTES - expanded {
                return Err(TOO_LARGE.into());
            }
            expanded += size;
        }
        if !dir {
            selected.push(Entry { name, bytes: payload, size, crc, deflated: method == 8 });
        }
    }
    sections.sort_unstable();
    if !central.is_empty() || sections.windows(2).any(|pair| pair[0].1 > pair[1].0) {
        return Err(BAD.into());
    }
    Ok(selected)
}

fn inflate(entry: &Entry<'_>, deadline: Instant) -> Result<Vec<u8>, String> {
    let mut decoder = Decompress::new(false);
    let mut result = Vec::with_capacity(entry.size);
    let mut buffer = [0u8; CHUNK];
    loop {
        deadline_check(deadline)?;
        let offset = decoder.total_in() as usize;
        let remaining = entry.bytes.get(offset..).ok_or(BAD)?;
        let input = &remaining[..remaining.len().min(CHUNK)];
        let flush = if input.is_empty() { FlushDecompress::Finish } else { FlushDecompress::None };
        let before = decoder.total_out();
        let status = decoder.decompress(input, &mut buffer, flush).map_err(|_| BAD)?;
        let n = (decoder.total_out() - before) as usize;
        if n > entry.size - result.len() {
            return Err(BAD.into());
        }
        result.extend_from_slice(&buffer[..n]);
        if status == Status::StreamEnd {
            if decoder.total_in() as usize != entry.bytes.len() || result.len() != entry.size {
                return Err(BAD.into());
            }
            return Ok(result);
        }
        if n == 0 && decoder.total_in() as usize == offset {
            return Err(BAD.into());
        }
    }
}

impl Entry<'_> {
    pub(super) fn checked(&self, deadline: Instant) -> Result<std::borrow::Cow<'_, [u8]>, String> {
        deadline_check(deadline)?;
        let data = if self.deflated {
            std::borrow::Cow::Owned(inflate(self, deadline)?)
        } else {
            std::borrow::Cow::Borrowed(self.bytes)
        };
        let mut crc = Crc::new();
        for chunk in data.chunks(CHUNK) {
            deadline_check(deadline)?;
            crc.update(chunk);
        }
        if crc.sum() as usize != self.crc {
            return Err(if is_conversation(self.name) {
                "Conversation JSON has an invalid ZIP checksum (CRC-32). Choose a fresh export."
            } else {
                "A referenced attachment has an invalid ZIP checksum (CRC-32). Choose a fresh export."
            }.into());
        }
        Ok(data)
    }
}

pub(super) fn read(
    bytes: &[u8],
    deadline: Instant,
    mut consume: impl FnMut(&[u8], &mut Assets<'_>) -> Result<(), String>,
) -> Result<(), String> {
    let (documents, files): (Vec<_>, Vec<_>) = directory(bytes, deadline)?
        .into_iter().partition(|entry| is_conversation(entry.name));
    let remaining = DECODED_BYTES - documents.iter().map(|entry| entry.size).sum::<usize>();
    let mut assets = Assets::new(files, remaining, deadline)?;
    for document in documents {
        assets.scope(document.name);
        consume(&document.checked(deadline)?, &mut assets)?;
    }
    Ok(())
}
