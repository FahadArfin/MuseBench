//! In-memory AVIF still images using the selected profile's restricted WebView2 decoder.
use super::Deadline;
use image::RgbaImage;
const DAMAGED: &str = "This AVIF image is damaged or uses an unsupported AV1 profile.";
const CODEC: &str = "The private AVIF image renderer is unavailable. The file cannot be shown with verified color and transparency.";
const SEQUENCE: &str = "Animated AVIF sequences cannot be previewed in this viewer.";
const SIZE: &str = "This AVIF exceeds the supported preview dimensions.";
type Result<T> = std::result::Result<T, &'static str>;
fn take<'a>(src: &mut &'a [u8], n: usize) -> Result<&'a [u8]> {
    let (head, tail) = src.split_at_checked(n).ok_or(DAMAGED)?;
    *src = tail;
    Ok(head)
}
fn u32be(src: &[u8]) -> Result<u32> {
    Ok(u32::from_be_bytes(src.try_into().map_err(|_| DAMAGED)?))
}
fn boxes<'a>(
    mut bytes: &'a [u8],
    count: &mut usize,
    mut visit: impl FnMut(&[u8], &'a [u8], &mut usize) -> Result<()>,
) -> Result<()> {
    while !bytes.is_empty() {
        *count = count.checked_add(1).filter(|c| *c <= 8192).ok_or(DAMAGED)?;
        let remaining = bytes.len();
        let length = u32be(take(&mut bytes, 4)?)?;
        let kind = take(&mut bytes, 4)?;
        let (size, header) = match length {
            0 => (remaining, 8),
            1 => (
                usize::try_from(u64::from_be_bytes(
                    take(&mut bytes, 8)?.try_into().map_err(|_| DAMAGED)?,
                ))
                .map_err(|_| DAMAGED)?,
                16,
            ),
            n => (n as usize, 8),
        };
        let payload = take(&mut bytes, size.checked_sub(header).ok_or(DAMAGED)?)?;
        visit(kind, payload, count)?;
    }
    Ok(())
}
fn remaining_item_locations(mut s: &[u8]) -> Result<()> {
    let version = *take(&mut s, 4)?.first().ok_or(DAMAGED)?;
    if version > 2 {
        return Err(DAMAGED);
    }
    let sizes = take(&mut s, 2)?;
    let (offset, length, base, index) =
        (sizes[0] >> 4, sizes[0] & 15, sizes[1] >> 4, sizes[1] & 15);
    if [offset, length, base, index].iter().any(|&n| n > 8) {
        return Err(DAMAGED);
    }
    let word = |p: &[u8]| usize::from(u16::from_be_bytes([p[0], p[1]]));
    let items = if version == 2 {
        u32be(take(&mut s, 4)?)? as usize
    } else {
        word(take(&mut s, 2)?)
    };
    if items > 8192 {
        return Err(DAMAGED);
    }
    for _ in 0..items {
        take(&mut s, if version == 2 { 4 } else { 2 })?;
        if version > 0 && word(take(&mut s, 2)?) > 1 {
            return Err(DAMAGED);
        }
        if word(take(&mut s, 2)?) != 0 {
            return Err(DAMAGED);
        } // Only this held file may supply bytes.
        take(&mut s, base as usize)?;
        let extents = word(take(&mut s, 2)?);
        let extent_width = usize::from(offset)
            + usize::from(length)
            + if version > 0 { usize::from(index) } else { 0 };
        take(&mut s, extents.checked_mul(extent_width).ok_or(DAMAGED)?)?;
    }
    if !s.is_empty() {
        return Err(DAMAGED);
    }
    Ok(())
}
fn dimensions(w: u32, h: u32, remaining: u64) -> Result<()> {
    if w == 0 || h == 0 {
        return Err(DAMAGED);
    }
    if u64::from(w) * u64::from(h) > remaining.min(16 * 1024 * 1024) {
        return Err(SIZE);
    }
    Ok(())
}
fn inspect(bytes: &[u8], remaining: u64) -> Result<()> {
    if bytes.len() > 40 * 1024 * 1024 {
        return Err(SIZE);
    }
    let mut count = 0;
    let (mut avif, mut metadata, mut spatial, mut locations) = (false, false, false, false);
    boxes(bytes, &mut count, |kind, data, count| {
        match kind {
            b"ftyp" => {
                if data.len() < 8 || data.len() % 4 != 0 {
                    return Err(DAMAGED);
                }
                let mut brands = data[..4].chunks_exact(4).chain(data[8..].chunks_exact(4));
                avif = brands.clone().any(|b| b == b"avif");
                if brands.any(|b| b == b"avis") {
                    return Err(SEQUENCE);
                }
            }
            b"moov" => return Err(SEQUENCE),
            b"meta" => {
                if metadata || data.get(..4) != Some(&[0, 0, 0, 0]) {
                    return Err(DAMAGED);
                }
                metadata = true;
                boxes(&data[4..], count, |item, d, count| {
                    match item {
                        b"iloc" => {
                            remaining_item_locations(d)?;
                            locations = true;
                        }
                        b"iprp" => boxes(d, count, |k, d, count| {
                            if k == b"ipco" {
                                boxes(d, count, |k, d, _| {
                                    if k == b"ispe" {
                                        if d.len() != 12 || d[..4] != [0, 0, 0, 0] {
                                            return Err(DAMAGED);
                                        }
                                        dimensions(u32be(&d[4..8])?, u32be(&d[8..])?, remaining)?;
                                        spatial = true;
                                    }
                                    Ok(())
                                })?;
                            }
                            Ok(())
                        })?,
                        b"dinf" => boxes(d, count, |k, d, count| {
                            if k != b"dref" || d.len() < 8 {
                                return Err(DAMAGED);
                            }
                            let n = u32be(&d[4..8])?;
                            let mut seen = 0;
                            boxes(&d[8..], count, |k, d, _| {
                                if k != b"url " || d != [0, 0, 0, 1] {
                                    return Err(DAMAGED);
                                }
                                seen += 1;
                                Ok(())
                            })?;
                            if n != seen {
                                return Err(DAMAGED);
                            }
                            Ok(())
                        })?,
                        _ => {}
                    }
                    Ok(())
                })?;
            }
            _ => {}
        }
        Ok(())
    })?;
    if !avif || !metadata || !spatial || !locations {
        return Err(DAMAGED);
    }
    Ok(())
}
pub(super) fn decode(bytes: &[u8], budget: &Deadline, remaining: u64) -> Result<RgbaImage> {
    budget.check()?;
    inspect(bytes, remaining)?;
    let profile = budget.codec_profile.clone().ok_or(CODEC)?;
    let renderer = crate::work_pdf_render::avif::Request::new(
        bytes,
        profile,
        remaining,
        budget.until,
        budget.live.clone(),
    );
    let output = renderer.render().map_err(|reason| {
        #[cfg(test)]
        eprintln!("AVIF renderer: {reason}");
        if reason.contains("pixel limit") {
            SIZE
        } else {
            CODEC
        }
    })?;
    let width = u32be(output.get(..4).ok_or(DAMAGED)?)?;
    let height = u32be(output.get(4..8).ok_or(DAMAGED)?)?;
    dimensions(width, height, remaining)?;
    if output.len() != 8 + width as usize * height as usize * 4 {
        return Err(DAMAGED);
    }
    budget.check()?;
    let mut rgba = output;
    rgba.drain(..8);
    RgbaImage::from_raw(width, height, rgba).ok_or(DAMAGED)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        path::PathBuf,
        sync::{Arc, atomic::AtomicBool},
    };

    #[test]
    fn avif_metadata_distinguishes_invalid_and_oversized_dimensions() {
        fn atom(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
            let mut bytes = Vec::new();
            bytes.extend_from_slice(&((body.len() + 8) as u32).to_be_bytes());
            bytes.extend_from_slice(kind);
            bytes.extend_from_slice(body);
            bytes
        }
        fn fixture(w: u32, h: u32) -> Vec<u8> {
            let mut ispe = vec![0; 4];
            ispe.extend_from_slice(&w.to_be_bytes());
            ispe.extend_from_slice(&h.to_be_bytes());
            let ipco = atom(b"ipco", &atom(b"ispe", &ispe));
            let mut meta = vec![0; 4];
            meta.extend_from_slice(&atom(b"iloc", &[0; 8]));
            meta.extend_from_slice(&atom(b"iprp", &ipco));
            let mut result = atom(b"ftyp", b"avif\0\0\0\0");
            result.extend_from_slice(&atom(b"meta", &meta));
            result
        }
        assert_eq!(inspect(&fixture(0, 2), 4), Err(DAMAGED));
        assert_eq!(inspect(&fixture(2, 0), 4), Err(DAMAGED));
        assert_eq!(inspect(&fixture(2, 2), 3), Err(SIZE));
        assert_eq!(inspect(&fixture(2, 2), 4), Ok(()));
        assert_eq!(inspect(&fixture(4096, 4096), u64::MAX), Ok(()));
        assert_eq!(inspect(&fixture(4097, 4096), u64::MAX), Err(SIZE));
    }

    #[test]
    #[ignore = "prepare original Electron pixels with scripts/rust-migration/test-native-avif.mjs"]
    fn original_chromium_avif_stills_orientation_and_alpha() {
        let dir = PathBuf::from(
            std::env::var_os("MUSEBENCH_AVIF_ORIGINAL").expect("original fixture directory"),
        );
        let report: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.join("original.json")).unwrap()).unwrap();
        assert_eq!(report["files"].as_array().unwrap().len(), 3);
        use musebench_platform::{
            ordinary_admission::{OrdinaryLaunchIntent, UnverifiedOwnerClaim},
            ordinary_profile::OrdinaryProfile,
        };
        let directory = dir.join(format!(
            "native-profile-{}-{}",
            std::process::id(),
            chrono::Utc::now().timestamp_micros()
        ));
        let intent = OrdinaryLaunchIntent::parse(
            &[
                "--ordinary-code".into(),
                "--new-native-data-dir".into(),
                directory.to_str().unwrap().into(),
            ],
            UnverifiedOwnerClaim {
                generation: Some("avif-original"),
                capability: Some(&"9".repeat(64)),
            },
        )
        .unwrap();
        let profile =
            Arc::new(OrdinaryProfile::create(intent.profile_request(), intent.scope()).unwrap());
        for row in report["files"].as_array().unwrap() {
            let name = row["name"].as_str().unwrap();
            assert!(["chart.avif", "rotated.avif", "alpha.avif"].contains(&name));
            let source = std::fs::read(dir.join("project").join(name)).unwrap();
            let original = std::fs::read(dir.join(format!("{name}.rgba"))).unwrap();
            let budget =
                Deadline::new(Arc::new(AtomicBool::new(true))).with_profile(profile.clone());
            assert_eq!(inspect(&source, 100), Err(SIZE));
            let snapshot = super::super::Snapshot::from_held(
                std::fs::File::open(dir.join("project").join(name)).unwrap(),
                &budget,
            )
            .unwrap();
            assert_eq!(snapshot.name, name);
            let super::super::Content::Picture(decoded) = snapshot.content else {
                panic!("Regular document viewer did not select the picture player");
            };
            assert_eq!(decoded.frame_count(), 1);
            assert_eq!(u64::from(decoded.width), row["width"].as_u64().unwrap());
            assert_eq!(u64::from(decoded.height), row["height"].as_u64().unwrap());
            let frame = decoded.first_frame();
            let bgra = frame.as_bytes(0).unwrap();
            assert_eq!(original.len(), bgra.len());
            let (mut delta, mut max, mut alpha_max) = (0u64, 0u8, 0u8);
            for (expected, actual) in original.chunks_exact(4).zip(bgra.chunks_exact(4)) {
                for i in 0..3 {
                    let difference = expected[i].abs_diff(actual[2 - i]);
                    max = max.max(difference);
                    delta += u64::from(difference);
                }
                alpha_max = alpha_max.max(expected[3].abs_diff(actual[3]));
            }
            let mean = delta as f64 / (3.0 * f64::from(decoded.width) * f64::from(decoded.height));
            println!(
                "{name}: {}x{}; mean RGB difference {:.3}, maximum {}, alpha maximum {}",
                decoded.width, decoded.height, mean, max, alpha_max
            );
            assert!(
                max == 0 && alpha_max == 0,
                "Original Chromium pixels differ for {name}"
            );
        }
    }
}
