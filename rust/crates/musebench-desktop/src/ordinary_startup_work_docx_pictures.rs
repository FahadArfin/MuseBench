//! Import embedded picture variants as independent Work image blocks. Keep
//! layout information per occurrence and share only identical pixel variants.
use super::*;
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader};
use std::io::Cursor;

const IMAGE_LIMIT: usize = 8 * 1024 * 1024;
const MEDIA_LIMIT: usize = 16 * 1024 * 1024;
const CROP_OMITTED: &str = "Pictures with unsupported crops were omitted to keep concealed pixels out of the editable copy.";

pub(super) fn drawing(n: Node<'_, '_>, key: &str) -> bool {
    n.is_element()
        && n.tag_name().name() == key
        && matches!(
            n.tag_name().namespace(),
            Some(
                "http://schemas.openxmlformats.org/drawingml/2006/main"
                    | "http://purl.oclc.org/ooxml/drawingml/main"
            )
        )
}

pub(super) fn wp(n: Node<'_, '_>, key: &str) -> bool {
    n.is_element()
        && n.tag_name().name() == key
        && matches!(
            n.tag_name().namespace(),
            Some(
                "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"
                    | "http://purl.oclc.org/ooxml/drawingml/wordprocessingDrawing"
            )
        )
}

fn flag(value: Option<&str>) -> bool {
    value.is_some_and(|s| !matches!(s.to_ascii_lowercase().as_str(), "0" | "false" | "off"))
}

pub(super) fn hidden(object: Node<'_, '_>) -> bool {
    compat::descendants(object).any(|n| {
        n.is_element()
            && matches!(n.tag_name().name(), "docPr" | "cNvPr" | "anchor" | "inline")
            && flag(n.attribute("hidden"))
    })
}

// Do not accept an embed found in deletion markup, an extension's private
// payload or another arbitrary subtree of the selected drawing.
pub(super) fn graphic(object: Node<'_, '_>, content: Node<'_, '_>) -> bool {
    let mut parent = compat::parent(content);
    while let Some(n) = parent {
        if n == object {
            return true;
        }
        let picture = matches!(
            n.tag_name().namespace(),
            Some(
                "http://schemas.openxmlformats.org/drawingml/2006/picture"
                    | "http://purl.oclc.org/ooxml/drawingml/picture"
            )
        ) && matches!(n.tag_name().name(), "pic" | "blipFill");
        if !(picture || wp(n, "inline") || wp(n, "anchor")
            || drawing(n, "graphic") || drawing(n, "graphicData"))
        {
            return false;
        }
        parent = compat::parent(n);
    }
    false
}

#[derive(Default, Clone, Copy, Eq, PartialEq, Ord, PartialOrd)]
struct Transform {
    // DrawingML percentages in thousandths of a percent.
    trim: [u32; 4],
    horizontal: bool,
    vertical: bool,
    turns: u8,
}

fn percentage(raw: &str) -> Option<u32> {
    let value = if let Some(percent) = raw.strip_suffix('%') {
        let percent = percent.parse::<f64>().ok()?;
        if !(0.0..100.0).contains(&percent) {
            return None;
        }
        (percent * 1000.).round() as u32
    } else {
        raw.parse().ok()?
    };
    (value < 100_000).then_some(value)
}

impl Transform {
    fn read(object: Node<'_, '_>, blip: Node<'_, '_>, notes: &mut Notes) -> Option<Self> {
        let mut out = Self::default();
        let fill = compat::parent(blip)?;
        let mut crops = compat::children(fill).filter(|n| drawing(*n, "srcRect"));
        if let Some(crop) = crops.next() {
            if crops.next().is_some() {
                return None;
            }
            for (i, key) in ["l", "t", "r", "b"].iter().enumerate() {
                out.trim[i] = percentage(crop.attribute(*key).unwrap_or("0"))?;
            }
            if out.trim[0] + out.trim[2] >= 100_000 || out.trim[1] + out.trim[3] >= 100_000 {
                return None;
            }
        }
        if let Some(xfrm) = compat::descendants(object).find(|n| drawing(*n, "xfrm")) {
            out.horizontal = flag(xfrm.attribute("flipH"));
            out.vertical = flag(xfrm.attribute("flipV"));
            if let Some(value) = xfrm.attribute("rot") {
                match value.parse::<i64>() {
                    Ok(angle) if angle % 5_400_000 == 0 => {
                        out.turns = (angle / 5_400_000).rem_euclid(4) as u8
                    }
                    _ => {
                        notes.insert("Picture rotations other than quarter turns were omitted.");
                    }
                }
            }
        }
        if compat::descendants(object).any(|n| {
            drawing(n, "tile")
                || drawing(n, "custGeom")
                || drawing(n, "prstGeom") && n.attribute("prst") != Some("rect")
                || drawing(n, "effectLst") && compat::children(n).any(|c| c.is_element())
        }) || compat::children(blip)
            .any(|n| n.is_element() && !drawing(n, "extLst"))
        {
            notes.insert("Picture masks, tiling and visual effects may differ in Work.");
        }
        Some(out)
    }

