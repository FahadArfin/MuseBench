//! Render the original managed images, footage and audio selected in a saved video timeline.
use super::h264::Encoder;
#[path="work_video_frame.rs"]
mod frames;
#[path="work_video_playback.rs"]
pub(crate) mod playback;
pub(super) use frames::preview;
use image::{DynamicImage, ImageDecoder, Rgba, RgbaImage};
use musebench_core::work::{
    artboard_settings::Options,
    document_print::source::Saved,
    video_export::Plan,
};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    io::Cursor,
    time::{Duration, Instant},
};

fn clip_number(v: &Value) -> Result<f64, String> {
    v.as_f64()
        .filter(|f| f.is_finite())
        .ok_or_else(|| "Invalid saved video geometry".into())
}
fn crop_pixel(n: f64, limit: u32) -> u32 {
    n.round().clamp(0., f64::from(limit)) as u32
}
// Known pixel buffers only. Codec, font and OS allocations are outside this estimate.
pub(super) const PIXEL_BUDGET: u64 = 768 * 1024 * 1024;
pub(super) fn reserve_pixels(used: u64, extra: u64) -> Result<u64, String> {
    used.checked_add(extra).filter(|n| *n <= PIXEL_BUDGET)
        .ok_or_else(|| "Video pixel buffers exceed the aggregate memory budget".into())
}
fn pixel_bytes(w: u32, h: u32, bytes: u64) -> u64 {
    u64::from(w).saturating_mul(u64::from(h)).saturating_mul(bytes)
}
fn active_work(current: &impl Fn() -> bool) -> Result<(), String> {
    if current() { Ok(()) } else { Err("Video preparation stopped".into()) }
}
fn decoded_images(
    saved: &Saved, plan: &Plan, current: &impl Fn() -> bool,
) -> Result<BTreeMap<String, RgbaImage>, String> {
    let mut budget = 64_000_000u64;
    let mut images = BTreeMap::new();
    let mut retained = 0u64;
    for id in plan
        .clips
        .iter()
        .filter(|c| c["kind"] == "image")
        .filter_map(|c| c["assetId"].as_str())
    {
        if !current() { return Err("Video image preparation stopped".into()); }
        if images.contains_key(id) {
            continue;
        }
        let a = saved
            .assets
            .get(id)
            .ok_or("Missing original video still image")?;
        let fmt = match a.media_type.as_str() {
            "image/png" => image::ImageFormat::Png,
            "image/jpeg" => image::ImageFormat::Jpeg,
            "image/webp" => image::ImageFormat::WebP,
            _ => return Err("Unsupported original video still-image format".into()),
        };
        let mut reader = image::ImageReader::with_format(Cursor::new(&a.bytes), fmt);
        let mut limit = image::Limits::default();
        limit.max_image_width = Some(16384);
        limit.max_image_height = Some(16384);
        limit.max_alloc = Some(256 * 1024 * 1024);
        reader.limits(limit);
        let mut decoder = reader.into_decoder()
            .map_err(|_| "Could not read original still-image dimensions")?;
        let (w, h) = decoder.dimensions();
        if w == 0 || h == 0 || w > 16384 || h > 16384 || decoder.total_bytes() > 256 * 1024 * 1024 {
            return Err("Video still image exceeds the bounded pixel dimensions".into());
        }
        budget = budget
            .checked_sub(u64::from(w) * u64::from(h))
            .ok_or("Video still images exceed 64 megapixels")?;
        let rgba = pixel_bytes(w, h, 4);
        reserve_pixels(retained, decoder.total_bytes().saturating_mul(2).saturating_add(rgba))?;
        // Match the native asset thumbnail and the browser's upright image.
        // Crop fractions and user transforms are in displayed coordinates.
        let orientation = decoder.orientation()
            .map_err(|_| "Could not read the original image orientation")?;
        let mut decoded = DynamicImage::from_decoder(decoder)
            .map_err(|_| "Could not decode original video still image")?;
        if !current() { return Err("Video image preparation stopped".into()); }
        decoded.apply_orientation(orientation);
        let mut pixels = decoded.into_rgba8();
        let width = pixels.width() as usize;
        for (i, p) in pixels.pixels_mut().enumerate() {
            if i % width == 0 { active_work(current)?; }
            let a = u16::from(p[3]);
            for k in 0..3 { p[k] = ((u16::from(p[k]) * a + 127) / 255) as u8; }
        }
        retained = reserve_pixels(retained, rgba)?;
        images.insert(id.to_owned(), pixels);
    }
    Ok(images)
}

