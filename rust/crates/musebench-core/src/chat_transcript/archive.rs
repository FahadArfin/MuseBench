//! Deterministic, single-disk ZIP for a portable conversation. The caller
//! owns a zeroizing destination and must discard it on any error. No source
//! path or user-supplied name can become a ZIP entry name.
use flate2::Crc;
use regex::Regex;
use std::{sync::OnceLock, time::Instant};

pub const FILE_BYTES: usize = 64 * 1024 * 1024;
pub const FILE_COUNT: usize = 4096;
pub const MANIFEST_BYTES: usize = 32 * 1024 * 1024;

#[derive(Clone, Copy)]
pub enum Kind { Text, Png, Jpeg, WebP }

// Secondary guard for pasted material. It does not replace the exporter's
// allowlist, which never selects profile, runtime, grant or provider data.
pub fn possible_credential(text: &str) -> bool {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    PATTERN.get_or_init(|| Regex::new(concat!(
        r#"(?i)(?:-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----|"#,
        r#"\b(?:sk-[A-Za-z0-9_-]{16,}|gh[pousr]_[a-z0-9_]{16,}|github_pat_[a-z0-9_]{16,}|AKIA[A-Z0-9]{16}|xox[baprs]-[0-9a-z-]{12,})|"#,
        r#"\b(?:basic|bearer)\s+[a-z0-9._~+/=-]{8,}|"#,
        r#"\b(?:password|passwd|api[_-]?key|private[_-]?key|client[_-]?secret|authorization|cookie|session[_-]?id|(?:access|refresh|auth|session|join|grant|approval)[_-]?token|token|secret|grant[_-]?id)["']?\s*[:=]\s*["']?[^\s"']{4,}|"#,
        r#"\b[a-z][a-z0-9+.-]*://[^/\s:@]+:[^/\s@]+@|\beyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,})"#
    )).expect("fixed credential pattern")).is_match(text)
}

pub struct Writer<'a> {
    out: &'a mut Vec<u8>,
    directory: Vec<u8>,
    count: usize,
    bytes: usize,
    deadline: Instant,
}

fn word(out: &mut Vec<u8>, n: u16) { out.extend_from_slice(&n.to_le_bytes()); }
fn dword(out: &mut Vec<u8>, n: u32) { out.extend_from_slice(&n.to_le_bytes()); }

impl<'a> Writer<'a> {
    pub fn new(out: &'a mut Vec<u8>, deadline: Instant) -> Option<Self> {
        out.is_empty().then_some(Self {
            out, directory: Vec::new(), count: 0, bytes: 0, deadline,
        })
    }
    fn entry(&mut self, name: &str, data: &[u8]) -> Option<()> {
        if Instant::now() >= self.deadline { return None; }
        let offset = u32::try_from(self.out.len()).ok()?;
        let size = u32::try_from(data.len()).ok()?;
        let length = u16::try_from(name.len()).ok()?;
        let mut crc = Crc::new();
        for chunk in data.chunks(64 * 1024) {
            if Instant::now() >= self.deadline { return None; }
            crc.update(chunk);
        }
        self.out.try_reserve(30 + name.len() + data.len()).ok()?;
        dword(self.out, 0x04034b50);
        dword(&mut self.directory, 0x02014b50);
        word(&mut self.directory, 20);
        for target in [&mut *self.out, &mut self.directory] {
            // Version 2.0, UTF-8, stored, DOS epoch, no extra fields.
            for n in [20, 0x0800, 0, 0, 0x21] { word(target, n); }
            for n in [crc.sum(), size, size] { dword(target, n); }
            word(target, length);
            word(target, 0);
        }
        for _ in 0..3 { word(&mut self.directory, 0); }
        dword(&mut self.directory, 0);
        dword(&mut self.directory, offset);
        self.directory.extend_from_slice(name.as_bytes());
        self.out.extend_from_slice(name.as_bytes());
        self.out.extend_from_slice(data);
        self.count += 1;
        Some(())
    }
    pub fn file(&mut self, kind: Kind, data: &[u8]) -> Option<String> {
        let ext = match kind {
            Kind::Text => "txt", Kind::Png => "png", Kind::Jpeg => "jpg", Kind::WebP => "webp",
        };
        self.member(ext, data)
    }

    /// Unknown imported file types stay inert under generated numeric names.
    pub fn opaque_file(&mut self, data: &[u8]) -> Option<String> {
        self.member("bin", data)
    }

    fn member(&mut self, ext: &str, data: &[u8]) -> Option<String> {
        let next = self.bytes.checked_add(data.len())?;
        if self.count >= FILE_COUNT || next > FILE_BYTES { return None; }
        let name = format!("files/{:04}.{ext}", self.count + 1);
        self.entry(&name, data)?;
        self.bytes = next;
        Some(name)
    }
    pub fn finish(mut self, manifest: &[u8]) -> Option<()> {
        if manifest.len() > MANIFEST_BYTES { return None; }
        self.entry("conversations.json", manifest)?;
        let offset = u32::try_from(self.out.len()).ok()?;
        let size = u32::try_from(self.directory.len()).ok()?;
        let count = u16::try_from(self.count).ok()?;
        self.out.try_reserve(self.directory.len() + 22).ok()?;
        self.out.extend_from_slice(&self.directory);
        dword(self.out, 0x06054b50);
        for n in [0, 0, count, count] { word(self.out, n); }
        dword(self.out, size);
        dword(self.out, offset);
        word(self.out, 0);
        (Instant::now() < self.deadline).then_some(())
    }
}