    fn apply(self, mut pixels: DynamicImage) -> Option<DynamicImage> {
        if self.trim != [0; 4] {
            let scaled =
                |v: u32, size: u32| ((u64::from(v) * u64::from(size) + 50_000) / 100_000) as u32;
            let (w, h) = (pixels.width(), pixels.height());
            let [l, t, r, b] = self.trim;
            let (left, top) = (scaled(l, w), scaled(t, h));
            let width = w.checked_sub(left + scaled(r, w))?;
            let height = h.checked_sub(top + scaled(b, h))?;
            if width == 0 || height == 0 {
                return None;
            }
            pixels = pixels.crop_imm(left, top, width, height);
        }
        if self.horizontal {
            pixels = pixels.fliph();
        }
        if self.vertical {
            pixels = pixels.flipv();
        }
        Some(match self.turns {
            1 => pixels.rotate90(),
            2 => pixels.rotate180(),
            3 => pixels.rotate270(),
            _ => pixels,
        })
    }
}

#[derive(Clone, Copy)]
struct Asset {
    index: usize,
    width: u32,
    height: u32,
    display_width: u32,
    display_height: u32,
}

#[derive(Default)]
pub(super) struct Pictures {
    cache: BTreeMap<(String, Transform), Option<Asset>>,
    pixels: u64,
    bytes: usize,
}

fn png(pixels: &DynamicImage, limit: usize) -> Option<Vec<u8>> {
    let mut bytes = vec![0; limit];
    let mut destination = Cursor::new(bytes.as_mut_slice());
    pixels.write_to(&mut destination, ImageFormat::Png).ok()?;
    let written = destination.position() as usize;
    bytes.truncate(written);
    bytes.shrink_to_fit();
    Some(bytes)
}

impl Pictures {
    fn convert(
        &mut self,
        path: &str,
        bytes: &[u8],
        transform: Transform,
        notes: &mut Notes,
    ) -> Option<(String, Vec<u8>, u32, u32, u32, u32)> {
        let ext = path.rsplit_once('.')?.1.to_ascii_lowercase();
        let format = match ext.as_str() {
            "png" => ImageFormat::Png,
            "jpg" | "jpeg" => ImageFormat::Jpeg,
            "gif" => ImageFormat::Gif,
            "webp" => ImageFormat::WebP,
            _ => return None,
        };
        if bytes.len() > IMAGE_LIMIT || image::guess_format(bytes).ok()? != format {
            return None;
        }
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(12_000);
        limits.max_image_height = Some(12_000);
        limits.max_alloc = Some(128 * 1024 * 1024);
        let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
        reader.limits(limits);
        let mut decoder = reader.into_decoder().ok()?;
        let (width, height) = decoder.dimensions();
        let pixels = u64::from(width) * u64::from(height);
        if !(1..=24_000_000).contains(&pixels) || decoder.total_bytes() > 128 * 1024 * 1024 {
            return None;
        }
        let orientation = decoder.orientation().ok()?;
        let static_conversion = matches!(format, ImageFormat::Gif | ImageFormat::WebP);
        if !static_conversion
            && transform == Transform::default()
            && orientation == image::metadata::Orientation::NoTransforms
        {
            // Preserve original PNG/JPEG bytes and avoid recompression.
            return Some((ext, bytes.to_vec(), width, height, width, height));
        }
        if self.pixels + pixels > 64_000_000 || self.bytes >= MEDIA_LIMIT {
            return None;
        }
        self.pixels += pixels;
        let mut image = DynamicImage::from_decoder(decoder).ok()?;
        image.apply_orientation(orientation);
        let rendered = transform.apply(image)?;
        let display_size = (rendered.width(), rendered.height());
        let mut size = display_size;
        let limit = IMAGE_LIMIT.min(MEDIA_LIMIT.checked_sub(self.bytes)?);
        let data = if let Some(bytes) = png(&rendered, limit) {
            bytes
        } else {
            let smaller = DynamicImage::ImageRgba8(rendered.thumbnail(1360, 1360).into_rgba8());
            let bytes = png(&smaller, limit)?;
            size = (smaller.width(), smaller.height());
            notes.insert(
                "Some large pictures were reduced in resolution to fit Work’s image limits.",
            );
            bytes
        };
        if static_conversion {
            notes.insert(
                "GIF and WebP pictures use a still PNG. Animation stays in the original Word file.",
            );
        }
        if transform != Transform::default()
            || orientation != image::metadata::Orientation::NoTransforms
        {
            notes.insert("Picture crops, flips and quarter turns are applied to the editable copy. The original file retains the source pictures.");
        }
        Some(("png".into(), data, size.0, size.1, display_size.0, display_size.1))
    }
}

