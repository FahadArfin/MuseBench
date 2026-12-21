//! Transient brush masks in oriented source pixels. Like image-edits.mjs,
//! each stroke contributes its nearest segment once, even at intersections.
//! No brush data goes into the saved scene's geometric image mask field.

#[path = "creative_image_selection_history.rs"]
mod history;
pub use history::SelectionEditor;

#[derive(Clone)]
struct Stroke {
    erase: bool,
    radius: f64,
    points: Vec<[f64; 2]>,
}

#[derive(Clone)]
pub struct Selection {
    asset: String,
    size: [u32; 2],
    strokes: Vec<Stroke>,
    points: usize,
    inverted: bool,
    feather: u32,
}

pub const MAX_PIXELS: usize = 16_000_000;

impl Selection {
    pub fn new(asset: String, width: u32, height: u32) -> Option<Self> {
        if asset.is_empty() || !(1..=16384).contains(&width) || !(1..=16384).contains(&height) {
            return None;
        }
        Some(Self {
            asset, size: [width, height], strokes: Vec::new(), points: 0, inverted: false, feather: 0,
        })
    }

    pub fn matches(&self, asset: &str, width: u32, height: u32) -> bool {
        self.asset == asset && self.size == [width, height]
    }

    pub fn count(&self) -> usize { self.strokes.len() }
    pub fn inverted(&self) -> bool { self.inverted }
    pub fn feather(&self) -> u32 { self.feather }
    pub fn set_feather(&mut self, value: u32) { self.feather = value.min(256); }
    pub fn invert(&mut self) { self.inverted = !self.inverted; }
    pub fn clear(&mut self, all: bool) {
        self.strokes.clear();
        self.points = 0;
        self.inverted = all;
    }

    pub fn undo(&mut self) {
        if let Some(stroke) = self.strokes.pop() { self.points -= stroke.points.len(); }
    }

    fn contains(&self, [x, y]: [f64; 2]) -> bool {
        (0.0..=f64::from(self.size[0])).contains(&x)
            && (0.0..=f64::from(self.size[1])).contains(&y)
    }

    pub fn begin(&mut self, at: [f64; 2], radius: u32, erase: bool) -> bool {
        if !self.contains(at) || !(1..=16384).contains(&radius)
            || self.strokes.len() >= 2000 || self.points >= 100_000
        {
            return false;
        }
        // Invert applies to the whole result. Reverse subsequent strokes so
        // the tool labelled Erase always removes visible selection.
        self.strokes.push(Stroke {
            erase: erase != self.inverted, radius: f64::from(radius), points: vec![at],
        });
        self.points += 1;
        true
    }

    pub fn extend(&mut self, at: [f64; 2]) -> bool {
        if !self.contains(at) || self.points >= 100_000 { return false; }
        let Some(stroke) = self.strokes.last_mut() else { return false; };
        if stroke.points.len() >= 20_000 { return false; }
        if stroke.points.last() != Some(&at) {
            stroke.points.push(at);
            self.points += 1;
        }
        true
    }

    pub fn raster(&self, width: u32, height: u32, current: impl Fn() -> bool) -> Option<Vec<u8>> {
        if width == 0 || height == 0 || width > self.size[0] || height > self.size[1] {
            return None;
        }
        let n = (width as usize).checked_mul(height as usize)?;
        if n > MAX_PIXELS || !current() { return None; }
        let mut alpha = vec![0u8; n];
        let mut strength = vec![0u8; n];
        let mut budget = if n < 1_000_000 { 32_000_000usize } else { 256_000_000usize };
        let sx = f64::from(self.size[0]) / f64::from(width);
        let sy = f64::from(self.size[1]) / f64::from(height);
        let feather = f64::from(self.feather);
        let stride = width as usize;
        for stroke in &self.strokes {
            let reach = stroke.radius + feather;
            let (mut left, mut top, mut right, mut bottom) = (stride, height as usize, 0, 0);
            for (index, &[bx, by]) in stroke.points.iter().enumerate() {
                let [ax, ay] = stroke.points[index.saturating_sub(1)];
                let (dx, dy) = (bx - ax, by - ay);
                let len2 = dx * dx + dy * dy;
                let x0 = ((ax.min(bx) - reach) / sx).floor().max(0.) as usize;
                let x1 = (((ax.max(bx) + reach) / sx).ceil() as usize).min(stride);
                let y0 = ((ay.min(by) - reach) / sy).floor().max(0.) as usize;
                let y1 = (((ay.max(by) + reach) / sy).ceil() as usize).min(height as usize);
                budget = budget.checked_sub((x1 - x0) * (y1 - y0))?;
                left = left.min(x0);
                right = right.max(x1);
                top = top.min(y0);
                bottom = bottom.max(y1);
                for y in y0..y1 {
                    if !current() { return None; }
                    let py = (y as f64 + 0.5) * sy - ay;
                    for x in x0..x1 {
                        let pixel = &mut strength[y * stride + x];
                        if *pixel == 255 { continue; }
                        let px = (x as f64 + 0.5) * sx - ax;
                        let t = if len2 == 0. { 0. } else {
                            ((px * dx + py * dy) / len2).clamp(0., 1.)
                        };
                        let d2 = (px - t * dx).powi(2) + (py - t * dy).powi(2);
                        if d2 <= stroke.radius * stroke.radius {
                            *pixel = 255;
                        } else if feather > 0. && d2 < reach * reach {
                            let coverage = ((reach - d2.sqrt()) / feather * 255.).round() as u8;
                            *pixel = (*pixel).max(coverage);
                        }
                    }
                }
            }
            budget = budget.checked_sub((right - left) * (bottom - top))?;
            for y in top..bottom {
                if !current() { return None; }
                for i in (y * stride + left)..(y * stride + right) {
                    let coverage = u32::from(std::mem::take(&mut strength[i]));
                    let a = u32::from(alpha[i]);
                    let base = if stroke.erase { 0 } else { 255 };
                    alpha[i] = ((a * (255 - coverage) + base * coverage + 127) / 255) as u8;
                }
            }
        }
        if self.inverted {
            for value in &mut alpha { *value = 255 - *value; }
        }
        current().then_some(alpha)
    }
}