/// Interpolation must weight colour by coverage. Do this once per cached
/// image, before the cubic resize or bilinear rotation. NV12 and storyboard
/// cards are already opaque, so they use the same layer representation.
pub(super) fn premultiply(image: &mut RgbaImage) {
    for p in image.pixels_mut() {
        let a = u16::from(p[3]);
        if a == 255 { continue; }
        for k in 0..3 {
            p[k] = ((u16::from(p[k]) * a + 127) / 255) as u8;
        }
    }
}

/// Sample within the fitted crop in pixel-edge coordinates. Outside the crop
/// the layer is transparent, including the fractional coverage of edge pixels.
pub(super) fn rotated_sample(
    source: &RgbaImage, crop: (u32, u32, u32, u32), u: f64, v: f64,
) -> Rgba<u8> {
    let (x, y, width, height) = crop;
    if width == 0 || height == 0 { return Rgba([0; 4]); }
    let (w, h) = (f64::from(width), f64::from(height));
    let coverage = (u.min(w - u) + 0.5).clamp(0., 1.) * (v.min(h - v) + 0.5).clamp(0., 1.);
    if coverage <= 0. { return Rgba([0; 4]); }
    let sx = (u - 0.5).clamp(0., w - 1.);
    let sy = (v - 0.5).clamp(0., h - 1.);
    let (ix, iy) = (x + sx.floor() as u32, y + sy.floor() as u32);
    let right = (ix + 1).min(x + width - 1);
    let bottom = (iy + 1).min(y + height - 1);
    let (fx, fy) = (sx.fract(), sy.fract());
    let p = [
        source.get_pixel(ix, iy), source.get_pixel(right, iy),
        source.get_pixel(ix, bottom), source.get_pixel(right, bottom),
    ];
    Rgba(std::array::from_fn(|k| {
        let top = (1. - fx) * f64::from(p[0][k]) + fx * f64::from(p[1][k]);
        let lower = (1. - fx) * f64::from(p[2][k]) + fx * f64::from(p[3][k]);
        (coverage * ((1. - fy) * top + fy * lower)).round() as u8
    }))
}

/// Source-over onto an opaque frame. The transition scales both associated
/// colour and alpha, retaining fractional opacity until the final rounding.
pub(super) fn composite(frame: &mut RgbaImage, source: &RgbaImage, x: i32, y: i32, opacity: f64) {
    let _ = composite_checked(frame, source, x, y, opacity, &|| true);
}
fn composite_checked(frame: &mut RgbaImage, source: &RgbaImage, x: i32, y: i32, opacity: f64, current: &impl Fn() -> bool) -> Result<(), String> {
    let fade = (opacity.clamp(0., 1.) * 65_535.).round() as u32;
    if fade == 0 { return Ok(()); }
    let (sx, sy) = (x.saturating_neg().max(0) as u32, y.saturating_neg().max(0) as u32);
    let (tx, ty) = (x.max(0) as u32, y.max(0) as u32);
    let width = source.width().saturating_sub(sx).min(frame.width().saturating_sub(tx));
    let height = source.height().saturating_sub(sy).min(frame.height().saturating_sub(ty));
    const ONE: u32 = 255 * 65_535;
    for dy in 0..height {
        active_work(current)?;
        for dx in 0..width {
            let p = source.get_pixel(sx + dx, sy + dy);
            let a = u32::from(p[3]) * fade;
            if a == 0 { continue; }
            let out = frame.get_pixel_mut(tx + dx, ty + dy);
            if a == ONE {
                *out = *p;
                continue;
            }
            for k in 0..3 {
                // Cubic kernels can overshoot at a hard edge. Bound the
                // associated colour by alpha before mixing with the frame.
                let c = u32::from(p[k].min(p[3])) * fade * 255;
                out[k] = ((c + u32::from(out[k]) * (ONE - a) + ONE / 2) / ONE) as u8;
            }
        }
    }
    Ok(())
}

