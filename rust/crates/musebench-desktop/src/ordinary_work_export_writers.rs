//! Native file encoders for revision-bound saved Work exports.
use super::{HostError, Zeroizing};

/// The scene owner renders straight-alpha sRGB pixels. Dimensions and the
/// complete zlib stream must agree before an encoder can allocate an image.
pub(super) fn encode_saved_pixels(source: &[u8], format: &str) -> Result<Vec<u8>, HostError> {
    use flate2::{Decompress, FlushDecompress, Status};
    let header: &[u8; 8] = source.first_chunk().ok_or(HostError::Rejected)?;
    let width = u32::from_be_bytes(header[..4].try_into().unwrap());
    let height = u32::from_be_bytes(header[4..].try_into().unwrap());
    let pixels = u64::from(width) * u64::from(height);
    if pixels == 0
        || pixels > (32 * 1024 * 1024 - 128 * 1024) / 4
        || width > 32768
        || height > 32768
    {
        return Err(HostError::Rejected);
    }
    let count = pixels as usize;
    let mut rgba = Zeroizing::new(vec![0u8; count * 4 + 1]);
    let mut decoder = Decompress::new(true);
    let stream = &source[8..];
    let status = decoder
        .decompress(stream, &mut rgba, FlushDecompress::Finish)
        .map_err(|_| HostError::Rejected)?;
    if status != Status::StreamEnd
        || decoder.total_in() != stream.len() as u64
        || decoder.total_out() != pixels * 4
    {
        return Err(HostError::Rejected);
    }
    rgba.truncate(count * 4);
    let mut encoded = Vec::new();
    match format {
        "png" => {
            let mut encoder = png::Encoder::new(&mut encoded, width, height);
            encoder.set_depth(png::BitDepth::Eight);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_source_srgb(png::SrgbRenderingIntent::Perceptual);
            let mut writer = encoder.write_header().map_err(|_| HostError::Rejected)?;
            writer
                .write_chunk(png::chunk::sBIT, &[8, 8, 8, 8])
                .map_err(|_| HostError::Rejected)?;
            writer
                .write_image_data(&rgba)
                .map_err(|_| HostError::Rejected)?;
            writer.finish().map_err(|_| HostError::Rejected)?;
        }
        "jpeg" => {
            // The same scene was drawn on opaque white for the JPEG action.
            if rgba.chunks_exact(4).any(|pixel| pixel[3] != 255) {
                return Err(HostError::Rejected);
            }
            let mut encoder = jpeg_encoder::Encoder::new(&mut encoded, 92);
            encoder.set_sampling_factor(jpeg_encoder::SamplingFactor::R_4_2_0);
            // With this encoder's optimized tables the packaged decoder can
            // misread uniform MCU rows. Standard tables decode consistently.
            encoder.set_optimized_huffman_tables(false);
            // Captured from the pinned ordinary canvas writer's default sRGB JPEG.
            encoder
                .add_icc_profile(include_bytes!("work_canvas_srgb.icc"))
                .map_err(|_| HostError::Rejected)?;
            encoder
                .encode(
                    &rgba,
                    width as u16,
                    height as u16,
                    jpeg_encoder::ColorType::Rgba,
                )
                .map_err(|_| HostError::Rejected)?;
        }
        _ => return Err(HostError::Rejected),
    }
    if encoded.len() > 32 * 1024 * 1024 {
        return Err(HostError::Rejected);
    }
    Ok(encoded)
}

