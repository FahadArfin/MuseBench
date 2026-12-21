//! Explicit foreground clipboard image reads. Only allowlisted image formats
//! are queried, and the original clipboard is never modified.
use image::ImageEncoder;
use std::io::{self, Write};
use windows::Win32::{
    Foundation::{HGLOBAL, HWND},
    System::{
        DataExchange::{
            CloseClipboard, GetClipboardData, GetClipboardSequenceNumber, IsClipboardFormatAvailable,
            OpenClipboard, RegisterClipboardFormatW,
        },
        Memory::{GlobalLock, GlobalSize, GlobalUnlock},
    },
    UI::WindowsAndMessaging::GetForegroundWindow,
};

// Clipboard owns the HGLOBAL. Only the successful lock is ours, and it must
// be released before the containing clipboard scope closes, even on unwind.
struct ClipboardLock(HGLOBAL);
impl Drop for ClipboardLock {
    fn drop(&mut self) {
        // SAFETY: constructed only immediately after a successful GlobalLock;
        // the clipboard stays open until this local guard is dropped.
        unsafe { let _ = GlobalUnlock(self.0); }
    }
}

const MAX_BYTES: usize = 8 * 1024 * 1024;
const MAX_PIXELS: usize = 16_000_000;
const MAX_DIB_BYTES: usize = MAX_PIXELS * 4 + 124;
const CF_DIB: u32 = 8;
const CF_DIBV5: u32 = 17;
const CF_UNICODETEXT: u32 = 13;

#[derive(Clone, Copy)]
enum Format { Png, Jpeg, Webp, Dib }

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ClipboardMediaKind { FileList, Raster, Other }

fn image_formats() -> [(u32, Format); 6] {
    unsafe {
        [
            (RegisterClipboardFormatW(windows::core::w!("PNG")), Format::Png),
            (RegisterClipboardFormatW(windows::core::w!("image/jpeg")), Format::Jpeg),
            (RegisterClipboardFormatW(windows::core::w!("JFIF")), Format::Jpeg),
            (RegisterClipboardFormatW(windows::core::w!("image/webp")), Format::Webp),
            (CF_DIBV5, Format::Dib),
            (CF_DIB, Format::Dib),
        ]
    }
}

/// Classify a foreground keyboard paste without opening or copying clipboard
/// payloads. A file list takes precedence even if its eventual parsing fails.
pub fn clipboard_media_kind(hwnd: isize, sequence: u32) -> Option<ClipboardMediaKind> {
    if !current(hwnd, sequence) { return None; }
    let kind = unsafe {
        if IsClipboardFormatAvailable(CF_HDROP).is_ok() {
            ClipboardMediaKind::FileList
        } else if image_formats().into_iter().any(|(id,_)|
            id != 0 && IsClipboardFormatAvailable(id).is_ok()) {
            ClipboardMediaKind::Raster
        } else {
            ClipboardMediaKind::Other
        }
    };
    current(hwnd, sequence).then_some(kind)
}

/// Read only bounded Unicode text from the same foreground clipboard
/// sequence classified as non-media. Empty text is an ordinary no-op.
pub fn read_clipboard_text_snapshot(hwnd: isize, sequence: u32) -> Option<String> {
    use crate::services::MAX_TEXT_BYTES;
    struct Close;
    impl Drop for Close {
        fn drop(&mut self) { unsafe { let _ = CloseClipboard(); } }
    }
    if clipboard_media_kind(hwnd, sequence) != Some(ClipboardMediaKind::Other) { return None; }
    let units = unsafe {
        OpenClipboard(Some(HWND(hwnd as _))).ok()?;
        let _close = Close;
        if !current(hwnd, sequence) { return None; }
        if IsClipboardFormatAvailable(CF_UNICODETEXT).is_err() {
            return current(hwnd, sequence).then(String::new);
        }
        let handle = HGLOBAL(GetClipboardData(CF_UNICODETEXT).ok()?.0);
        let size = GlobalSize(handle);
        if !(2..=2 * (MAX_TEXT_BYTES + 1)).contains(&size) || !current(hwnd, sequence) {
            return None;
        }
        let ptr = GlobalLock(handle);
        if ptr.is_null() { return None; }
        let _lock = ClipboardLock(handle);
        let bytes = std::slice::from_raw_parts(ptr.cast::<u8>(), size);
        let mut units = Vec::new();
        let mut terminated = false;
        for pair in bytes.chunks_exact(2) {
            let unit = u16::from_le_bytes([pair[0],pair[1]]);
            if unit == 0 {
                terminated = true;
                break;
            }
            units.push(unit);
        }
        if !terminated || !current(hwnd, sequence) { return None; }
        units
    };
    let text = String::from_utf16(&units).ok()?;
    if text.len() > MAX_TEXT_BYTES || clipboard_media_kind(hwnd, sequence) != Some(ClipboardMediaKind::Other) {
        return None;
    }
    Some(text)
}