struct Layer {
    x: u32,
    y: u32,
    pixels: RgbaImage,
}
impl Layer {
    fn prepare(plan: &Plan, clip: &Value, input: &RgbaImage, occupied: u64, current: &impl Fn() -> bool) -> Result<Self, String> {
        active_work(current)?;
        let transform = &clip["transform"];
        let crop = &transform["crop"];
        let (sw, sh) = input.dimensions();
        let left = clip_number(&crop["left"])?;
        let top = clip_number(&crop["top"])?;
        let cw = crop_pixel(
            f64::from(sw) * (1. - left - clip_number(&crop["right"])?),
            sw,
        )
        .max(1);
        let ch = crop_pixel(
            f64::from(sh) * (1. - top - clip_number(&crop["bottom"])?),
            sh,
        )
        .max(1);
        let cx = crop_pixel(f64::from(sw) * left, sw - cw);
        let cy = crop_pixel(f64::from(sh) * top, sh - ch);
        let scale = clip_number(&transform["scale"])?;
        let tw = ((f64::from(plan.width) * scale / 2.).round() * 2.).max(2.);
        let th = ((f64::from(plan.height) * scale / 2.).round() * 2.).max(2.);
        if tw > 8192. || th > 8192. {
            return Err("Video transform exceeds 8192 pixels".into());
        }
        let cover = transform["fit"] == "cover";
        let rx = tw / f64::from(cw);
        let ry = th / f64::from(ch);
        let ratio = if cover { rx.max(ry) } else { rx.min(ry) };
        let scaled_w = (f64::from(cw) * ratio).round().max(1.);
        let scaled_h = (f64::from(ch) * ratio).round().max(1.);
        let (w, h) = if cover {
            (tw, th)
        } else {
            (scaled_w, scaled_h)
        };
        // The original applies its cubic scaling pass before the bilinear rotation.
        if scaled_w * scaled_h > 64_000_000. {
            return Err("Scaled video layer exceeds the 64-megapixel render budget".into());
        }
        let r = clip_number(&transform["rotation"])?.to_radians();
        let (sin, cos) = r.sin_cos();
        let out_w = (w * cos.abs() + h * sin.abs()).round().max(1.);
        let out_h = (w * sin.abs() + h * cos.abs()).round().max(1.);
        let x = ((f64::from(plan.width) - out_w) / 2.
            + clip_number(&transform["x"])? * f64::from(plan.width)
                / f64::from(plan.project_width))
        .floor();
        let y = ((f64::from(plan.height) - out_h) / 2.
            + clip_number(&transform["y"])? * f64::from(plan.height)
                / f64::from(plan.project_height))
        .floor();
        let x0 = x.max(0.).min(f64::from(plan.width)) as u32;
        let y0 = y.max(0.).min(f64::from(plan.height)) as u32;
        let x1 = (x + out_w).max(0.).min(f64::from(plan.width)) as u32;
        let y1 = (y + out_h).max(0.).min(f64::from(plan.height)) as u32;
        let crop_x = ((scaled_w - w) / 2.).floor();
        let crop_y = ((scaled_h - h) / 2.).floor();
        // The resize implementation uses an RGBA32F vertical intermediate.
        let intermediate = pixel_bytes(cw, scaled_h as u32, 16);
        let scaled_bytes = pixel_bytes(scaled_w as u32, scaled_h as u32, 4);
        let output_bytes = pixel_bytes(x1.saturating_sub(x0), y1.saturating_sub(y0), 4);
        let peak = intermediate.checked_add(scaled_bytes)
            .and_then(|n| n.checked_add(output_bytes))
            .and_then(|n| n.checked_add(1024 * 1024))
            .ok_or("Video layer memory calculation overflow")?;
        reserve_pixels(occupied, peak)?;
        active_work(current)?;
        let cropped = image::imageops::crop_imm(input, cx, cy, cw, ch);
        let scaled = image::imageops::resize(
            &*cropped,
            scaled_w as u32,
            scaled_h as u32,
            image::imageops::FilterType::CatmullRom,
        );
        // Resize is synchronous. Observe cancellation before using its result.
        active_work(current)?;
        if sin.abs() < 1e-12 && cos > 0. {
            let ox = (crop_x + (f64::from(x0) - x)).clamp(0., scaled_w) as u32;
            let oy = (crop_y + (f64::from(y0) - y)).clamp(0., scaled_h) as u32;
            let dw = x1.saturating_sub(x0).min(scaled.width() - ox);
            let dh = y1.saturating_sub(y0).min(scaled.height() - oy);
            let pixels = if ox == 0 && oy == 0 && (dw, dh) == scaled.dimensions() {
                scaled
            } else {
                image::imageops::crop_imm(&scaled, ox, oy, dw, dh).to_image()
            };
            return Ok(Self {
                x: x0,
                y: y0,
                pixels,
            });
        }
        let mut pixels = RgbaImage::new(x1.saturating_sub(x0), y1.saturating_sub(y0));
        for dy in 0..pixels.height() {
            active_work(current)?;
            for dx in 0..pixels.width() {
                let px = f64::from(x0 + dx) - x + 0.5 - out_w / 2.;
                let py = f64::from(y0 + dy) - y + 0.5 - out_h / 2.;
                let u = px * cos + py * sin + w / 2.;
                let v = -px * sin + py * cos + h / 2.;
                pixels.put_pixel(dx, dy, rotated_sample(&scaled, (crop_x as u32, crop_y as u32, w as u32, h as u32), u, v));
            }
        }
        Ok(Self {
            x: x0,
            y: y0,
            pixels,
        })
    }
    fn draw(&self, frame: &mut RgbaImage, opacity: f64, current: &impl Fn() -> bool) -> Result<(), String> {
        composite_checked(frame, &self.pixels, self.x as i32, self.y as i32, opacity, current)
    }
}
pub(crate) fn render(
    saved: &Saved,
    options: &Options,
    current: &(impl Fn() -> bool + Sync),
) -> Result<Vec<u8>, String> {
    render_movies(saved, &Default::default(), options, current)
}
pub(crate) fn render_movies(
    saved: &Saved, files: &super::footage::movies::Files, options: &Options,
    current: &(impl Fn() -> bool + Sync),
) -> Result<Vec<u8>, String> {
    let plan = Plan::from_saved(
        &saved.document,
        &options.video,
        options.width.unwrap_or(1280),
        options.height.unwrap_or(720),
        options.motion_fps.unwrap_or(30),
    )?;
    let end = Instant::now() + Duration::from_secs(600);
    let images = decoded_images(saved, &plan, &|| current() && Instant::now() < end)?;
    std::thread::scope(|scope| {
        scope
            .spawn(move || {
                // Source readers and output encoder share this private MTA until all decoding ends.
                let _apartment = super::h264::Mta::open()?;
                let mut frames=frames::Frames::new(&plan)?;
                frames.movies = super::footage::movies::capture(saved, files, &|| current() && Instant::now() < end)?;
                let movies = frames.movies.clone();
                let mix = super::audio::Mix::with_movies(saved, &plan, end, current, &movies)?;
                let mut encoder =
                    Encoder::with_audio(plan.width, plan.height, plan.fps, plan.quality, mix.audible())?;
                for frame in 0..plan.count {
                    if !current() || Instant::now() > end {
                        return Err("Video export stopped".into());
                    }
                    let tick = plan.start as f64
                        + frame as f64 * plan.timebase as f64 / f64::from(plan.fps);
                    let raster=frames.render(saved,&plan,&images,tick,end,current)?;
                    encoder.push(&raster)?;
                    if mix.audible() {
                        encoder.audio(&mix.samples(frame, plan.fps))?;
                    }
                }
                encoder.finish(end, current)
            })
            .join()
            .map_err(|_| "Windows video encoding thread stopped")?
    })
}

