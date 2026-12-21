//! Strict, single-frame GIF admission for individual Sites image imports.
//! Other image entry points are intentionally unaffected.
use std::io::Cursor;

const MAX_PIXELS: u64 = 16_000_000;
const MAX_BYTES: usize = 5 * 1024 * 1024;

pub(super) fn admitted(bytes: &[u8]) -> bool {
    dimensions(bytes).is_some()
}

pub(super) fn dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() > MAX_BYTES || !matches!(bytes.get(..6)?, b"GIF87a" | b"GIF89a") {
        return None;
    }
    let u16_at = |i: usize| -> Option<u16> {
        Some(u16::from_le_bytes([*bytes.get(i)?, *bytes.get(i + 1)?]))
    };
    let width = u32::from(u16_at(6)?);
    let height = u32::from(u16_at(8)?);
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) > MAX_PIXELS {
        return None;
    }
    let packed = *bytes.get(10)?;
    let global = packed & 0x80 != 0;
    let mut i = 13usize;
    if global {
        i = i.checked_add(3usize << (usize::from(packed & 7) + 1))?;
    }
    if i > bytes.len() {
        return None;
    }
    let mut control = false;
    let mut transparent = None;
    let mut colors = 0usize;
    let mut frame = false;
    loop {
        match *bytes.get(i)? {
            // A single transparency control is supported. Reject unsupported disposal, timing,
            // user-input, reserved bits and all other extensions conservatively.
            0x21 if !frame && !control => {
                let c = bytes.get(i..i.checked_add(8)?)?;
                if c[1] != 0xf9
                    || c[2] != 4
                    || c[3] & 0xfa != 0
                    || c[4] != 0
                    || c[5] != 0
                    || c[7] != 0
                {
                    return None;
                }
                if c[3] & 1 != 0 {
                    transparent = Some(usize::from(c[6]));
                }
                control = true;
                i += 8;
            }
            0x2c if !frame => {
                let d = bytes.get(i..i.checked_add(10)?)?;
                let left = u32::from(u16::from_le_bytes([d[1], d[2]]));
                let top = u32::from(u16::from_le_bytes([d[3], d[4]]));
                let w = u32::from(u16::from_le_bytes([d[5], d[6]]));
                let h = u32::from(u16::from_le_bytes([d[7], d[8]]));
                if w == 0
                    || h == 0
                    || left.checked_add(w)? > width
                    || top.checked_add(h)? > height
                    || d[9] & 0x18 != 0
                {
                    return None;
                }
                let local = d[9] & 0x80 != 0;
                if !global && !local {
                    return None;
                }
                colors = 1usize << (usize::from(if local { d[9] & 7 } else { packed & 7 }) + 1);
                if transparent.is_some_and(|index| index >= colors) {
                    return None;
                }
                i += 10;
                if local {
                    i = i.checked_add(3usize << (usize::from(d[9] & 7) + 1))?;
                }
                if !(2..=8).contains(bytes.get(i)?) {
                    return None;
                }
                i += 1;
                loop {
                    let n = usize::from(*bytes.get(i)?);
                    i += 1;
                    if n == 0 {
                        break;
                    }
                    i = i.checked_add(n)?;
                    if i > bytes.len() {
                        return None;
                    }
                }
                frame = true;
            }
            0x3b if frame && i + 1 == bytes.len() => break,
            _ => return None,
        }
    }
    // Parse and fully decompress the image, with frame containment and a strict
    // LZW end code. The structural pass above accounts for every input byte.
    let mut options = gif::DecodeOptions::new();
    options.check_frame_consistency(true);
    options.check_lzw_end_code(true);
    options.set_memory_limit(gif::MemoryLimit::Bytes(std::num::NonZeroU64::new(
        128 * 1024 * 1024,
    )?));
    let mut decoder = options.read_info(Cursor::new(bytes)).ok()?;
    if decoder.width() != width as u16 || decoder.height() != height as u16 {
        return None;
    }
    let decoded = decoder.read_next_frame().ok()??;
    if decoded
        .buffer
        .iter()
        .any(|&index| usize::from(index) >= colors)
    {
        return None;
    }
    if decoder.read_next_frame().ok()?.is_some() {
        return None;
    }
    Some((width, height))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn encoded(frames: usize) -> Vec<u8> {
        let mut bytes = Vec::new();
        {
            let mut encoder =
                gif::Encoder::new(&mut bytes, 1, 1, &[0, 0, 0, 255, 255, 255]).unwrap();
            for _ in 0..frames {
                let mut frame = gif::Frame::default();
                frame.width = 1;
                frame.height = 1;
                frame.buffer = vec![0].into();
                encoder.write_frame(&frame).unwrap();
            }
        }
        bytes
    }
    #[::core::prelude::v1::test]
    fn static_gif_rejects_indices_outside_the_active_palette() {
        let mut invalid_pixel = Vec::new();
        {
            let mut encoder =
                gif::Encoder::new(&mut invalid_pixel, 1, 1, &[0, 0, 0, 255, 255, 255]).unwrap();
            let mut frame = gif::Frame::default();
            frame.width = 1;
            frame.height = 1;
            frame.buffer = vec![2].into();
            encoder.write_frame(&frame).unwrap();
        }
        assert!(!admitted(&invalid_pixel));
        let mut invalid_transparency = encoded(1);
        let control = invalid_transparency
            .windows(2)
            .position(|b| b == [0x21, 0xf9])
            .unwrap();
        invalid_transparency[control + 3] |= 1;
        invalid_transparency[control + 6] = 2;
        assert!(!admitted(&invalid_transparency));
        assert!(admitted(&encoded(1)));
    }
    #[::core::prelude::v1::test]
    fn static_gif_requires_one_complete_bounded_frame() {
        let good = encoded(1);
        assert_eq!(dimensions(&good), Some((1, 1)));
        assert!(!admitted(&encoded(2)));
        let mut trailing = good.clone();
        trailing.push(0);
        assert!(!admitted(&trailing));
        assert!(!admitted(&good[..good.len() - 1]));
        let mut broken = good.clone();
        let image = broken.windows(2).position(|b| b == [0x21, 0xf9]).unwrap() + 8;
        broken[image + 10] = 1;
        assert!(!admitted(&broken));
        let mut extension = good.clone();
        let control = extension
            .windows(2)
            .position(|b| b == [0x21, 0xf9])
            .unwrap();
        extension.splice(control..control, [0x21, 0xfe, 0]);
        assert!(!admitted(&extension));
        let mut huge = good.clone();
        huge[6..10].copy_from_slice(&[0xff, 0xff, 0xff, 0xff]);
        assert!(!admitted(&huge));
        assert!(!admitted(&vec![0; MAX_BYTES + 1]));
    }
}
