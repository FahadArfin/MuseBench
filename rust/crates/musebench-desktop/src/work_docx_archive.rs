use flate2::{Compression, Crc, write::DeflateEncoder};
use std::io::Write;

const LIMIT: usize = 128 * 1024 * 1024;
/// Office parts have short generated ASCII names and bounded 32-bit sizes.
/// Each local header is complete before the central directory is appended.
pub(crate) struct Archive {
    presentation: bool,
    expanded: usize,
    relationships: usize,
    bytes: Vec<u8>,
    directory: Vec<u8>,
    count: u16,
}
fn u16s(dst: &mut Vec<u8>, numbers: &[u16]) {
    for n in numbers {
        dst.extend_from_slice(&n.to_le_bytes());
    }
}
fn u32s(dst: &mut Vec<u8>, numbers: &[u32]) {
    for n in numbers {
        dst.extend_from_slice(&n.to_le_bytes());
    }
}
impl Archive {
    pub fn new() -> Self {
        Self {
            presentation: false,
            expanded: 0,
            relationships: 0,
            bytes: Vec::new(),
            directory: Vec::new(),
            count: 0,
        }
    }
    pub fn for_presentation() -> Self {
        Self {
            presentation: true,
            ..Self::new()
        }
    }
    pub fn add(&mut self, name: &str, bytes: &[u8]) -> Result<(), &'static str> {
        let xml = name.ends_with(".xml") || name.ends_with(".rels");
        let part_limit = if self.presentation && xml {
            8 * 1024 * 1024
        } else if self.presentation {
            32 * 1024 * 1024
        } else {
            LIMIT
        };
        self.expanded = self
            .expanded
            .checked_add(bytes.len())
            .ok_or("Office output size overflow")?;
        if self.count >= if self.presentation { 10000 } else { 512 }
            || name.len() > 128
            || bytes.len() > part_limit
            || (self.presentation && self.expanded > LIMIT)
        {
            return Err("Office file exceeds its part or expanded-size limit");
        }
        if self.presentation && xml {
            let text = std::str::from_utf8(bytes).map_err(|_| "Invalid PowerPoint XML")?;
            if name.ends_with(".rels") {
                self.relationships += text.matches("<Relationship ").count();
                if self.relationships > 10_000 {
                    return Err("PowerPoint exceeds the Office relationship limit");
                }
            }
            // The original Office reader also rejects this literal in plain XML text.
            if bytes
                .windows(12)
                .any(|word| word.eq_ignore_ascii_case(b"macroEnabled"))
            {
                return Err("PowerPoint XML contains a marker rejected by the Office reader");
            }
        }
        let mut compressed = DeflateEncoder::new(Vec::new(), Compression::fast());
        compressed
            .write_all(bytes)
            .map_err(|_| "Office file compression failed")?;
        let compressed = compressed
            .finish()
            .map_err(|_| "Office file compression failed")?;
        // Store highly repetitive parts so the original reader can reopen them within its inflation limit.
        let (method, payload) =
            if (self.presentation || name.starts_with("word/"))
                && bytes.len() > (1024 * 1024).max(compressed.len() * 250)
            {
                (0, bytes)
            } else {
                (8, compressed.as_slice())
            };
        if self.bytes.len() + payload.len() + name.len() + 30 > LIMIT {
            return Err("Office file exceeds its size limit");
        }
        let offset = self.bytes.len() as u32;
        let mut checksum = Crc::new();
        checksum.update(bytes);
        let sizes = [checksum.sum(), payload.len() as u32, bytes.len() as u32];
        let n = name.len() as u16;
        u32s(&mut self.bytes, &[0x04034b50]);
        u16s(&mut self.bytes, &[20, 0, method, 0, 33]);
        u32s(&mut self.bytes, &sizes);
        u16s(&mut self.bytes, &[n, 0]);
        self.bytes.extend_from_slice(name.as_bytes());
        self.bytes.extend_from_slice(payload);
        u32s(&mut self.directory, &[0x02014b50]);
        u16s(&mut self.directory, &[20, 20, 0, method, 0, 33]);
        u32s(&mut self.directory, &sizes);
        u16s(&mut self.directory, &[n, 0, 0, 0, 0]);
        u32s(&mut self.directory, &[0, offset]);
        self.directory.extend_from_slice(name.as_bytes());
        self.count += 1;
        Ok(())
    }
    pub fn finish(mut self) -> Result<Vec<u8>, &'static str> {
        let offset = self.bytes.len() as u32;
        let size = self.directory.len() as u32;
        if self.bytes.len() + self.directory.len() + 22
            > if self.presentation {
                64 * 1024 * 1024
            } else {
                LIMIT
            }
        {
            return Err("Office file exceeds its size limit");
        }
        self.bytes.extend_from_slice(&self.directory);
        u32s(&mut self.bytes, &[0x06054b50]);
        u16s(&mut self.bytes, &[0, 0, self.count, self.count]);
        u32s(&mut self.bytes, &[size, offset]);
        u16s(&mut self.bytes, &[0]);
        Ok(self.bytes)
    }
}