// GlobalSize can include allocator padding. Preserve the PNG stream only;
// the saved draft validator still performs full image decoding.
fn png_stream(bytes: &[u8]) -> Option<&[u8]> {
    let mut chunks = bytes.strip_prefix(b"\x89PNG\r\n\x1a\n")?;
    while chunks.len() >= 12 {
        let length = u32::from_be_bytes(chunks[..4].try_into().ok()?) as usize;
        let rest = chunks.get(length.checked_add(12)?..)?;
        if &chunks[4..8] == b"IEND" {
            return (length == 0).then_some(&bytes[..bytes.len() - rest.len()]);
        }
        chunks = rest;
    }
    None
}

fn dword(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn word(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

/// Decode the standard Windows packed, true-color DIB layouts. Ambiguous pixel
/// offsets, palettes, compression, embedded profiles and nonstandard masks are
/// refused. BI_RGB's unused fourth byte is not an alpha channel.
fn dib_raster(bytes: &[u8]) -> Option<image::RgbaImage> {
    if bytes.len() > MAX_DIB_BYTES { return None; }
    let header = dword(bytes, 0)? as usize;
    if !matches!(header, 40 | 108 | 124) || bytes.len() < header {
        return None;
    }
    let width = dword(bytes, 4)? as i32;
    let signed_height = dword(bytes, 8)? as i32;
    let height = signed_height.checked_abs()?;
    if width <= 0 || height == 0 || word(bytes, 12)? != 1 || dword(bytes, 32)? != 0 {
        return None;
    }
    let (width, height) = (width as usize, height as usize);
    let pixels = width.checked_mul(height)?;
    if pixels > MAX_PIXELS { return None; }
    let bits = word(bytes, 14)?;
    let compression = dword(bytes, 16)?;
    if !matches!((compression,bits), (0,24 | 32) | (3,32)) {
        return None;
    }
    if header == 124 && (dword(bytes,112)? != 0 || dword(bytes,116)? != 0) {
        return None;
    }
    let mut offset = header;
    let mut alpha = false;
    if compression == 3 {
        if dword(bytes,40)? != 0x00ff0000 || dword(bytes,44)? != 0x0000ff00
            || dword(bytes,48)? != 0x000000ff {
            return None;
        }
        if header == 40 {
            offset += 12;
        } else {
            let mask = dword(bytes,52)?;
            if !matches!(mask, 0 | 0xff000000) { return None; }
            alpha = mask != 0;
        }
    }
    let channels = usize::from(bits / 8);
    let stride = width.checked_mul(channels)?.checked_add(3)? & !3;
    let size = stride.checked_mul(height)?;
    let declared = dword(bytes,20)? as usize;
    if declared != 0 && declared != size { return None; }
    let source = bytes.get(offset..offset.checked_add(size)?)?;
    let mut rgba = vec![0u8; pixels.checked_mul(4)?];
    for y in 0..height {
        let source_y = if signed_height > 0 { height - 1 - y } else { y };
        let row = &source[source_y * stride..source_y * stride + width * channels];
        let target = &mut rgba[y * width * 4..(y + 1) * width * 4];
        for (pixel, output) in row.chunks_exact(channels).zip(target.chunks_exact_mut(4)) {
            output.copy_from_slice(&[pixel[2], pixel[1], pixel[0], if alpha { pixel[3] } else { 255 }]);
        }
    }
    image::RgbaImage::from_raw(width as u32, height as u32, rgba)
}

#[derive(Default)]
struct LimitedPng(Vec<u8>);
impl Write for LimitedPng {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > MAX_BYTES - self.0.len() {
            return Err(io::Error::other("Clipboard PNG exceeds size limit"));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> { Ok(()) }
}

fn normalise(format: Format, bytes: &[u8]) -> Option<Vec<u8>> {
    if matches!(format, Format::Png) {
        if bytes.len() > MAX_BYTES { return None; }
        let stream = png_stream(bytes)?;
        crate::image_media::decode_raster(stream, "image/png")?;
        return Some(stream.to_vec());
    }
    let raster = match format {
        Format::Dib => dib_raster(bytes)?,
        Format::Jpeg => crate::image_media::decode_raster(bytes,"image/jpeg")?.into_rgba8(),
        Format::Webp => {
            let length = (dword(bytes,4)? as usize).checked_add(8)?;
            crate::image_media::decode_raster(bytes.get(..length)?, "image/webp")?.into_rgba8()
        }
        Format::Png => return None,
    };
    let mut output = LimitedPng::default();
    image::codecs::png::PngEncoder::new(&mut output)
        .write_image(raster.as_raw(), raster.width(), raster.height(), image::ExtendedColorType::Rgba8).ok()?;
    Some(output.0)
}

fn current(hwnd: isize, sequence: u32) -> bool {
    hwnd != 0 && sequence != 0 && unsafe {
        GetForegroundWindow().0 as isize == hwnd && GetClipboardSequenceNumber() == sequence
    }
}

fn snapshot(hwnd: isize, sequence: u32) -> Option<(Format,Vec<u8>)> {
    struct Close;
    impl Drop for Close {
        fn drop(&mut self) { unsafe { let _ = CloseClipboard(); } }
    }
    unsafe {
        if !current(hwnd, sequence) { return None; }
        OpenClipboard(Some(HWND(hwnd as _))).ok()?;
        let _close = Close;
        if !current(hwnd, sequence) { return None; }
        // Preserve a supplied PNG. Try lower-priority formats only when the
        // previous format is absent, never when an advertised image is invalid.
        let (id, format) = image_formats().into_iter()
            .find(|(id,_)| *id != 0 && IsClipboardFormatAvailable(*id).is_ok())?;
        let handle = HGLOBAL(GetClipboardData(id).ok()?.0);
        let size = GlobalSize(handle);
        let cap = if matches!(format, Format::Dib) { MAX_DIB_BYTES } else { MAX_BYTES };
        if !(1..=cap).contains(&size) || !current(hwnd, sequence) { return None; }
        let ptr = GlobalLock(handle);
        if ptr.is_null() { return None; }
        let _lock = ClipboardLock(handle);
        let bytes = std::slice::from_raw_parts(ptr.cast::<u8>(), size).to_vec();
        current(hwnd, sequence).then_some((format, bytes))
    }
}

/// Invoke only from an explicit attachment action in the active native window.
/// Normalise to the existing saved-draft PNG contract without accessing paths.
pub fn read_clipboard_image_png(hwnd: isize, sequence: u32) -> Option<Vec<u8>> {
    let (format, bytes) = snapshot(hwnd, sequence)?;
    let result = normalise(format, &bytes)?;
    current(hwnd, sequence).then_some(result)
}

const CF_HDROP: u32 = 15;
const MAX_DROP_BYTES: usize = 128 * 1024;
const MAX_PATH_UNITS: usize = 32767;

fn drop_paths(bytes: &[u8]) -> Option<Vec<std::path::PathBuf>> {
    use std::{collections::BTreeSet, path::PathBuf};

    // DROPFILES: DWORD pFiles, POINT pt, BOOL fNC, BOOL fWide.
    // Require a packed, aligned UTF-16 list terminated by two NUL units.
    if bytes.len() > MAX_DROP_BYTES || dword(bytes, 16)? != 1 { return None; }
    let offset = dword(bytes, 0)? as usize;
    if offset < 20 || offset % 2 != 0 { return None; }
    let list = bytes.get(offset..)?;
    if list.len() < 4 || list.len() % 2 != 0 { return None; }
    let units: Vec<u16> = list.chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0],pair[1]])).collect();
    let mut unique = BTreeSet::new();
    let mut paths = Vec::new();
    let mut remaining = units.as_slice();
    loop {
        let end = remaining.iter().position(|&unit| unit == 0)?;
        if end == 0 {
            return (!paths.is_empty() && remaining.iter().all(|&unit| unit == 0))
                .then_some(paths);
        }
        if end > MAX_PATH_UNITS || paths.len() == crate::services::CODE_DRAFT_IMAGE_LIMIT {
            return None;
        }
        let path = String::from_utf16(&remaining[..end]).ok()?;
        remaining = &remaining[end + 1..];

        // Only the ordinary absolute DOS spelling is accepted here. The
        // reviewed native drop owner still checks drive type, reparse points,
        // path identity, file type and actual bytes before opening contents.
        let ascii = path.as_bytes();
        if ascii.len() < 4 || !ascii[0].is_ascii_alphabetic() || &ascii[1..3] != b":\\"
            || path[3..].split('\\').any(|part| part.is_empty() || matches!(part, "." | ".."))
            || path.chars().any(|ch| ch.is_control() || r#"/<>"|*?"#.contains(ch))
            || !unique.insert(path.to_lowercase())
        {
            return None;
        }
        let path = PathBuf::from(path);
        super::validate_path(&path).ok()?;
        if !path.extension().is_some_and(|ext| crate::services::CODE_DRAFT_IMAGE_EXTENSIONS
            .iter().any(|allowed| ext.eq_ignore_ascii_case(allowed))) {
            return None;
        }
        paths.push(path);
    }
}