pub(super) fn render_saved_subtitles(
    source: &[u8],
    format: &str,
) -> Result<(String, Vec<String>), HostError> {
    use musebench_core::work::captions::{SubtitleCue, render_subtitles};
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct SavedCues {
        timebase: u64,
        cues: Vec<SubtitleCue>,
    }
    let source: SavedCues = serde_json::from_slice(source).map_err(|_| HostError::Rejected)?;
    if !(1..=1_000_000).contains(&source.timebase) {
        return Err(HostError::Rejected);
    }
    let result =
        render_subtitles(source.cues, source.timebase, format).map_err(|_| HostError::Rejected)?;
    if result.0.len() > 4 * 1024 * 1024 {
        return Err(HostError::Rejected);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::super::verify_raster_spool;
    use super::*;
    use serde_json::json;
    use std::io::{Cursor, Write};
    #[test]
    fn saved_scene_pixels_encode_as_png_and_quality_92_jpeg() {
        fn plane(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
            use flate2::{Compression, write::ZlibEncoder};
            let mut bytes = width.to_be_bytes().to_vec();
            bytes.extend(height.to_be_bytes());
            let mut zlib = ZlibEncoder::new(bytes, Compression::fast());
            zlib.write_all(rgba).unwrap();
            zlib.finish().unwrap()
        }
        let transparent = [0, 0, 0, 0, 202, 99, 50, 128];
        let source = plane(2, 1, &transparent);
        let png = encode_saved_pixels(&source, "png").unwrap();
        let reader = png::Decoder::new(Cursor::new(&png)).read_info().unwrap();
        assert_eq!(
            reader.info().srgb,
            Some(png::SrgbRenderingIntent::Perceptual)
        );
        assert_eq!(reader.info().sbit.as_deref(), Some([8u8; 4].as_slice()));
        assert_eq!(
            verify_raster_spool(Cursor::new(&png), "png").unwrap(),
            (2, 1)
        );
        assert_eq!(
            image::load_from_memory(&png).unwrap().to_rgba8().as_raw(),
            &transparent
        );
        assert!(encode_saved_pixels(&source, "jpeg").is_err());
        let source = plane(16, 16, &[227, 177, 152, 255].repeat(256));
        let jpeg = encode_saved_pixels(&source, "jpeg").unwrap();
        use image::ImageDecoder;
        let mut decoder = image::codecs::jpeg::JpegDecoder::new(Cursor::new(&jpeg)).unwrap();
        assert_eq!(
            decoder.icc_profile().unwrap().unwrap().as_slice(),
            include_bytes!("work_canvas_srgb.icc")
        );
        let frame = jpeg
            .windows(2)
            .position(|marker| marker == [0xff, 0xc0])
            .unwrap();
        assert_eq!(
            (jpeg[frame + 11], jpeg[frame + 14], jpeg[frame + 17]),
            (0x22, 0x11, 0x11)
        );
        assert_eq!(
            verify_raster_spool(Cursor::new(&jpeg), "jpeg").unwrap(),
            (16, 16)
        );
        let rgb = image::load_from_memory(&jpeg).unwrap().to_rgb8();
        // The original quality-92 canvas export decodes to exactly this RGB.
        assert!(rgb.pixels().all(|pixel| pixel.0 == [227, 177, 152]));
        let mut trailing = source.clone();
        trailing.push(0);
        assert!(encode_saved_pixels(&trailing, "jpeg").is_err());
        assert!(encode_saved_pixels(&source[..source.len() - 1], "jpeg").is_err());
        assert!(encode_saved_pixels(&plane(1, 1, &transparent), "png").is_err());
        assert!(encode_saved_pixels(&plane(u32::MAX, u32::MAX, &[]), "png").is_err());
    }

    #[test]
    fn saved_subtitle_source_produces_the_final_file_and_warnings_in_rust() {
        let source = serde_json::to_vec(&json!({
            "timebase": 30000, "cues": [
                {"start": 30000, "end": 60000, "text": "Later 世界"},
                {"start": 30, "end": 45000, "text": "First paragraph\n\u{feff}\nSecond paragraph\n"},
            ]
        })).unwrap();
        for (format, expected) in [
            (
                "srt",
                "1\n00:00:00,001 --> 00:00:01,500\nFirst paragraph\nSecond paragraph\n\n2\n00:00:01,000 --> 00:00:02,000\nLater 世界\n",
            ),
            (
                "vtt",
                "WEBVTT\n\n00:00:00.001 --> 00:00:01.500\nFirst paragraph\nSecond paragraph\n\n00:00:01.000 --> 00:00:02.000\nLater 世界\n",
            ),
        ] {
            let (file, warnings) = render_saved_subtitles(&source, format).unwrap();
            assert_eq!(file, expected);
            assert_eq!(
                warnings,
                ["Empty lines inside or at the edges of captions are removed in subtitle exports."]
            );
        }
        let empty = br#"{"timebase":30000,"cues":[]}"#;
        assert_eq!(
            render_saved_subtitles(empty, "srt").unwrap(),
            ("\n".into(), vec![])
        );
        assert_eq!(
            render_saved_subtitles(empty, "vtt").unwrap(),
            ("WEBVTT\n\n\n".into(), vec![])
        );
        assert!(render_saved_subtitles(br#"{"timebase":0,"cues":[]}"#, "srt").is_err());
        assert!(
            render_saved_subtitles(
                br#"{"timebase":30,"cues":[{"start":1,"end":1,"text":"x"}]}"#,
                "vtt"
            )
            .is_err()
        );
    }
}
