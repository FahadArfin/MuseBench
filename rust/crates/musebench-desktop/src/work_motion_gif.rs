#[path = "work_motion_budget.rs"]
mod budget;

use super::h264;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use image::{
    AnimationDecoder, Delay, Frame, ImageDecoder,
    codecs::gif::{GifDecoder, GifEncoder, Repeat},
};
use musebench_core::work::{artboard_export::motion::Plan, document_print::source::Saved};
use std::{
    io::{self, BufReader, Cursor, Write},
    time::{Duration, Instant},
};

const LIMIT: usize = 64 * 1024 * 1024;
const RENDER_BUDGET: u64 = 2 * 1024 * 1024 * 1024;
const SHEET_PIXELS: u64 = 4_000_000;
const SHEET_ALLOC: u64 = 64 * 1024 * 1024;
#[derive(Default)]
struct Output(Vec<u8>);
impl Write for Output {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self
            .0
            .len()
            .checked_add(buf.len())
            .is_none_or(|n| n > LIMIT)
        {
            return Err(io::Error::other("Motion GIF exceeds 64 MiB"));
        }
        self.0.extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
fn ticks(frame: usize, rate: u32) -> u32 {
    (frame as u32 * 100 + rate / 2) / rate
}
fn delay_at(frame: usize, rate: u32) -> u32 {
    ticks(frame + 1, rate) - ticks(frame, rate)
}

pub(crate) fn render(
    saved: &Saved,
    width: u32,
    height: u32,
    fps: u32,
    current: &impl Fn() -> bool,
) -> Result<Vec<u8>, String> {
    budget::preflight(saved, width, height)?;
    let plan = Plan::new(
        saved,
        width,
        height,
        fps,
        |b| STANDARD.encode(b),
        crate::work_artboard_capture::inter_css,
    )?;
    let end = Instant::now() + Duration::from_secs(600);
    let check = || {
        if Instant::now() > end || !current() {
            Err("Motion GIF export stopped")
        } else {
            Ok(())
        }
    };
    let mut out = Output::default();
    {
        let mut writer = GifEncoder::new(&mut out);
        writer
            .set_repeat(Repeat::Infinite)
            .map_err(|_| "Could not initialize the motion GIF")?;
        visit_frames(saved, &plan, &check, |frame, src| {
            let delay = Delay::from_numer_denom_ms(delay_at(frame, fps) * 10, 1);
            writer
                .encode_frame(Frame::from_parts(src, 0, 0, delay))
                .map_err(|_| "Motion GIF encoding failed or exceeded 64 MiB")?;
            Ok(())
        })?;
    }
    if out.0.last() != Some(&0x3b) {
        return Err("Motion GIF was incomplete".into());
    }
    let reader = GifDecoder::new(BufReader::new(Cursor::new(&out.0)))
        .map_err(|_| "Motion GIF could not be reopened")?;
    let mut count = 0;
    for image in reader.into_frames() {
        check()?;
        let sample = image.map_err(|_| "Motion GIF frame could not be reopened")?;
        if sample.buffer().dimensions() != (width, height)
            || sample.delay() != Delay::from_numer_denom_ms(delay_at(count, fps) * 10, 1)
        {
            return Err("Motion GIF dimensions or frame duration changed".into());
        }
        count += 1;
    }
    if count != plan.count {
        return Err("Motion GIF frame count changed".into());
    }
    Ok(out.0)
}

pub(super) fn mp4(
    saved: &Saved,
    width: u32,
    height: u32,
    fps: u32,
    current: &(impl Fn() -> bool + Sync),
) -> Result<Vec<u8>, String> {
    std::thread::scope(|scope| {
        scope
            .spawn(move || {
                budget::preflight(saved, width, height)?;
                let plan = Plan::for_format(
                    saved,
                    musebench_core::work::artboard_export::motion::Container::Mp4,
                    width,
                    height,
                    fps,
                    |b| STANDARD.encode(b),
                    crate::work_artboard_capture::inter_css,
                )?;
                let deadline = Instant::now() + Duration::from_secs(600);
                let check = || {
                    if Instant::now() > deadline || !current() {
                        Err("Motion MP4 export stopped")
                    } else {
                        Ok(())
                    }
                };
                check()?;
                let mut encoder = h264::Encoder::new(width, height, fps)?;
                visit_frames(saved, &plan, &check, |_, frame| encoder.push(&frame))?;
                check()?;
                encoder.finish(deadline, current)
            })
            .join()
            .map_err(|_| "Windows motion encoding thread stopped")?
    })
}

fn visit_frames(
    saved: &Saved,
    plan: &Plan<'_>,
    check: &impl Fn() -> Result<(), &'static str>,
    mut emit: impl FnMut(usize, image::RgbaImage) -> Result<(), String>,
) -> Result<(), String> {
    let (width, height) = (plan.width, plan.height);
    let mut frame = 0;
    let mut raster_bytes = 0u64;
    while frame < plan.count {
        check()?;
        let (sheet, n) = plan.sheet(frame)?;
        let remaining = RENDER_BUDGET.checked_sub(raster_bytes)
            .filter(|remaining| *remaining > 0)
            .ok_or("Motion frames exceed the 2 GiB render budget")?;
        let job = crate::work_artboard_capture::Job::from_prepared(
            saved,
            sheet,
            crate::work_artboard_capture::Encoding::Png,
            90,
            96,
        )?.with_capture_limit(usize::try_from(remaining).unwrap_or(usize::MAX));
        let png = std::thread::scope(|scope| {
            scope
                .spawn(move || {
                    let dir = super::PrivatePrint::create()?;
                    crate::work_pdf_render::render_artboard(&dir.path, &job)
                })
                .join()
                .map_err(|_| "The Windows motion renderer stopped")?
        })?;
        raster_bytes = raster_bytes.checked_add(png.len() as u64)
            .filter(|total| *total <= RENDER_BUDGET)
            .ok_or("Motion frames exceed the 2 GiB render budget")?;
        let atlas = decode_sheet(&png, width, height * n as u32)?;
        for row in 0..n {
            check()?;
            let src =
                image::imageops::crop_imm(&atlas, 0, row as u32 * height, width, height).to_image();
            emit(frame, src)?;
            frame += 1;
        }
    }
    Ok(())
}

fn decode_sheet(png: &[u8], width: u32, height: u32) -> Result<image::RgbaImage, String> {
    if width == 0 || height == 0 || u64::from(width) * u64::from(height) > SHEET_PIXELS {
        return Err("Motion sheet exceeds the pixel budget".into());
    }
    if png.len() > LIMIT {
        return Err("Motion sheet exceeds the encoded budget".into());
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(width);
    limits.max_image_height = Some(height);
    limits.max_alloc = Some(SHEET_ALLOC);
    let decoder = image::codecs::png::PngDecoder::with_limits(Cursor::new(png), limits)
        .map_err(|_| "A rendered motion frame is incomplete")?;
    // Reject unexpected dimensions before allocating the decoded raster.
    if decoder.dimensions() != (width, height) {
        return Err("Motion frame dimensions changed".into());
    }
    Ok(image::DynamicImage::from_decoder(decoder)
        .map_err(|_| "A rendered motion frame is incomplete")?
        .into_rgba8())
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::ImageEncoder;

    #[::core::prelude::v1::test]
    fn motion_sheet_rejects_oversized_expectations_before_parsing() {
        assert_eq!(decode_sheet(&[], 0, 2).unwrap_err(), "Motion sheet exceeds the pixel budget");
        assert_eq!(decode_sheet(&[], 2001, 2000).unwrap_err(), "Motion sheet exceeds the pixel budget");
    }

    #[::core::prelude::v1::test]
    fn motion_sheet_requires_exact_dimensions_before_decode() {
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(&[255; 16], 2, 2, image::ExtendedColorType::Rgba8)
            .unwrap();
        assert_eq!(decode_sheet(&png, 2, 2).unwrap().dimensions(), (2, 2));
        // A larger-than-expected header is rejected by the decoder limits.
        assert!(decode_sheet(&png, 1, 2).is_err());
        assert_eq!(decode_sheet(&png, 3, 2).unwrap_err(), "Motion frame dimensions changed");
        assert!(decode_sheet(&png[..8], 2, 2).is_err());
    }
}