/// Explicit File Explorer image-file paste. This action reads only CF_HDROP
/// and returns untrusted paths for the same retained native review used by
/// image-file drops. It does not open or import any file.
pub fn read_clipboard_image_files(hwnd: isize, sequence: u32) -> Option<Vec<std::path::PathBuf>> {
    struct Close;
    impl Drop for Close {
        fn drop(&mut self) { unsafe { let _ = CloseClipboard(); } }
    }
    let bytes = unsafe {
        if !current(hwnd, sequence) { return None; }
        OpenClipboard(Some(HWND(hwnd as _))).ok()?;
        let _close = Close;
        if !current(hwnd, sequence) { return None; }
        IsClipboardFormatAvailable(CF_HDROP).ok()?;
        let handle = HGLOBAL(GetClipboardData(CF_HDROP).ok()?.0);
        let size = GlobalSize(handle);
        if !(24..=MAX_DROP_BYTES).contains(&size) || !current(hwnd, sequence) { return None; }
        let ptr = GlobalLock(handle);
        if ptr.is_null() { return None; }
        let _lock = ClipboardLock(handle);
        let bytes = std::slice::from_raw_parts(ptr.cast::<u8>(), size).to_vec();
        if !current(hwnd, sequence) { return None; }
        bytes
    };
    let paths = drop_paths(&bytes)?;
    current(hwnd, sequence).then_some(paths)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drop_fixture(files: &[&str]) -> Vec<u8> {
        let mut bytes = vec![0;20];
        bytes[0..4].copy_from_slice(&20u32.to_le_bytes());
        bytes[16..20].copy_from_slice(&1u32.to_le_bytes());
        for name in files {
            for unit in name.encode_utf16().chain([0]) { bytes.extend_from_slice(&unit.to_le_bytes()); }
        }
        bytes.extend_from_slice(&0u16.to_le_bytes());
        bytes
    }

    #[test]
    fn saved_clipboard_image_files_strict_wide_drop_list() {
        let valid = drop_fixture(&[r"C:\Pictures\été.png", r"D:\photos\portrait.webp"]);
        assert_eq!(drop_paths(&valid).unwrap(), vec![
            std::path::PathBuf::from(r"C:\Pictures\été.png"),
            std::path::PathBuf::from(r"D:\photos\portrait.webp"),
        ]);
        for invalid in [
            r"\\server\share\photo.png", r"\\?\C:\Pictures\photo.png",
            r"C:relative.png", r"C:\a\..\photo.png", r"C:\a\.\photo.png",
            r"C:\a\photo.png:stream", r"C:\a\foo.txt", r"C:\a\CON.png",
        ] {
            assert!(drop_paths(&drop_fixture(&[invalid])).is_none(), "{invalid}");
        }
        assert!(drop_paths(&drop_fixture(&[r"C:\a.png", r"c:\A.PNG"])).is_none());
        assert!(drop_paths(&drop_fixture(&[r"C:\a.png",r"C:\b.png",r"C:\c.png",r"C:\d.png",r"C:\e.png"])).is_none());
        assert!(drop_paths(&valid[..valid.len()-2]).is_none());
        let mut ansi = valid.clone();
        ansi[16] = 0;
        assert!(drop_paths(&ansi).is_none());
        let mut offset = valid.clone();
        offset[0] = 21;
        assert!(drop_paths(&offset).is_none());
        let mut surrogate = valid.clone();
        surrogate[20..22].copy_from_slice(&0xd800u16.to_le_bytes());
        assert!(drop_paths(&surrogate).is_none());
        let mut trailing = valid.clone();
        trailing.extend_from_slice(&1u16.to_le_bytes());
        assert!(drop_paths(&trailing).is_none());
        trailing.resize(MAX_DROP_BYTES + 2, 0);
        assert!(drop_paths(&trailing).is_none());
    }

    fn dib(header: usize, width: i32, height: i32, bits: u16, compression: u32) -> Vec<u8> {
        let mut bytes = vec![0; header];
        bytes[0..4].copy_from_slice(&(header as u32).to_le_bytes());
        bytes[4..8].copy_from_slice(&width.to_le_bytes());
        bytes[8..12].copy_from_slice(&height.to_le_bytes());
        bytes[12..14].copy_from_slice(&1u16.to_le_bytes());
        bytes[14..16].copy_from_slice(&bits.to_le_bytes());
        bytes[16..20].copy_from_slice(&compression.to_le_bytes());
        bytes
    }

    #[test]
    fn saved_clipboard_image_dib_orientation_padding_and_alpha() {
        let mut bytes = dib(40, 1, 2, 24, 0);
        bytes.extend_from_slice(&[255,0,0,99, 0,0,255,99]);
        let png = normalise(Format::Dib, &bytes).unwrap();
        let rgba = crate::image_media::decode_raster(&png, "image/png").unwrap().into_rgba8();
        assert_eq!(rgba.as_raw(), &[255,0,0,255, 0,0,255,255]);

        let mut rgb = dib(40, 1, -1, 32, 0);
        rgb.extend_from_slice(&[3,2,1,0]);
        assert_eq!(dib_raster(&rgb).unwrap().as_raw(), &[1,2,3,255]);
        let mut alpha = dib(124, 1, -1, 32, 3);
        for (at, mask) in [(40,0x00ff0000u32),(44,0x0000ff00),(48,0x000000ff),(52,0xff000000)] {
            alpha[at..at+4].copy_from_slice(&mask.to_le_bytes());
        }
        alpha.extend_from_slice(&[3,2,1,42]);
        assert_eq!(dib_raster(&alpha).unwrap().as_raw(), &[1,2,3,42]);
        alpha[112] = 1;
        assert!(dib_raster(&alpha).is_none());
        assert!(dib_raster(&bytes[..bytes.len()-1]).is_none());
        assert!(dib_raster(&dib(40, i32::MAX, 2, 24, 0)).is_none());
        assert!(dib_raster(&dib(40, 1, i32::MIN, 24, 0)).is_none());
        assert!(dib_raster(&dib(40, 1, 1, 8, 0)).is_none());
    }

    #[test]
    fn saved_clipboard_image_png_padding_and_format_rejection() {
        let stream = b"\x89PNG\r\n\x1a\n\0\0\0\0IEND\xaeB\x60\x82";
        let mut padded = stream.to_vec();
        padded.extend_from_slice(b"padding");
        assert_eq!(png_stream(&padded), Some(stream.as_slice()));
        assert!(png_stream(&stream[..19]).is_none());
        assert!(png_stream(b"not a PNG").is_none());
        assert!(normalise(Format::Png, stream).is_none());
        assert!(normalise(Format::Jpeg, stream).is_none());
        assert!(normalise(Format::Webp, stream).is_none());
        let mut oversized = stream.to_vec();
        oversized.resize(MAX_BYTES + 1, 0);
        assert!(normalise(Format::Png, &oversized).is_none());
    }

    #[test]
    fn saved_clipboard_image_jpeg_and_webp_convert_to_png() {
        let pixels = [12u8,34,56, 12,34,56, 12,34,56, 12,34,56];
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 95)
            .encode(&pixels, 2, 2, image::ExtendedColorType::Rgb8).unwrap();
        let mut webp = Vec::new();
        image::codecs::webp::WebPEncoder::new_lossless(&mut webp)
            .write_image(&pixels, 2, 2, image::ExtendedColorType::Rgb8).unwrap();
        for (format, input) in [(Format::Jpeg, jpeg),(Format::Webp, webp)] {
            let png = normalise(format, &input).unwrap();
            assert_eq!(crate::image_media::preview_dimensions(&png, image::ImageFormat::Png), Some((2,2)));
            let mut padded = png.clone();
            padded.extend_from_slice(b"padding");
            assert_eq!(normalise(Format::Png, &padded), Some(png));
        }
    }
}
