//! Cache original saved title/caption rasters and composite them at their timeline positions.
use super::fonts::{Fonts, Raster};
use super::video::{composite, premultiply, rotated_sample};
use image::{Rgba, RgbaImage};
use musebench_core::work::{captions, video_export::Plan};
use serde_json::Value;
use std::collections::BTreeMap;
use std::borrow::Cow;

fn clip_label(c: &Value) -> Cow<'_, str> {
    let text = c["text"].as_str().unwrap_or_default();
    if c["kind"] == "placeholder" && text.is_empty() {
        let id = c["assetId"].as_str().unwrap_or("unassigned");
        Cow::Owned(format!("Missing media: {id}"))
    } else {
        Cow::Borrowed(text)
    }
}
fn n(v: &Value) -> Result<f64, String> {
    v.as_f64().ok_or_else(|| "Invalid saved text layout".into())
}
fn color(value: &Value) -> Result<Rgba<u8>, String> {
    let s = value.as_str().ok_or("Invalid video text colour")?;
    if s == "transparent" {
        return Ok(Rgba([0; 4]));
    }
    let rgb = s
        .strip_prefix('#')
        .filter(|s| s.is_ascii() && matches!(s.len(), 6 | 8))
        .ok_or("Invalid video text colour")?;
    let read = |i| {
        u8::from_str_radix(&rgb[i..i + 2], 16).map_err(|_| "Invalid video text colour".to_string())
    };
    Ok(Rgba([
        read(0)?,
        read(2)?,
        read(4)?,
        if rgb.len() == 8 { read(6)? } else { 255 },
    ]))
}
pub(super) struct Overlays {
    titles: BTreeMap<usize, Placed>,
    captions: Vec<Cue>,
}
struct Placed {
    pixels: RgbaImage,
    x: i32,
    y: i32,
}
struct Cue {
    raster: Raster,
    start: f64,
    end: f64,
    position: String,
    safe: f64,
    size: f64,
}
fn title(mut r: Raster, tr: &Value, plan: &Plan) -> Result<Placed, String> {
    let (w, h) = (f64::from(plan.width), f64::from(plan.height));
    let px = ((w - f64::from(r.logical_w)) / 2.).floor() - f64::from(r.left);
    let py = ((h - f64::from(r.logical_h)) / 2.).floor() - f64::from(r.top);
    if px < 0.
        || py < 0.
        || px + f64::from(r.pixels.width()) > w
        || py + f64::from(r.pixels.height()) > h
    {
        return Err(
            "Title glyphs do not fit the selected output. Reduce their size or wrap the text"
                .into(),
        );
    }
    let tx = n(&tr["x"])? * w / f64::from(plan.project_width);
    let ty = n(&tr["y"])? * h / f64::from(plan.project_height);
    let (sin, cos) = n(&tr["rotation"])?.to_radians().sin_cos();
    premultiply(&mut r.pixels);
    if sin.abs() < 1e-10 && cos > 0. {
        return Ok(Placed {
            x: (px + tx).floor() as i32,
            y: (py + ty).floor() as i32,
            pixels: r.pixels,
        });
    }
    let (cx, cy) = (w / 2., h / 2.);
    let corners = [
        (0., 0.),
        (f64::from(r.pixels.width()), 0.),
        (0., f64::from(r.pixels.height())),
        (f64::from(r.pixels.width()), f64::from(r.pixels.height())),
    ];
    let points = corners.map(|(x, y)| {
        let (u, v) = (px + x - cx, py + y - cy);
        (cx + tx + u * cos - v * sin, cy + ty + u * sin + v * cos)
    });
    let x = points
        .iter()
        .map(|p| p.0)
        .fold(w, f64::min)
        .floor()
        .clamp(0., w) as i32;
    let y = points
        .iter()
        .map(|p| p.1)
        .fold(h, f64::min)
        .floor()
        .clamp(0., h) as i32;
    let x1 = points
        .iter()
        .map(|p| p.0)
        .fold(0., f64::max)
        .ceil()
        .clamp(0., w) as i32;
    let y1 = points
        .iter()
        .map(|p| p.1)
        .fold(0., f64::max)
        .ceil()
        .clamp(0., h) as i32;
    let pixels = RgbaImage::from_fn((x1 - x).max(0) as u32, (y1 - y).max(0) as u32, |dx, dy| {
        let (u, v) = (
            f64::from(dx) + f64::from(x) + 0.5 - cx - tx,
            f64::from(dy) + f64::from(y) + 0.5 - cy - ty,
        );
        rotated_sample(
            &r.pixels,
            (0, 0, r.pixels.width(), r.pixels.height()),
            cx + u * cos + v * sin - px,
            cy - u * sin + v * cos - py,
        )
    });
    Ok(Placed { x, y, pixels })
}
impl Overlays {
    pub(super) fn pixel_bytes(&self) -> u64 {
        self.titles.values().map(|t| t.pixels.as_raw().len() as u64)
            .chain(self.captions.iter().map(|c| c.raster.pixels.as_raw().len() as u64))
            .sum()
    }
    pub(super) fn for_plan(plan: &Plan) -> Result<Self, String> {
        let mut result = Self {
            titles: BTreeMap::new(),
            captions: Vec::new(),
        };
        let titles = plan
            .clips
            .iter()
            .enumerate()
            .filter(|(_, c)| matches!(c["kind"].as_str(), Some("text" | "placeholder")))
            .map(|(i, c)| (i, *c, clip_label(c)))
            .collect::<Vec<_>>();
        if titles.is_empty() && plan.captions.is_empty() {
            return Ok(result);
        }
        if titles.len() + plan.captions.len() > 128 {
            return Err("Choose a range of up to 128 titles and captions".into());
        }
        let texts = titles
            .iter()
            .map(|(_, _, label)| label.as_ref())
            .chain(plan.captions.iter().filter_map(|c| c["text"].as_str()));
        let mut fonts = Fonts::open(texts)?;
        let scale_y = f64::from(plan.height) / f64::from(plan.project_height);
        let scale_x = f64::from(plan.width) / f64::from(plan.project_width);
        let mut used = 0usize;
        let mut available = |pixels: &RgbaImage| -> Result<(), String> {
            used = used
                .checked_add(pixels.as_raw().len() / 4)
                .filter(|&v| v <= 32 * 1024 * 1024)
                .ok_or("Video text overlays exceed 32 megapixels")?;
            Ok(())
        };
        for (idx, clip, label) in titles {
            if clip["kind"] == "placeholder" {
                let size = (48. * scale_y).clamp(1., (f64::from(plan.height) * 0.5).max(1.));
                let width = (f64::from(plan.width) * 0.88).max(1.);
                let lines = (f64::from(plan.height) / (size * 1.3)).clamp(1., 256.) as usize;
                let wrapped = captions::wrap_for_export(&label, width, size).map_err(|e| e.message)?;
                let visible = wrapped.split('\n').take(lines).collect::<Vec<_>>().join("\n");
                let mut r = fonts.raster(
                    &visible, size as f32, 8192., (0., 0.),
                    Rgba([0xfe, 0xf3, 0xc7, 255]), Rgba([0; 4]),
                )?;
                available(&r.pixels)?;
                premultiply(&mut r.pixels);
                result.titles.insert(idx, Placed {
                    x: (plan.width as i32 - r.logical_w as i32).div_euclid(2) - r.left,
                    y: (plan.height as i32 - r.logical_h as i32).div_euclid(2) - r.top,
                    pixels: r.pixels,
                });
                continue;
            }
            let tr = &clip["transform"];
            let size = (48. * n(&tr["scale"])? * scale_y).round().max(8.);
            let raster = fonts.raster(
                &label,
                size as f32,
                plan.width as f32,
                (0., 0.),
                Rgba([255; 4]),
                Rgba([0; 4]),
            )?;
            let layer = title(raster, tr, plan)?;
            available(&layer.pixels)?;
            result.titles.insert(idx, layer);
        }
        for c in &plan.captions {
            let style = &c["style"];
            let size = (n(&style["fontSize"])? * scale_y).round().max(8.);
            let safe = n(&style["safeArea"])?;
            let pad = (12. * scale_x, 4. * scale_y);
            let width = (f64::from(plan.width) * (1. - 2. * safe) - 2. * pad.0).max(1.);
            let wrapped = captions::wrap_for_export(
                c["text"].as_str().ok_or("Missing saved caption")?,
                width,
                size,
            )
            .map_err(|e| e.message)?;
            let mut raster = fonts.raster(
                &wrapped,
                size as f32,
                width as f32,
                (pad.0 as f32, pad.1 as f32),
                color(&style["color"])?,
                color(&style["background"])?,
            )?;
            available(&raster.pixels)?;
            premultiply(&mut raster.pixels);
            result.captions.push(Cue {
                raster,
                start: n(&c["start"])?,
                end: n(&c["end"])?,
                position: style["position"]
                    .as_str()
                    .ok_or("Missing caption position")?
                    .into(),
                safe,
                size,
            });
        }
        Ok(result)
    }
    pub(super) fn title(&self, i: usize, frame: &mut RgbaImage, alpha: f64) {
        if let Some(t) = self.titles.get(&i) {
            composite(frame, &t.pixels, t.x, t.y, alpha);
        }
    }
    /// Create the diagonal missing-media card at preview scale once per active clip.
    /// Placement, opacity and caching then follow the same path as a managed still.
    pub(super) fn storyboard_card(&self, i: usize, plan: &Plan) -> RgbaImage {
        let unit = std::f64::consts::FRAC_1_SQRT_2 / 40.;
        let sx = f64::from(plan.project_width) / f64::from(plan.width) * unit;
        let sy = f64::from(plan.project_height) / f64::from(plan.height) * unit;
        let mut card = RgbaImage::from_fn(plan.width, plan.height, |x, y| {
            let stripe = (f64::from(x) * sx + f64::from(y) * sy).floor() as u64;
            if stripe % 2 == 0 {
                Rgba([0x27, 0x20, 0x33, 255])
            } else {
                Rgba([0x39, 0x28, 0x3e, 255])
            }
        });
        self.title(i, &mut card, 1.);
        card
    }
    pub(super) fn captions(&self, tick: f64, frame: &mut RgbaImage) {
        let mut stack = 0;
        for cue in &self.captions {
            if tick < cue.start || tick >= cue.end {
                continue;
            }
            let h = f64::from(frame.height());
            let logical = f64::from(cue.raster.logical_h);
            let offset = f64::from(stack) * cue.size * 1.4;
            let y = match cue.position.as_str() {
                "top" => h * cue.safe + offset,
                "center" => (h - logical) / 2. + offset,
                _ => h * (1. - cue.safe) - logical - offset,
            };
            let x =
                ((f64::from(frame.width()) - f64::from(cue.raster.logical_w)) / 2.).floor() as i32;
            composite(
                frame,
                &cue.raster.pixels,
                x - cue.raster.left,
                y.floor() as i32 - cue.raster.top,
                1.,
            );
            stack += 1;
        }
    }
}
