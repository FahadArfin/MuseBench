//! Per-picture adjustment settings belong to the drawing, not the shared
//! image asset. This is also used by slide, master and layout backgrounds.
use super::*;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader};
use std::io::Cursor;

// DrawingML writes signed thousandths of a percent in transitional documents
// and may spell the same value as a percentage in strict documents.
pub(super) fn fraction(raw: &str) -> Option<f64> {
    let raw = raw.trim();
    if raw.len() > 32 {
        return None;
    }
    let value = if let Some(percent) = raw.strip_suffix('%') {
        percent.parse::<f64>().ok()? / 100.
    } else {
        raw.parse::<f64>().ok()? / 100_000.
    };
    value.is_finite().then_some(value)
}

fn edges(rect: Node<'_, '_>) -> Option<[f64; 4]> {
    let edge = |key| fraction(rect.attribute(key).unwrap_or("0")).filter(|v| v.abs() <= 21_475.);
    let [l, t, r, b] = [edge("l")?, edge("t")?, edge("r")?, edge("b")?];
    (l + r < 1. && t + b < 1.).then_some([l, t, r, b])
}

// DrawingML permits negative insets on both rectangles. Clip the same
// interval on the source and the destination to retain transparent margins
// without exposing extra pixels from outside the selected crop.
fn clip_axis(start: f64, end: f64, left: f64, right: f64) -> Option<[f64; 4]> {
    let src = 1. - start - end;
    let dst = 1. - left - right;
    if src < f64::EPSILON || dst < f64::EPSILON {
        return None;
    }
    let low = 0_f64.max(-start / src).max(-left / dst);
    let high = 1_f64.min((1. - start) / src).min((1. - left) / dst);
    if high <= low {
        return None;
    }
    let x = (start + low * src).clamp(0., 1.);
    let width = ((high - low) * src).min(1. - x);
    let before = (left + low * dst).clamp(0., 1.);
    let after = (right + (1. - high) * dst).clamp(0., 1.);
    (width >= f64::EPSILON && before + after < 1.).then_some([x, width, before, after])
}

// A tile grid is rasterized once into its shape's visible box. Sample each
// output axis independently, so tiny tile scales cannot multiply the work.
fn tile_grid(fill: Node<'_, '_>, tile: Node<'_, '_>, bounds: Bounds) -> Option<Value> {
    let dpi = match fill.attribute("dpi") {
        None | Some("0") => 96.,
        Some(_) => number(fill, "dpi").filter(|v| (1.0..=9600.).contains(v))?,
    };
    let scale = |key| fraction(tile.attribute(key).unwrap_or("100000"))
        .filter(|v| (0.001..=1000.).contains(v)).map(|v| v * 72. / dpi);
    let offset = |key| tile.attribute(key).unwrap_or("0").parse::<i64>().ok()
        .filter(|n| n.unsigned_abs() <= 27_273_042_316_900).map(|n| n as f64 / EMU);
    let (ax, ay) = match tile.attribute("algn").unwrap_or("tl") {
        "tl" => (0., 0.), "t" => (0.5, 0.), "tr" => (1., 0.),
        "l" => (0., 0.5), "ctr" => (0.5, 0.5), "r" => (1., 0.5),
        "bl" => (0., 1.), "b" => (0.5, 1.), "br" => (1., 1.),
        _ => return None,
    };
    let (fx, fy) = match tile.attribute("flip").unwrap_or("none") {
        "none" => (false, false), "x" => (true, false),
        "y" => (false, true), "xy" => (true, true), _ => return None,
    };
    Some(json!([[bounds.width, scale("sx")?, offset("tx")?, ax, fx],
                [bounds.height, scale("sy")?, offset("ty")?, ay, fy]]))
}

fn tile_axis(grid: &Value, source: u32, target: u32) -> Option<Vec<u32>> {
    let length = grid[0].as_f64()?;
    let step = grid[1].as_f64()? * f64::from(source);
    let origin = grid[2].as_f64()? + grid[3].as_f64()? * (length - step);
    let mirror = grid[4].as_bool()?;
    Some((0..target).map(|pixel| {
        let position = ((f64::from(pixel) + 0.5) * length / f64::from(target) - origin) / step;
        let phase = position.rem_euclid(2.);
        let unit = if mirror && phase >= 1. { 2. - phase } else { phase.fract() };
        ((unit * f64::from(source)) as u32).min(source - 1)
    }).collect())
}

