// A screen coordinate belongs only to one reviewed client image. Keep a
// digest, not an accessible screenshot cache. Local rechecks never go to
// the model. An animated or focus-sensitive target must be inspected again.
#[derive(Clone)]
struct FrameProof {
    dimensions: (u32, u32),
    digest: [u8; 32],
}

impl Directory {
    fn frame(&self, id: &str, observation: &str) -> Read<&FrameProof> {
        self.observation.as_ref()
            .filter(|o| o.window == id && o.id == observation && Instant::now() < o.expires)
            .and_then(|o| o.frame.as_ref()).ok_or(EXPIRED)
    }
}

impl Prepared {
    fn image_size(&self) -> (u32, u32) {
        if let (Some(w), Some(h)) = (self.value["width"].as_u64(), self.value["height"].as_u64()) {
            (w as u32, h as u32)
        } else {
            self.directory.observation.as_ref().and_then(|o| o.frame.as_ref())
                .map_or((1, 1), FrameProof::preview_size)
        }
    }
}

impl FrameProof {
    fn capture(pixels: &image::RgbaImage) -> Option<Self> {
        use sha2::{Digest, Sha256};
        if pixels.width() == 0 || pixels.height() == 0 || pixels.pixels().any(|p| p[3] != 255) {
            return None;
        }
        Some(Self { dimensions: pixels.dimensions(), digest: Sha256::digest(pixels.as_raw()).into() })
    }

    fn verify(&self, window: &catalog::WindowIdentity, current: &dyn Fn() -> bool) -> Read<image::RgbaImage> {
        if !current() || !window.current_if(current) { return Err(EXPIRED); }
        let pixels = capture::capture(window, current)?;
        if !current() || pixels.dimensions() != self.dimensions || Self::capture(&pixels)
            .is_none_or(|other| self.digest != other.digest) || !window.current_if(current)
        { return Err(EXPIRED); }
        Ok(pixels)
    }

    fn preview_size(&self) -> (u32, u32) {
        let (w, h) = self.dimensions;
        let scale = (560.0 / w as f64).min(226.0 / h as f64).min(1.0);
        (((w as f64 * scale).round() as u32).max(1), ((h as f64 * scale).round() as u32).max(1))
    }

    fn description(&self, action: &Action) -> Read<String> {
        let point = |x: f64, y: f64| -> Read<String> {
            if !(0.0..=1.0).contains(&x) || !(0.0..=1.0).contains(&y) { return Err(EXPIRED); }
            let (w,h) = self.dimensions;
            Ok(format!("({}, {})", (x * (w-1) as f64).round() as u32, (y * (h-1) as f64).round() as u32))
        };
        let ticks = |value: i32| value.signum() * ((value.abs() + 119) / 120);
        match *action {
            Action::Point {x, y, ..} => Ok(format!("Click once at {}?", point(x, y)?)),
            Action::Drag {x, y, to_x, to_y, ..} =>
                Ok(format!("Drag from {} to {}?", point(x, y)?, point(to_x, to_y)?)),
            Action::Scroll {x, y, delta_x, delta_y, ..} if (-1200..=1200).contains(&delta_x)
                && (-1200..=1200).contains(&delta_y) && (delta_x != 0 || delta_y != 0) =>
                Ok(format!("Scroll at {}? Horizontal {:+} and vertical {:+} wheel steps. Positive means right or down.",
                    point(x,y)?, ticks(delta_x), ticks(delta_y))),
            _ => Err(EXPIRED),
        }
    }

    fn marked(&self, pixels: image::RgbaImage, action: &Action) -> Read<Arc<RenderImage>> {
        let (width, height) = self.preview_size();
        let mut preview = image::imageops::resize(&pixels, width, height, image::imageops::FilterType::Triangle);
        for pixel in preview.pixels_mut() { pixel.0.swap(0, 2); }
        let mut mark = |x:f64, y:f64, color: [u8;4]| {
            let left = (x * f64::from(width - 1)).round() as i32;
            let top = (y * f64::from(height - 1)).round() as i32;
            for a in -10..=10 {
                for b in -10..=10 {
                    let d = a * a + b * b;
                    let (px, py) = ((left + a) as u32, (top + b) as u32);
                    if px < width && py < height && (24..=100).contains(&d) {
                        preview.put_pixel(px, py, image::Rgba(if (36..=76).contains(&d) {color} else {[255;4]}));
                    }
                }
            }
        };
        match *action {
            Action::Point {x,y,..} | Action::Scroll {x,y,..} | Action::Drag {x,y,..} =>
                mark(x,y,[40,50,235,255]),
            _ => return Err(EXPIRED),
        }
        if let Action::Drag {to_x,to_y,..} = *action { mark(to_x,to_y,[245,88,25,255]); }
        Ok(Arc::new(RenderImage::new(vec![image::Frame::new(preview)])))
    }
}