#[path = "ordinary_startup_work_docx_vml.rs"]
mod vml;

struct Picture<'a> {
    id: &'a str,
    transform: Transform,
    width: Option<f64>,
    height: Option<f64>,
    alt: Option<&'a str>,
}

fn drawing_picture<'a, 'i>(object: Node<'a, 'i>, notes: &mut Notes) -> Option<Picture<'a>> {
    let mut blips = compat::descendants(object)
        .filter(|n| drawing(*n, "blip") && graphic(object, *n));
    let Some(blip) = blips.next() else {
        return None;
    };
    if blips.next().is_some() {
        return None;
    }
    let Some(transform) = Transform::read(object, blip, notes) else {
        notes.insert(CROP_OMITTED);
        return None;
    };
    let property = |key: &str| compat::descendants(object)
        .find(|n| wp(*n, key) && graphic(object, *n));
    if property("anchor").is_some() {
        notes.insert("Floating pictures are placed inline.");
    }
    let extent = property("extent");
    let dimension = |key: &str| {
        extent
            .and_then(|n| n.attribute(key))
            .and_then(|v| v.parse::<u64>().ok())
            .filter(|v| *v > 0)
            .map(|v| v as f64 / 12700.)
    };
    let width = dimension("cx");
    let height = dimension("cy");
    let alt = property("docPr")
        .and_then(|n| {
            ["descr", "title", "name"]
                .iter()
                .find_map(|key| n.attribute(*key).filter(|s| !s.trim().is_empty()))
        });
    Some(Picture { id: relation(blip, "embed")?, transform, width, height, alt })
}

impl Reader<'_, '_> {
    pub(super) fn picture(&mut self, object: Node<'_, '_>) -> Result<Option<Value>> {
        let picture = if tag(object) == "pict" {
            vml::read(object, &mut self.notes)
        } else {
            drawing_picture(object, &mut self.notes)
        };
        let Some(Picture { id, transform, mut width, mut height, alt }) = picture else {
            return Ok(None);
        };
        let Some((kind, path)) = self.links.get(id) else {
            return Ok(None);
        };
        if kind != "image" || !path.starts_with("word/media/") {
            return Ok(None);
        }
        let Some(bytes) = self.parts.get(path) else {
            return Ok(None);
        };
        let key = (path.clone(), transform);
        let asset = if let Some(existing) = self.pictures.cache.get(&key) {
            *existing
        } else {
            self.budget.check()?;
            if self.pictures.cache.len() >= 512 {
                return Err(LIMIT);
            }
            let converted = if self.images.len() >= 64 {
                None
            } else {
                self.pictures
                    .convert(path, bytes, transform, &mut self.notes)
            };
            self.budget.check()?;
            let asset = match converted {
                Some((ext, data, width, height, display_width, display_height))
                    if data.len() <= MEDIA_LIMIT - self.pictures.bytes =>
                {
                    let index = self.images.len();
                    self.pictures.bytes += data.len();
                    self.images.push((ext, data));
                    Some(Asset {
                        index,
                        width,
                        height,
                        display_width,
                        display_height,
                    })
                }
                _ => {
                    self.notes.insert("Unsupported pictures and images beyond Work’s size or count limits were omitted.");
                    None
                }
            };
            self.pictures.cache.insert(key, asset);
            asset
        };
        let Some(asset) = asset else {
            return Ok(None);
        };
        if transform.turns % 2 == 1 {
            std::mem::swap(&mut width, &mut height);
        }
        if asset.width == 0 || asset.height == 0 { return Ok(None); }
        let ratio = asset.display_width as f64 / asset.display_height as f64;
        let (w, h) = match (width, height) {
            (Some(w), Some(h)) => (w, h),
            (Some(w), None) => (w, w / ratio),
            (None, Some(h)) => (h * ratio, h),
            _ => {
                self.notes
                    .insert("Missing picture sizes were estimated from the embedded pixels.");
                (asset.display_width as f64 * 0.75, asset.display_height as f64 * 0.75)
            }
        };
        let scale = (2400. / w.max(h)).min(1.);
        let alt = alt.unwrap_or("Imported image");
        if alt.encode_utf16().count() > 2000 {
            return Err(LIMIT);
        }
        Ok(Some(
            json!({"type":"image","assetId":format!("office-image-{}", asset.index),
            "width":(w*scale).max(1.),"height":(h*scale).max(1.),"alt":alt}),
        ))
    }
}
