//! In-memory previews only. The artboard writer continues to consume the full managed asset.
use super::*;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader, Rgba, RgbaImage};
use musebench_core::work::document_print::source::Saved;
use std::io::Cursor;

pub(super) struct Source {
    pub asset: String,
    pub name: String,
    pub frame: Frame,
    pub width: u32,
    pub height: u32,
    pixels: RgbaImage,
}

fn thumbnail(
    saved: &Saved,
    surface: &str,
    id: &str,
    current: &impl Fn() -> bool,
) -> Option<(Frame, u32, u32, Vec<u8>)> {
    let (asset, frame) = Frame::selected(&saved.document, surface, id)?;
    let media = saved.assets.get(asset)?;
    let format = match media.media_type.as_str() {
        "image/png" => ImageFormat::Png,
        "image/jpeg" => ImageFormat::Jpeg,
        "image/webp" => ImageFormat::WebP,
        _ => return None,
    };
    if !current() || image::guess_format(&media.bytes).ok()? != format {
        return None;
    }
    // Match the artboard reader's size and allocation bounds before decoding.
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(256 * 1024 * 1024);
    let mut reader = ImageReader::with_format(Cursor::new(&media.bytes), format);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().ok()?;
    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > 64_000_000
        || decoder.total_bytes() > 256 * 1024 * 1024
    {
        return None;
    }
    let orientation = decoder.orientation().ok()?;
    let mut original = DynamicImage::from_decoder(decoder).ok()?;
    if !current() {
        return None;
    }
    original.apply_orientation(orientation);
    let (width, height) = (original.width(), original.height());
    let reduced = if width > 960 || height > 640 {
        original.thumbnail(960, 640)
    } else {
        original
    };
    let mut png = Cursor::new(Vec::new());
    DynamicImage::ImageRgba8(reduced.into_rgba8()).write_to(&mut png, ImageFormat::Png).ok()?;
    Some((frame, width, height, png.into_inner()))
}

pub(super) fn load(
    library: &OrdinaryWorkLibrary,
    package: &WorkPackage,
    item: &str,
    revision: u64,
    surface: &str,
    id: &str,
    replacement: Option<(&str, &str)>,
    current: impl Fn() -> bool,
) -> Option<Source> {
    let mut geometry = None;
    let bytes = library.preview_editor_photo(package, item, revision, surface, id, replacement, &current, |saved| {
        let (frame, width, height, png) = thumbnail(saved, surface, id, &current)
            .ok_or(musebench_platform::ordinary_profile::WorkSaveError::Compatibility)?;
        let asset = Frame::selected(&saved.document, surface, id)
            .ok_or(musebench_platform::ordinary_profile::WorkSaveError::Rejected)?.0.to_owned();
        let name = saved.assets.get(&asset)
            .ok_or(musebench_platform::ordinary_profile::WorkSaveError::Rejected)?
            .name.chars().filter(|c| !c.is_control()).take(200).collect::<String>();
        geometry = Some((asset, name, frame, width, height));
        Ok(png)
    }).ok()?;
    let (asset, name, frame, width, height) = geometry?;
    let pixels = image::load_from_memory_with_format(&bytes, ImageFormat::Png).ok()?.into_rgba8();
    Some(Source { asset, name, frame, width, height, pixels })
}

fn texture(mut pixels: RgbaImage) -> Arc<RenderImage> {
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Arc::new(RenderImage::new(vec![image::Frame::new(pixels)]))
}

impl Source {
    pub(super) fn cutout(
        &self, mask: &BrushSelection, active: &AtomicBool,
    ) -> Option<(Arc<RenderImage>, Arc<RenderImage>, Option<Crop>)> {
        if !mask.matches(&self.asset, self.width, self.height) { return None; }
        let (w, h) = self.pixels.dimensions();
        let alpha = mask.raster(w, h, || active.load(Ordering::Acquire))?;
        let mut overlay = self.pixels.clone();
        let mut cut = self.pixels.clone();
        let (mut left, mut top, mut right, mut bottom) = (w, h, 0, 0);
        for (((x, y, pixel), target), coverage) in overlay.enumerate_pixels_mut()
            .zip(cut.pixels_mut()).zip(alpha)
        {
            if x == 0 && !active.load(Ordering::Acquire) { return None; }
            target[3] = ((u16::from(target[3]) * u16::from(coverage) + 127) / 255) as u8;
            if coverage > 0 {
                left = left.min(x);
                top = top.min(y);
                right = right.max(x + 1);
                bottom = bottom.max(y + 1);
                let tint = f32::from(coverage) / 510.;
                let old = f32::from(pixel[3]) / 255. * (1. - tint);
                for (i, color) in [99., 227., 173.].into_iter().enumerate() {
                    pixel[i] = ((color * tint + f32::from(pixel[i]) * old) / (tint + old)).round() as u8;
                }
                pixel[3] = ((tint + old) * 255.).round() as u8;
            }
        }
        let crop = (right > left && bottom > top).then(|| Crop([
            f64::from(left) * 100. / f64::from(w), f64::from(top) * 100. / f64::from(h),
            f64::from(right - left) * 100. / f64::from(w), f64::from(bottom - top) * 100. / f64::from(h),
        ]));
        Some((texture(overlay), texture(cut), crop))
    }

    pub fn original(&self) -> Arc<RenderImage> {
        texture(self.pixels.clone())
    }

    /// Bilinear interpolation in premultiplied alpha avoids tinted transparent edges.
    fn sample(&self, [u, v]: [f64; 2], projection: &Projection) -> Rgba<u8> {
        let (width, height) = self.pixels.dimensions();
        let x = (u * width as f64 - 0.5).clamp(0., (width - 1) as f64);
        let y = (v * height as f64 - 0.5).clamp(0., (height - 1) as f64);
        let (i, j) = (x as u32, y as u32);
        let (fx, fy) = (x.fract() as f32, y.fract() as f32);
        let mut alpha = 0.;
        let mut color = [0.; 3];
        for (x, wx) in [(i, 1. - fx), ((i + 1).min(width - 1), fx)] {
            for (y, wy) in [(j, 1. - fy), ((j + 1).min(height - 1), fy)] {
                let pixel = self.pixels.get_pixel(x, y);
                let weight = wx * wy * f32::from(pixel[3]);
                alpha += weight;
                for k in 0..3 {
                    color[k] += weight * f32::from(pixel[k]);
                }
            }
        }
        if alpha <= 0. {
            return Rgba([0; 4]);
        }
        let [r, g, b] = projection.color(color.map(|c| c / alpha));
        Rgba([r, g, b, alpha.round() as u8])
    }

    pub fn adjusted(&self, settings: &ImageSettings, active: &AtomicBool) -> Option<Arc<RenderImage>> {
        let projection = self.frame.project(settings)?;
        let scale = (640. / self.frame.width).min(448. / self.frame.height);
        let width = (self.frame.width * scale).round().clamp(1., 640.) as u32;
        let height = (self.frame.height * scale).round().clamp(1., 448.) as u32;
        let mut pixels = RgbaImage::new(width, height);
        for (y, row) in pixels.rows_mut().enumerate() {
            if !active.load(Ordering::Acquire) {
                return None;
            }
            let v = (y as f64 + 0.5) / height as f64;
            for (x, pixel) in row.enumerate() {
                let u = (x as f64 + 0.5) / width as f64;
                if let Some(at) = projection.source(u, v) {
                    *pixel = self.sample(at, &projection);
                }
            }
        }
        Some(texture(pixels))
    }
}
