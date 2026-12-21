// Inspect static containers before allocating a raster. Match the visual
// tools' supported input formats, including exact container boundaries.
use super::{Call, Reply, INPUT_BYTES, INVALID};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader};
use std::io::Cursor;

type Dimensions = (u32, u32);
const AXIS: u32 = 16_384;

pub(super) fn decode(bytes: &[u8], mime: &str, call: &Call<'_>) -> Reply<DynamicImage> {
    call.check()?;
    if !(12..=INPUT_BYTES).contains(&bytes.len()) {
        return Err(INVALID);
    }
    let (format, dimensions) = match mime {
        "image/png" if bytes.starts_with(b"\x89PNG\r\n\x1a\n") =>
            (ImageFormat::Png, png(bytes, call)?),
        "image/jpeg" if bytes.starts_with(b"\xff\xd8") =>
            (ImageFormat::Jpeg, jpeg(bytes, call)?),
        "image/webp" if bytes.starts_with(b"RIFF") =>
            (ImageFormat::WebP, webp(bytes, call)?),
        _ => return Err(INVALID),
    };
    let (w, h) = dimensions;
    if !(1..=AXIS).contains(&w) || !(1..=AXIS).contains(&h) || w * h > 40_000_000 {
        return Err(INVALID);
    }
    call.check()?;
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(AXIS);
    limits.max_image_height = Some(AXIS);
    limits.max_alloc = Some(320 * 1024 * 1024);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(|_| INVALID)?;
    if decoder.dimensions() != dimensions || decoder.total_bytes() > 320_000_000 {
        return Err(INVALID);
    }
    let orientation = decoder.orientation().map_err(|_| INVALID)?;
    call.check()?;
    let mut image = DynamicImage::from_decoder(decoder).map_err(|_| INVALID)?;
    call.check()?;
    if (image.width(), image.height()) != dimensions {
        return Err(INVALID);
    }
    image.apply_orientation(orientation);
    call.check()?;
    Ok(image)
}

fn field<const N: usize>(bytes: &[u8], offset: usize) -> Reply<[u8; N]> {
    bytes.get(offset..).and_then(|tail| tail.get(..N))
        .and_then(|s| s.try_into().ok()).ok_or(INVALID)
}

const CRC_TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut index = 0;
    while index < 256 {
        let mut value = index as u32;
        let mut bit = 0;
        while bit < 8 {
            value = if value & 1 == 1 { (value >> 1) ^ 0xedb88320 } else { value >> 1 };
            bit += 1;
        }
        table[index] = value;
        index += 1;
    }
    table
};

fn png(bytes: &[u8], call: &Call<'_>) -> Reply<Dimensions> {
    let mut rest = &bytes[8..];
    let mut dimensions = None;
    let mut indexed = false;
    let mut palette = false;
    let mut pixels = false;
    let mut ended = false;
    while rest.len() >= 12 {
        call.check()?;
        let length = u32::from_be_bytes(field(rest, 0)?) as usize;
        let tag = &rest[4..8];
        if length > rest.len() - 12 || !tag.iter().all(u8::is_ascii_alphabetic) {
            return Err(INVALID);
        }
        let mut crc = u32::MAX;
        for group in rest[4..8 + length].chunks(64 * 1024) {
            call.check()?;
            for &byte in group {
                crc = (crc >> 8) ^ CRC_TABLE[usize::from((crc as u8) ^ byte)];
            }
        }
        if !crc != u32::from_be_bytes(field(rest, 8 + length)?)
            || (dimensions.is_none() && tag != b"IHDR")
        {
            return Err(INVALID);
        }
        let data = &rest[8..8 + length];
        match tag {
            b"IHDR" => {
                if length != 13 || dimensions.is_some() {
                    return Err(INVALID);
                }
                let depth_ok = match data[9] {
                    0 => matches!(data[8], 1 | 2 | 4 | 8 | 16),
                    2 | 4 | 6 => matches!(data[8], 8 | 16),
                    3 => matches!(data[8], 1 | 2 | 4 | 8),
                    _ => false,
                };
                if !depth_ok || data[10] != 0 || data[11] != 0 || data[12] > 1 {
                    return Err(INVALID);
                }
                indexed = data[9] == 3;
                dimensions = Some((
                    u32::from_be_bytes(field(data, 0)?), u32::from_be_bytes(field(data, 4)?),
                ));
            }
            b"PLTE" => {
                if pixels || palette || !(1..=768).contains(&length) || length % 3 != 0 {
                    return Err(INVALID);
                }
                palette = true;
            }
            b"IDAT" => {
                if ended || (indexed && !palette) {
                    return Err(INVALID);
                }
                pixels = true;
            }
            b"IEND" if pixels && length == 0 && rest.len() == 12 => {
                return dimensions.ok_or(INVALID);
            }
            b"acTL" | b"fcTL" | b"fdAT" => return Err(INVALID),
            _ if tag[0].is_ascii_uppercase() => return Err(INVALID),
            _ => ended |= pixels,
        }
        rest = &rest[12 + length..];
    }
    Err(INVALID)
}

