//! Logical buffer accounting before motion prepares its retained image data.
use image::ImageDecoder as _;
use musebench_core::work::{artboard_export::HTML_LIMIT, document_print::source::Saved};
use std::{collections::HashSet, io::Cursor};

// Existing artboard validation permits 64 million decoded pixels. Use its
// RGBA equivalent for the combined buffers owned or requested by this job.
const BUFFER_BUDGET: u64 = 64_000_000 * 4;
const MAX_DIMENSION: u32 = 16384;
const SHEET_PIXELS: u64 = 4_000_000;

struct Account {
    raster: u64,
    encoded: u64,
    largest_encoding: u64,
}
impl Account {
    fn new(sheet_pixels: u64) -> Result<Self, String> {
        // A decoded 16-bit PNG may coexist with its RGBA8 conversion and
        // the cropped RGBA8 frame. The capture's canvas is smaller than this.
        let raster = sheet_pixels
            .checked_mul(16)
            .ok_or("Motion buffer budget exceeded")?;
        let account = Self {
            raster,
            encoded: 0,
            largest_encoding: 0,
        };
        account.check()?;
        Ok(account)
    }
    fn check(&self) -> Result<(), String> {
        // The prepared HTML, its copy, a frame/tile under construction and
        // retained font CSS are each bounded by the existing HTML limit.
        let peak = self
            .raster
            .checked_add(self.encoded)
            .and_then(|n| n.checked_add(self.largest_encoding))
            .and_then(|n| n.checked_add((HTML_LIMIT as u64) * 4));
        if peak.is_none_or(|n| n > BUFFER_BUDGET) {
            return Err("Motion buffer budget exceeded".into());
        }
        Ok(())
    }
    fn image(&mut self, pixels: u64, bytes_per_pixel: u8, encoded: u64) -> Result<(), String> {
        self.raster = pixels
            .checked_mul(u64::from(bytes_per_pixel.max(4)))
            .and_then(|n| self.raster.checked_add(n))
            .ok_or("Motion buffer budget exceeded")?;
        self.encoded = self
            .encoded
            .checked_add(encoded)
            .ok_or("Motion buffer budget exceeded")?;
        self.largest_encoding = self.largest_encoding.max(encoded);
        self.check()
    }
}

pub(super) fn preflight(saved: &Saved, width: u32, height: u32) -> Result<(), String> {
    if !(16..=1920).contains(&width)
        || !(16..=1920).contains(&height)
        || width % 2 != 0
        || height % 2 != 0
    {
        return Err("Choose even dimensions within the selected motion format limit".into());
    }
    let frame_pixels = u64::from(width) * u64::from(height);
    let rows = (8192 / u64::from(height))
        .min(SHEET_PIXELS / frame_pixels)
        .max(1);
    let mut account = Account::new(frame_pixels * rows)?;
    let mut seen = HashSet::new();
    let scenes = saved.document["data"]["scenes"]
        .as_array()
        .ok_or("Missing motion scenes")?;
    for scene in scenes {
        let nodes = scene["nodes"].as_array().ok_or("Missing motion objects")?;
        for node in nodes.iter().filter(|n| n["type"] == "image") {
            let id = node["assetId"]
                .as_str()
                .ok_or("Missing managed motion image")?;
            if !seen.insert(id) {
                continue;
            }
            let media = saved.assets.get(id).ok_or("Missing managed motion image")?;
            inspect_image(&media.bytes, &media.media_type, &mut account)?;
        }
    }
    Ok(())
}

fn inspect_image(bytes: &[u8], media_type: &str, account: &mut Account) -> Result<(), String> {
    let format = match media_type {
        "image/png" => image::ImageFormat::Png,
        "image/jpeg" => image::ImageFormat::Jpeg,
        "image/webp" => image::ImageFormat::WebP,
        _ => return Err("Convert this motion image to a supported raster before exporting".into()),
    };
    if bytes.len() > HTML_LIMIT * 3 / 4 {
        return Err("Convert this motion image to a supported raster before exporting".into());
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_DIMENSION);
    limits.max_image_height = Some(MAX_DIMENSION);
    limits.max_alloc = Some(BUFFER_BUDGET);
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(limits);
    let decoder = reader
        .into_decoder()
        .map_err(|_| "Motion image dimensions unavailable")?;
    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 || w > MAX_DIMENSION || h > MAX_DIMENSION {
        return Err("Motion image dimensions exceed limit".into());
    }
    let prefix = format!("data:{};base64,", media_type).len();
    let encoded = bytes
        .len()
        .div_ceil(3)
        .checked_mul(4)
        .and_then(|n| n.checked_add(prefix))
        .ok_or("Motion buffer budget exceeded")?;
    account.image(
        u64::from(w) * u64::from(h),
        decoder.color_type().bytes_per_pixel(),
        encoded as u64,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn motion_image_headers_account_for_real_png_before_preparation() {
        use image::ImageEncoder as _;
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(&[255; 16], 2, 2, image::ExtendedColorType::Rgba8)
            .unwrap();
        let mut account = Account::new(1).unwrap();
        inspect_image(&png, "image/png", &mut account).unwrap();
        assert_eq!(account.raster, 16 + 16);
        assert!(account.encoded >= png.len() as u64);
        assert!(inspect_image(&png[..8], "image/png", &mut account).is_err());
    }

    #[::core::prelude::v1::test]
    fn motion_buffer_account_includes_retained_and_temporary_encodings() {
        let mut account = Account::new(4_000_000).unwrap();
        account.image(1_000_000, 8, 20_000_000).unwrap();
        account.image(1_000_000, 4, 20_000_000).unwrap();
        assert_eq!(account.raster, 76_000_000);
        assert_eq!(account.encoded, 40_000_000);
        assert_eq!(account.largest_encoding, 20_000_000);
        assert!(account.image(30_000_000, 4, 1).is_err());
        assert!(Account::new(u64::MAX).is_err());
    }
}