impl Import<'_, '_, '_> {
    // The managed Office asset boundary accepts PNG and JPEG only. Preserve
    // their bytes unless orientation needs baking into the pixel grid. WebP
    // is available in the bounded archive and becomes a static PNG.
    pub(super) fn picture_asset(
        &mut self,
        bytes: &[u8],
        ext: &str,
        format: ImageFormat,
    ) -> Option<(String, Vec<u8>, f64)> {
        let limit = (8 * 1024 * 1024).min(16 * 1024 * 1024 - self.image_bytes);
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(12_000);
        limits.max_image_height = Some(12_000);
        limits.max_alloc = Some(128 * 1024 * 1024);
        let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
        reader.limits(limits);
        let mut decoder = reader.into_decoder().ok()?;
        let (w, h) = decoder.dimensions();
        let pixels = u64::from(w) * u64::from(h);
        if !(1..=24_000_000).contains(&pixels) || decoder.total_bytes() > 128 * 1024 * 1024 {
            return None;
        }
        let orientation = decoder.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
        let original = || {
            (format != ImageFormat::WebP && bytes.len() <= limit)
                .then(|| (ext.to_owned(), bytes.to_vec(), f64::from(w) / f64::from(h)))
        };
        if format != ImageFormat::WebP && orientation == image::metadata::Orientation::NoTransforms {
            return original();
        }
        if self.converted_pixels + pixels > 64_000_000 {
            let asset = original()?;
            self.warn("Original picture retained with possible orientation differences");
            return Some(asset);
        }
        self.converted_pixels += pixels;
        let mut image = DynamicImage::from_decoder(decoder).ok()?;
        image.apply_orientation(orientation);
        let aspect = f64::from(image.width()) / f64::from(image.height());
        let mut output = vec![0; limit];
        let mut writer = Cursor::new(output.as_mut_slice());
        if image.write_to(&mut writer, ImageFormat::Png).is_err() {
            // An oriented photo may exceed the cap when re-encoded as PNG.
            let asset = original()?;
            self.warn("Original picture retained with possible orientation differences");
            return Some(asset);
        }
        let size = writer.position() as usize;
        output.truncate(size);
        output.shrink_to_fit();
        if format == ImageFormat::WebP {
            self.warn("WebP pictures kept as still PNGs");
        } else {
            self.warn("Picture orientation applied to the editable copy");
        }
        Some(("png".into(), output, aspect))
    }

    fn picture_frame(
        &mut self,
        node: &mut Value,
        fill: Node<'_, '_>,
        settings: &mut Value,
        bounds: Bounds,
        aspect: f64,
    ) {
        let source = child(fill, A, "srcRect");
        let target = child(fill, A, "stretch").and_then(|n| child(n, A, "fillRect"));
        let [x, y, r, b] = source.map_or(Some([0.; 4]), edges).unwrap_or_else(|| {
            self.warn("Unsupported picture crops omitted");
            [0.; 4]
        });
        let [l, t, right, bottom] = target.map_or(Some([0.; 4]), edges).unwrap_or_else(|| {
            self.warn("Invalid picture frame insets ignored");
            [0.; 4]
        });
        let (Some([x, w, l, r]), Some([y, h, t, b])) =
            (clip_axis(x, r, l, right), clip_axis(y, b, t, bottom))
        else {
            node["hidden"] = true.into();
            self.warn("Pictures with an empty visible area kept hidden");
            return;
        };
        if source.is_some() || x > 0. || y > 0. || w < 1. || h < 1. {
            settings["crop"] = json!({"x":x,"y":y,"width":w,"height":h});
        }
        if disabled(fill, "rotWithShape") && bounds.rotation != 0. {
            self.warn("Fixed picture fills rotate with their shapes");
        }
        if let Some(tile) = child(fill, A, "tile") {
            if [x,y,w,h] == [0.,0.,1.,1.] && target.is_none() {
                if let Some(grid) = tile_grid(fill, tile, bounds) {
                    node["_tileGrid"] = grid;
                    return;
                }
            }
            self.warn("Unsupported tile settings imported as a single image");
        }
        let visible_aspect = aspect * w / h;
        let ratio = visible_aspect * bounds.height / bounds.width;
        // Recognize the centered contain fit written by our exporter. Keep
        // its original editable box, allowing for rounding in the XML.
        let dx = (1. - ratio).max(0.) * 0.5;
        let dy = (1. - 1. / ratio).max(0.) * 0.5;
        if [l - dx, r - dx, t - dy, b - dy].iter().all(|v| v.abs() <= 0.00002) {
            return;
        }
        let Some(placed) =
            bounds.inset([l * bounds.width, t * bounds.height, r * bounds.width, b * bounds.height])
        else {
            self.warn("Invalid picture frame insets ignored");
            return;
        };
        if [l, t, r, b].iter().any(|v| *v > 0.) {
            placed.write(node);
            if settings.get("mask").is_some() {
                self.warn("Inset picture masks follow the visible picture");
            }
        }
        if (visible_aspect * placed.height / placed.width - 1.).abs() > 0.001 {
            if child(fill, A, "stretch").is_some() && child(fill, A, "tile").is_none() {
                node["_stretchAspect"] = (placed.width * h / (placed.height * w)).into();
            } else {
                self.warn("Stretched pictures keep their original proportions");
            }
        }
    }

    // Work stores contain/cover only. Bake the source aspect into a separate
    // editable asset after loading all originals so derivatives can never
    // displace a later slide's media. Normalized crop and effects stay editable.
    pub(super) fn fit_picture_copies(&mut self, slides: &mut [Value]) -> Result<()> {
        let mut copies = BTreeMap::new();
        for (slide_no, slide) in slides.iter_mut().enumerate() {
            self.slide_number = slide_no + 1;
            for node in slide["nodes"].as_array_mut().ok_or(INVALID)? {
                let fields = node.as_object_mut().ok_or(INVALID)?;
                let grid = fields.remove("_tileGrid");
                let mask = fields.remove("_pictureMask");
                let stretch = fields.remove("_stretchAspect");
                if mask.is_none() && grid.is_none() && stretch.is_none() { continue; }
                let index = node["assetId"].as_str().and_then(|s| s.strip_prefix("office-image-"))
                    .and_then(|s| s.parse::<usize>().ok()).ok_or(INVALID)?;
                let crop = node.get("image").and_then(|v| v.get("crop"));
                let stencil = mask.as_ref().map(|kind| PictureMask::new(kind, crop)).transpose()?;
                let aspect = if grid.is_some() {
                    node["width"].as_f64().ok_or(INVALID)? / node["height"].as_f64().ok_or(INVALID)?
                } else if let Some(value) = stretch {
                    value.as_f64().ok_or(INVALID)?
                } else { *self.image_aspects.get(index).ok_or(INVALID)? };
                self.budget.check()?;
                let key = (index, aspect.to_bits(), grid.as_ref().map(Value::to_string), stencil);
                let copy = *copies.entry(key).or_insert_with(|| self.picture_copy(index, aspect, grid.as_ref(), stencil));
                if let Some(id) = copy {
                    node["assetId"] = format!("office-image-{id}").into();
                    if stencil.is_some() {
                        self.warn("Picture masks are baked into fitted PNG copies. Original media retained");
                    } else if grid.is_some() {
                        self.warn("Tile patterns imported as PNGs using 96 dpi when unspecified. Original media retained");
                    } else {
                        self.warn("Stretched pictures use fitted PNG copies. Original media retained");
                    }
                } else if stencil.is_some() {
                    self.warn("Some picture masks and fitting were omitted within import limits");
                } else if grid.is_some() {
                    self.warn("Some tiled pictures imported as a single image within import limits");
                } else {
                    self.warn("Some stretched pictures keep their original proportions within import limits");
                }
            }
        }
        self.budget.check()?;
        Ok(())
    }

    fn picture_copy(&mut self, index: usize, aspect: f64, grid: Option<&Value>, mask: Option<PictureMask>) -> Option<usize> {
        let limit = (8 * 1024 * 1024).min(16 * 1024 * 1024 - self.image_bytes);
        if self.images.len() >= 64 || limit < 128 || !(0.01..=100.).contains(&aspect)
            || self.converted_pixels >= 64_000_000 { return None; }
        let (_, bytes) = self.images.get(index)?;
        let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?;
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(12_000);
        limits.max_image_height = Some(12_000);
        limits.max_alloc = Some(128 * 1024 * 1024);
        reader.limits(limits);
        let mut decoder = reader.into_decoder().ok()?;
        if decoder.orientation().ok()? != image::metadata::Orientation::NoTransforms { return None; }
        let (w, h) = decoder.dimensions();
        let source = u64::from(w) * u64::from(h);
        if source == 0 || source > 8_000_000 { return None; }
        let longest = if let Some(grid) = grid {
            (grid[0][0].as_f64()?.max(grid[1][0].as_f64()?) * 96. / 72.).clamp(256., 2048.)
        } else {
            f64::from(w.max(h).clamp(256, 4096))
        };
        let width = (longest * aspect.min(1.)).round() as u32;
        let height = (longest / aspect.max(1.)).round() as u32;
        let output = u64::from(width) * u64::from(height);
        // Bound the separable filter's intermediate plane in either pass order.
        let intermediate = (u64::from(w) * u64::from(height)).max(u64::from(h) * u64::from(width));
        if intermediate > 6_000_000 || output > 8_000_000
            || self.converted_pixels + source + output + intermediate > 64_000_000
            || (f64::from(width) / f64::from(height) / aspect - 1.).abs() > 0.005 {
            return None;
        }
        self.converted_pixels += source + output + intermediate;
        let image = DynamicImage::from_decoder(decoder).ok()?;
        let scaled = if let Some(grid) = grid {
            let xs = tile_axis(&grid[0], w, width)?;
            let ys = tile_axis(&grid[1], h, height)?;
            let pixels = image.into_rgba8();
            DynamicImage::ImageRgba8(image::RgbaImage::from_fn(width, height, |x, y| {
                *pixels.get_pixel(xs[x as usize], ys[y as usize])
            }))
        } else {
            image.resize_exact(width, height, image::imageops::FilterType::Triangle)
        };
        let scaled = if let Some(mask) = mask {
            let mut rgba = scaled.into_rgba8();
            for (y, row) in rgba.rows_mut().enumerate() {
                if y % 64 == 0 { self.budget.check().ok()?; }
                mask.apply_row(row, width, height, y as u32);
            }
            DynamicImage::ImageRgba8(rgba)
        } else { scaled };
        let mut png = vec![0; limit];
        let mut writer = Cursor::new(png.as_mut_slice());
        scaled.write_to(&mut writer, ImageFormat::Png).ok()?;
        let size = writer.position() as usize;
        png.truncate(size);
        png.shrink_to_fit();
        let id = self.images.len();
        self.image_bytes += size;
        self.images.push(("png".into(), png));
        self.image_aspects.push(f64::from(width) / f64::from(height));
        Some(id)
    }

    fn adjustment(&mut self, effect: Node<'_, '_>, key: &str) -> f64 {
        let Some(raw) = effect.attribute(key) else { return 0. };
        if let Some(n) = fraction(raw).filter(|n| (-1.0..=1.).contains(n)) {
            return n;
        }
        self.warn("Invalid picture color adjustments ignored");
        0.
    }

    pub(super) fn picture_settings(
        &mut self,
        node: &mut Value,
        fill: Node<'_, '_>,
        mut settings: Value,
        bounds: Bounds,
        index: usize,
    ) -> Result<()> {
        let aspect = *self.image_aspects.get(index).ok_or(INVALID)?;
        self.picture_frame(node, fill, &mut settings, bounds, aspect);
        let mut opacity = 1.;
        let mut luminosity = None;
        let mut saturation = 1.;
        let mut seen_saturation = false;
        if let Some(blip) = child(fill, A, "blip") {
            for (i, effect) in super::compat::elements(blip).enumerate() {
                if i % 128 == 0 {
                    self.budget.check()?;
                }
                if is(effect, A, "alphaModFix") {
                    if let Some(raw) = effect.attribute("amt") {
                        if let Some(amount) = fraction(raw) {
                            if !(0.0..=1.).contains(&amount) {
                                self.warn("Picture opacity limited to the editable range");
                            }
                            opacity *= amount.clamp(0., 1.);
                        } else {
                            self.warn("Invalid picture opacity ignored");
                        }
                    }
                } else if is(effect, A, "lum") {
                    if luminosity.is_some() {
                        self.warn("Only the first picture brightness and contrast adjustment retained");
                        continue;
                    }
                    let brightness = self.adjustment(effect, "bright");
                    let contrast = 1. + self.adjustment(effect, "contrast");
                    luminosity = Some((brightness, contrast));
                } else if is(effect, A, "grayscl") {
                    saturation = 0.;
                } else if is(effect, A, "hsl") {
                    if effect.attribute("hue").is_some_and(|v| v.parse::<i64>() != Ok(0))
                        || effect.attribute("lum").is_some_and(|v| fraction(v) != Some(0.))
                    {
                        self.warn("Picture hue and HSL lightness omitted");
                    }
                    if effect.has_attribute("sat") {
                        if seen_saturation {
                            self.warn("Multiple picture saturation effects combined");
                        }
                        seen_saturation = true;
                        saturation = (saturation * (1. + self.adjustment(effect, "sat"))).clamp(0., 2.);
                    }
                } else if !is(effect, A, "extLst") {
                    self.warn("Unsupported picture effects omitted");
                }
            }
        }
        let (brightness, contrast) = luminosity.unwrap_or((0., 1.));
        if brightness != 0. || contrast != 1. || saturation != 1. {
            // Inverse of the editable PPTX export mapping. The Work renderer
            // applies these as image filters, so channel math may differ.
            self.warn("Editable picture colors may differ from PowerPoint");
            if brightness != 0. {
                settings["brightness"] = brightness.into();
            }
            if contrast != 1. {
                settings["contrast"] = contrast.into();
            }
            if saturation != 1. {
                settings["saturation"] = saturation.into();
            }
        }
        if opacity != 1. {
            node["opacity"] = opacity.into();
        }
        if settings.as_object().is_some_and(|o| !o.is_empty()) {
            node["image"] = settings;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum PictureShape { Diamond, Triangle, RightTriangle }

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct PictureMask {
    kind: PictureShape,
    // Exact floating-point key keeps two crops of the same original distinct.
    crop: [u64; 4],
}

impl PictureMask {
    fn new(kind: &Value, crop: Option<&Value>) -> Result<Self> {
        let kind = match kind.as_str() {
            Some("diamond") => PictureShape::Diamond,
            Some("triangle") => PictureShape::Triangle,
            Some("rtTriangle") => PictureShape::RightTriangle,
            _ => return Err(INVALID),
        };
        let area = if let Some(c) = crop {
            [c["x"].as_f64().ok_or(INVALID)?, c["y"].as_f64().ok_or(INVALID)?,
             c["width"].as_f64().ok_or(INVALID)?, c["height"].as_f64().ok_or(INVALID)?]
        } else { [0., 0., 1., 1.] };
        if area[2] <= 0. || area[3] <= 0. { return Err(INVALID); }
        Ok(Self { kind, crop: area.map(f64::to_bits) })
    }

    fn apply_row<'a>(&self, row: impl Iterator<Item = &'a mut image::Rgba<u8>>, w: u32, h: u32, y: u32) {
        let [left, top, width, height] = self.crop.map(f64::from_bits);
        let dx = 1. / (width * f64::from(w));
        let dy = 1. / (height * f64::from(h));
        let v = (f64::from(y) + 0.5) * dy - top / height;
        for (col, pixel) in row.enumerate() {
            let u = (col as f64 + 0.5) * dx - left / width;
            // Signed distances in normalized frame coordinates. Fade only
            // the boundary pixel and preserve the source's existing alpha.
            let (distance, step) = match self.kind {
                PictureShape::Diamond => (0.5 - (u - 0.5).abs() - (v - 0.5).abs(), dx + dy),
                PictureShape::Triangle => (v - 2. * (u - 0.5).abs(), 2. * dx + dy),
                PictureShape::RightTriangle => (v - u, dx + dy),
            };
            let coverage = (0.5 + distance / step).clamp(0., 1.)
                .min(0.5 + (1. - v) / dy).min(0.5 + u / dx).clamp(0., 1.);
            pixel[3] = (f64::from(pixel[3]) * coverage).round() as u8;
            if pixel[3] == 0 { pixel.0 = [0; 4]; }
        }
    }
}

#[::core::prelude::v1::test]
fn imported_mask_respects_source_alpha_and_crop() {
    let mut pixels = image::RgbaImage::from_pixel(16, 16, image::Rgba([60, 80, 100, 127]));
    let crop = json!({"x":0.25,"y":0.25,"width":0.5,"height":0.5});
    let mask = PictureMask::new(&json!("diamond"), Some(&crop)).unwrap();
    for (y, row) in pixels.rows_mut().enumerate() { mask.apply_row(row, 16, 16, y as u32); }
    assert_eq!(pixels[(8, 8)][3], 127);
    assert_eq!(pixels[(4, 4)][3], 0);
    assert_eq!(pixels[(8, 0)][3], 0);
    assert!(pixels.pixels().all(|p| p[3] <= 127));
}