fn jpeg(bytes: &[u8], call: &Call<'_>) -> Reply<Dimensions> {
    let mut p = 2;
    let mut dimensions = None;
    let mut scan = false;
    while p < bytes.len() {
        call.check()?;
        if bytes[p] != 0xff {
            return Err(INVALID);
        }
        while bytes.get(p) == Some(&0xff) {
            p += 1;
        }
        let marker = *bytes.get(p).ok_or(INVALID)?;
        p += 1;
        if marker == 0xd9 && scan && p == bytes.len() {
            return dimensions.ok_or(INVALID);
        }
        if matches!(marker, 0 | 1 | 0xd0..=0xd9 | 0xdc) {
            return Err(INVALID);
        }
        let length = usize::from(u16::from_be_bytes(field(bytes, p)?));
        if length < 2 || length > bytes.len() - p {
            return Err(INVALID);
        }
        let data = &bytes[p..p + length];
        p += length;
        if (0xc0..=0xcf).contains(&marker) && !matches!(marker, 0xc4 | 0xc8 | 0xcc) {
            if dimensions.is_some() || !matches!(marker, 0xc0..=0xc2) || length < 8
                || data[2] != 8 || !matches!(data[7], 1 | 3 | 4)
                || length != 8 + 3 * usize::from(data[7])
            {
                return Err(INVALID);
            }
            dimensions = Some((
                u32::from(u16::from_be_bytes(field(data, 5)?)),
                u32::from(u16::from_be_bytes(field(data, 3)?)),
            ));
        }
        if marker != 0xda {
            continue;
        }
        if dimensions.is_none() || length < 6 || length != 6 + 2 * usize::from(data[2]) {
            return Err(INVALID);
        }
        scan = true;
        // Entropy-coded segments may contain stuffed bytes and restart markers.
        while p < bytes.len() {
            if p % 65536 == 0 {
                call.check()?;
            }
            if bytes[p] != 0xff {
                p += 1;
                continue;
            }
            let start = p;
            while bytes.get(p) == Some(&0xff) {
                p += 1;
            }
            if matches!(bytes.get(p).copied(), Some(0 | 0xd0..=0xd7)) {
                p += 1;
            } else {
                p = start;
                break;
            }
        }
    }
    Err(INVALID)
}

fn webp(bytes: &[u8], call: &Call<'_>) -> Reply<Dimensions> {
    if &bytes[8..12] != b"WEBP" || u32::from_le_bytes(field(bytes, 4)?) as usize != bytes.len() - 8 {
        return Err(INVALID);
    }
    let mut rest = &bytes[12..];
    let mut canvas = None;
    let mut dimensions = None;
    while !rest.is_empty() {
        call.check()?;
        let length = u32::from_le_bytes(field(rest, 4)?) as usize;
        if length > rest.len() - 8 {
            return Err(INVALID);
        }
        let data = &rest[8..8 + length];
        match &rest[..4] {
            b"VP8X" => {
                if rest.len() != bytes.len() - 12 || length != 10
                    || data[0] & 0xc3 != 0 || data[1..4] != [0; 3]
                {
                    return Err(INVALID);
                }
                let size = |i: usize| 1 + u32::from_le_bytes([data[i], data[i + 1], data[i + 2], 0]);
                canvas = Some((size(4), size(7)));
            }
            b"VP8 " => {
                if dimensions.is_some() || length < 10 || data[0] & 1 != 0
                    || data[3..6] != [0x9d, 0x01, 0x2a]
                {
                    return Err(INVALID);
                }
                dimensions = Some((
                    u32::from(u16::from_le_bytes(field(data, 6)?) & 0x3fff),
                    u32::from(u16::from_le_bytes(field(data, 8)?) & 0x3fff),
                ));
            }
            b"VP8L" => {
                if dimensions.is_some() || length < 5 || data[0] != 0x2f || data[4] & 0xe0 != 0 {
                    return Err(INVALID);
                }
                let bits = u32::from_le_bytes(field(data, 1)?);
                dimensions = Some((1 + (bits & 0x3fff), 1 + ((bits >> 14) & 0x3fff)));
            }
            b"ANIM" | b"ANMF" => return Err(INVALID),
            _ => {}
        }
        rest = rest.get(8 + length + (length & 1)..).ok_or(INVALID)?;
    }
    if canvas.is_some() && canvas != dimensions {
        return Err(INVALID);
    }
    dimensions.ok_or(INVALID)
}
