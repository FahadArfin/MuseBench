//! Bounded image decoding and local annotation rendering shared by ordinary desktop modes.
/// Inspect the same supported image format before handing bytes to GPUI's
/// decoder. A decoded frame may rotate, but rotation preserves pixel count.
/// Animated WebP is refused here because GPUI retains every decoded frame.
pub fn preview_dimensions(bytes: &[u8], format: image::ImageFormat) -> Option<(u32, u32)> {
    use image::ImageDecoder;
    use std::io::Cursor;

    if bytes.is_empty() || bytes.len() > 8 * 1024 * 1024 {
        return None;
    }
    let dimensions = if format == image::ImageFormat::WebP {
        // Some decoders accept a still frame followed by animation chunks.
        // Refuse those before passing a preview to GPUI's separate decoder.
        if !musebench_core::work::source_transfer::valid_static_webp_container(bytes) {
            return None;
        }
        let decoder = image::codecs::webp::WebPDecoder::new(Cursor::new(bytes)).ok()?;
        if decoder.has_animation() {
            return None;
        }
        decoder.dimensions()
    } else if matches!(format, image::ImageFormat::Png | image::ImageFormat::Jpeg) {
        let mut reader = image::ImageReader::with_format(Cursor::new(bytes), format);
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(16_000_000);
        limits.max_image_height = Some(16_000_000);
        limits.max_alloc = Some(16 * 1024 * 1024);
        reader.limits(limits);
        reader.into_dimensions().ok()?
    } else {
        return None;
    };
    let (width, height) = dimensions;
    (width > 0 && height > 0 && u64::from(width) * u64::from(height) <= 16_000_000)
        .then_some(dimensions)
}

pub fn decode_raster(bytes: &[u8], mime: &str) -> Option<image::DynamicImage> {
    use image::ImageDecoder;
    let format = match mime {
        "image/png" => image::ImageFormat::Png,
        "image/jpeg" => image::ImageFormat::Jpeg,
        "image/webp" => image::ImageFormat::WebP,
        _ => return None,
    };
    if image::guess_format(bytes).ok() != Some(format)
        || preview_dimensions(bytes, format).is_none()
    {
        return None;
    }
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(bytes), format);
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().ok()?;
    let orientation = decoder.orientation().ok()?;
    let mut raster = image::DynamicImage::from_decoder(decoder).ok()?;
    raster.apply_orientation(orientation);
    Some(raster)
}

/// Work transfer validates the actual encoded raster, not just its extension.
pub(crate) fn valid_owned_work_input_image(kind: musebench_core::work::source_transfer::OwnedSourceKind, bytes: &[u8]) -> bool {
    use musebench_core::work::source_transfer::OwnedSourceKind;
    let mime = match kind {
        OwnedSourceKind::Png => "image/png",
        OwnedSourceKind::Jpeg => "image/jpeg",
        OwnedSourceKind::Webp => "image/webp",
        OwnedSourceKind::Text => return false,
    };
    decode_raster(bytes, mime).is_some()
}

#[cfg(test)]
mod owned_work_webp_tests {
    use super::*;
    use image::ImageEncoder;
    use musebench_core::work::source_transfer::OwnedSourceKind;

    #[test]
    fn owned_work_webp_requires_static_exact_fully_decoded_image() {
        let mut webp = Vec::new();
        image::codecs::webp::WebPEncoder::new_lossless(&mut webp)
            .write_image(&[255, 0, 0, 255], 1, 1, image::ExtendedColorType::Rgba8)
            .unwrap();
        assert!(valid_owned_work_input_image(OwnedSourceKind::Webp, &webp));
        assert_eq!(&webp[12..16], b"VP8L");
        let mut invalid_payload = webp.clone();
        invalid_payload[20] = 0;
        assert!(musebench_core::work::source_transfer::valid_static_webp_container(&invalid_payload));
        assert!(!valid_owned_work_input_image(OwnedSourceKind::Webp, &invalid_payload));
        let mut trailing = webp.clone();
        trailing.push(0);
        assert!(!valid_owned_work_input_image(OwnedSourceKind::Webp, &trailing));
        let mut truncated = webp.clone();
        truncated.pop();
        assert!(!valid_owned_work_input_image(OwnedSourceKind::Webp, &truncated));
        let mut animation = webp.clone();
        animation.extend_from_slice(b"ANIM\x00\x00\x00\x00");
        let size = (animation.len() - 8) as u32;
        animation[4..8].copy_from_slice(&size.to_le_bytes());
        assert!(!valid_owned_work_input_image(OwnedSourceKind::Webp, &animation));
        assert!(preview_dimensions(&animation, image::ImageFormat::WebP).is_none());
        assert!(!valid_owned_work_input_image(OwnedSourceKind::Webp, b"RIFF\x04\x00\x00\x00WEBP"));
    }
}

mod raster {
    include!("image_annotation_raster.rs");
}
pub use raster::composite_png;

// Third-party images enter immutable imported-chat storage only after a full,
// bounded raster decode. Animated formats are excluded from this still-image path.
pub(crate) fn valid_import_image(bytes: &[u8], mime: &str) -> bool {
    if mime == "image/png" {
        let Ok(decoder) = image::codecs::png::PngDecoder::new(std::io::Cursor::new(bytes)) else {
            return false;
        };
        if decoder.is_apng().unwrap_or(true) { return false; }
    }
    decode_raster(bytes, mime).is_some()
}