#[cfg(test)]
mod pixel_budget_tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn aggregate_pixel_reservations_reject_overflow_and_excess() {
        assert_eq!(reserve_pixels(PIXEL_BUDGET - 4, 4).unwrap(), PIXEL_BUDGET);
        assert!(reserve_pixels(PIXEL_BUDGET - 4, 5).is_err());
        assert!(reserve_pixels(u64::MAX, 1).is_err());
        assert_eq!(pixel_bytes(1920, 1080, 4), 8_294_400);
    }
    #[::core::prelude::v1::test]
    fn layer_preflight_rejects_shared_budget_and_cancellation() {
        let plan = Plan {
            start: 0, end: 1, timebase: 1, width: 8, height: 8, fps: 1,
            project_width: 8, project_height: 8, count: 1, quality: Default::default(),
            clips: vec![], captions: vec![], asset_ids: Default::default(),
        };
        let clip = serde_json::json!({"transform": {
            "crop": {"left":0, "top":0, "right":0, "bottom":0},
            "scale":1, "fit":"cover", "rotation":30, "x":0, "y":0
        }});
        let input = RgbaImage::from_pixel(8, 8, Rgba([255, 0, 0, 255]));
        assert!(Layer::prepare(&plan, &clip, &input, 0, &|| true).is_ok());
        assert!(Layer::prepare(&plan, &clip, &input, PIXEL_BUDGET, &|| true).is_err());
        assert!(Layer::prepare(&plan, &clip, &input, 0, &|| false).is_err());
        use std::cell::Cell;
        let checks = Cell::new(0);
        assert!(Layer::prepare(&plan, &clip, &input, 0, &|| {
            checks.set(checks.get() + 1);
            checks.get() < 5
        }).is_err());
    }
    #[::core::prelude::v1::test]
    fn compositing_cancellation_stops_before_later_rows() {
        use std::cell::Cell;
        let mut frame = RgbaImage::from_pixel(2, 3, Rgba([0, 0, 0, 255]));
        let source = RgbaImage::from_pixel(2, 3, Rgba([255, 0, 0, 255]));
        let rows = Cell::new(0);
        assert!(composite_checked(&mut frame, &source, 0, 0, 1., &|| {
            rows.set(rows.get() + 1);
            rows.get() <= 1
        }).is_err());
        assert_eq!(*frame.get_pixel(0, 0), Rgba([255, 0, 0, 255]));
        assert_eq!(*frame.get_pixel(0, 1), Rgba([0, 0, 0, 255]));
    }
}

