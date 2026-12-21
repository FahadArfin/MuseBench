//! Unsaved image controls use the same source coordinate space as the exported SVG viewBox.
//! The crop stays in original percentages even when the frame, mask or flips change.
use super::Settings;
use serde_json::Value;

/// Project exactly the same reference swap for a transient preview and a saved edit.
pub fn relink(
    doc: &mut Value,
    surface: &str,
    id: &str,
    asset: &str,
    hash: &str,
) -> Option<Settings> {
    let (original, _) = Frame::selected(doc, surface, id)?;
    if original == asset {
        return None;
    }
    doc["assets"].as_array()?.iter().find(|a| {
        a["id"] == asset && a["hash"] == hash
            && matches!(a["mediaType"].as_str(), Some("image/jpeg" | "image/png" | "image/webp"))
    })?;
    let board = doc["data"]["artboards"].as_array_mut()?.iter_mut().find(|b| b["id"] == surface)?;
    let node = board["nodes"].as_array_mut()?.iter_mut().find(|n| n["id"] == id)?;
    let before = Settings::read(node)?;
    node["assetId"] = Value::String(asset.into());
    Some(before)
}

#[derive(Clone, Copy)]
pub struct Frame {
    pub width: f64,
    pub height: f64,
    source_ratio: f64,
}

impl Frame {
    /// Resolve only the active visible, editable layer in this exact saved scene.
    pub fn selected<'a>(doc: &'a Value, surface: &str, id: &str) -> Option<(&'a str, Self)> {
        let data = &doc["data"];
        if !matches!(doc["kind"].as_str(), Some("design" | "image"))
            || data["activeArtboardId"].as_str().or_else(|| data["artboards"][0]["id"].as_str())
                != Some(surface)
        {
            return None;
        }
        let board = data["artboards"].as_array()?.iter().find(|b| b["id"] == surface)?;
        let node = board["nodes"].as_array()?.iter().find(|n| n["id"] == id)?;
        if node["locked"] == true || node["hidden"] == true || !Settings::read(node)?.valid() {
            return None;
        }
        let asset = node["assetId"].as_str()?;
        let meta = doc["assets"].as_array()?.iter().find(|a| a["id"] == asset)?;
        let positive = |v: &Value| v.as_f64().filter(|n| n.is_finite() && *n > 0.);
        let width = positive(&node["width"])?;
        let height = positive(&node["height"])?;
        // Older projects without measured asset dimensions use the layer's intrinsic size.
        let source_ratio = match (positive(&meta["width"]), positive(&meta["height"])) {
            (Some(w), Some(h)) => w / h,
            _ => width / height,
        };
        Some((asset, Self { width, height, source_ratio }))
    }

    /// Centered SVG meet/slice. The normalized crop is clipped independently of the
    /// destination so contain never reveals pixels just outside the crop.
    pub fn project(self, settings: &Settings) -> Option<Projection> {
        if !settings.valid() {
            return None;
        }
        let [x, y, w, h, brightness, contrast, saturation] = settings.numbers;
        let ratio = self.source_ratio * w / h / (self.width / self.height);
        if !ratio.is_finite() || ratio <= 0. {
            return None;
        }
        let (sx, sy) = if (ratio >= 1.) == settings.cover {
            (1. / ratio, 1.)
        } else {
            (1., ratio)
        };
        Some(Projection {
            cx: (x + 0.5 * w) / 100.,
            cy: (y + 0.5 * h) / 100.,
            width: w / 100.,
            height: h / 100.,
            sx: if settings.flip_x { -sx } else { sx },
            sy: if settings.flip_y { -sy } else { sy },
            radius: match settings.mask {
                1 => 0.5,
                2 => 0.12,
                _ => 0.,
            },
            brightness: (1. + brightness) as f32,
            contrast: contrast as f32,
            saturation: saturation as f32,
        })
    }
}

pub struct Projection {
    cx: f64,
    cy: f64,
    width: f64,
    height: f64,
    sx: f64,
    sy: f64,
    radius: f64,
    brightness: f32,
    contrast: f32,
    saturation: f32,
}

impl Projection {
    /// Map the final unrotated layer back to the normalized original.
    pub fn source(&self, u: f64, v: f64) -> Option<[f64; 2]> {
        let (x, y) = (u - 0.5, v - 0.5);
        let edge = 0.5 - self.radius;
        let (dx, dy) = ((x.abs() - edge).max(0.), (y.abs() - edge).max(0.));
        if dx * dx + dy * dy > self.radius * self.radius {
            return None;
        }
        let (x, y) = (x * self.sx, y * self.sy);
        if x.abs() > 0.5 || y.abs() > 0.5 {
            return None;
        }
        Some([self.cx + x * self.width, self.cy + y * self.height])
    }

    /// CSS brightness, contrast, then saturate, operating on unpremultiplied sRGB.
    pub fn color(&self, rgb: [f32; 3]) -> [u8; 3] {
        let channels = rgb.map(|c| {
            let c = (c * self.brightness).clamp(0., 255.);
            ((c - 127.5) * self.contrast + 127.5).clamp(0., 255.)
        });
        let gray = 0.213 * channels[0] + 0.715 * channels[1] + 0.072 * channels[2];
        channels.map(|c| (gray + (c - gray) * self.saturation).round().clamp(0., 255.) as u8)
    }
}

#[derive(Clone, Copy)]
pub struct Crop(pub [f64; 4]);

impl Crop {
    pub const FULL: Self = Self([0., 0., 100., 100.]);

    pub fn match_frame(self, frame: Frame) -> Self {
        self.aspect(frame.source_ratio, frame.width / frame.height)
    }

    /// Largest crop with this physical aspect, centered as close as possible to
    /// the previous subject. The source aspect is independent of preview size.
    pub fn aspect(self, source: f64, target: f64) -> Self {
        let [x, y, w, h] = self.0;
        let ratio = target / source;
        let width = 100. * ratio.min(1.);
        let height = 100. * (1. / ratio).min(1.);
        Self([
            (x + (w - width) / 2.).clamp(0., 100. - width),
            (y + (h - height) / 2.).clamp(0., 100. - height),
            width,
            height,
        ])
    }

    /// Offsets are relative to pointer-down, never the last event. Corner and
    /// edge drags hold the opposite edge still. A center drag preserves size.
    pub fn drag(self, handle: [i8; 2], delta: [f64; 2]) -> Self {
        let mut values = self.0;
        for axis in 0..2 {
            let (start, length) = (values[axis], values[axis + 2]);
            let end = (start + length).min(100.);
            // Keep a pre-existing sub-percent crop usable without expanding it on click.
            let min = length.min(1.);
            if delta[axis] == 0. {
                continue;
            }
            let exact = |v: f64| (v * 1000.).round() / 1000.;
            if handle == [0, 0] {
                values[axis] = exact(start + delta[axis]).clamp(0., (100. - length).max(0.));
            } else if handle[axis] < 0 {
                values[axis] = exact(start + delta[axis]).clamp(0., (end - min).max(0.));
                values[axis + 2] = end - values[axis];
            } else if handle[axis] > 0 {
                values[axis + 2] = exact(length + delta[axis]).clamp(min, (100. - start).max(min));
            }
        }
        Self(values)
    }
}