#[cfg(test)]
mod geometry_edge_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn rotated_sample_respects_nonzero_crop_edges() {
        let mut source = RgbaImage::from_pixel(4, 4, Rgba([0, 255, 0, 255]));
        source.put_pixel(2, 2, Rgba([255, 0, 0, 255]));
        let crop = (1, 1, 2, 2);
        assert_eq!(rotated_sample(&source, crop, 1.5, 1.5), Rgba([255, 0, 0, 255]));
        assert_eq!(rotated_sample(&source, crop, -0.5, 0.5), Rgba([0; 4]));
        assert_eq!(rotated_sample(&source, crop, 0., 0.5), Rgba([0, 128, 0, 128]));
    }

    #[::core::prelude::v1::test]
    fn layer_handles_fractional_crop_and_off_canvas_rotation() {
        let plan = Plan {
            start: 0, end: 1, timebase: 1, width: 8, height: 8, fps: 1,
            project_width: 8, project_height: 8, count: 1, quality: Default::default(),
            clips: vec![], captions: vec![], asset_ids: Default::default(),
        };
        let input = RgbaImage::from_pixel(9, 7, Rgba([255, 0, 0, 255]));
        let mut clip = serde_json::json!({"transform": {
            "crop": {"left":0.49, "top":0.49, "right":0.50, "bottom":0.50},
            "scale":0.01, "fit":"contain", "rotation":-3599.5, "x":0, "y":0
        }});
        let layer = Layer::prepare(&plan, &clip, &input, 0, &|| true).unwrap();
        assert!(layer.pixels.width() <= 8 && layer.pixels.height() <= 8);
        clip["transform"]["x"] = serde_json::json!(32768);
        clip["transform"]["y"] = serde_json::json!(-32768);
        let outside = Layer::prepare(&plan, &clip, &input, 0, &|| true).unwrap();
        assert_eq!(outside.pixels.dimensions(), (0, 0));
    }
}
