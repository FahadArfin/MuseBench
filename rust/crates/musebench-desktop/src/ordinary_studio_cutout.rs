//! Manual selection and alpha-mask editing for imported Studio images.
//! This is deliberately independent of semantic segmentation providers.
use ::image::{ImageDecoder, ImageEncoder, RgbaImage};
use std::io::Cursor;

const MAX_INPUT: usize = 32 * 1024 * 1024;
const MAX_SIDE: u32 = 4096;
const MAX_PIXELS: u64 = 16_000_000;

/// Coordinates are source-image pixels, with the origin at the upper left.
pub(super) struct Cutout {
    source: RgbaImage,
    mask: Vec<u8>,
}

impl Cutout {
    /// Decode a bounded PNG, JPEG, or WebP. No file paths or provider calls are retained.
    pub(super) fn decode(bytes: &[u8]) -> Result<Self, &'static str> {
        if bytes.is_empty() || bytes.len() > MAX_INPUT {
            return Err("Image must be under 32 MB");
        }
        let format = ::image::guess_format(bytes).map_err(|_| "Unsupported image")?;
        if !matches!(
            format,
            ::image::ImageFormat::Png | ::image::ImageFormat::Jpeg | ::image::ImageFormat::WebP
        ) {
            return Err("Choose a PNG, JPEG or WebP image");
        }
        let mut reader = ::image::ImageReader::with_format(Cursor::new(bytes), format);
        let mut limits = ::image::Limits::default();
        limits.max_image_width = Some(MAX_SIDE);
        limits.max_image_height = Some(MAX_SIDE);
        limits.max_alloc = Some(128 * 1024 * 1024);
        reader.limits(limits);
        let mut decoder = reader
            .into_decoder()
            .map_err(|_| "Could not decode image")?;
        let orientation = decoder
            .orientation()
            .map_err(|_| "Could not read image orientation")?;
        let mut decoded =
            ::image::DynamicImage::from_decoder(decoder).map_err(|_| "Could not decode image")?;
        decoded.apply_orientation(orientation);
        let source = decoded.into_rgba8();
        let (w, h) = source.dimensions();
        if w == 0 || h == 0 || u64::from(w) * u64::from(h) > MAX_PIXELS {
            return Err("Image dimensions exceed the limit");
        }
        Ok(Self {
            source,
            mask: vec![0; (w as usize) * (h as usize)],
        })
    }

    pub(super) fn dimensions(&self) -> (u32, u32) {
        self.source.dimensions()
    }

    /// Replace the mask with a rectangular selection. Endpoints are inclusive and clamped.
    pub(super) fn select_rect(&mut self, a: (u32, u32), b: (u32, u32)) {
        let (w, h) = self.dimensions();
        let x0 = a.0.min(b.0).min(w - 1);
        let x1 = a.0.max(b.0).min(w - 1);
        let y0 = a.1.min(b.1).min(h - 1);
        let y1 = a.1.max(b.1).min(h - 1);
        self.mask.fill(0);
        for y in y0..=y1 {
            let start = (y * w + x0) as usize;
            self.mask[start..start + (x1 - x0 + 1) as usize].fill(255);
        }
    }

    pub(super) fn select_all(&mut self) {
        self.mask.fill(255);
    }
    pub(super) fn clear(&mut self) {
        self.mask.fill(0);
    }
    pub(super) fn has_selection(&self) -> bool {
        self.mask.iter().any(|&v| v != 0)
    }

    /// Paint a circular add/remove brush. Radius and coordinates are in source pixels.
    pub(super) fn brush(&mut self, x: u32, y: u32, radius: u32, add: bool) {
        let (w, h) = self.dimensions();
        if x >= w || y >= h {
            return;
        }
        let radius = radius.min(MAX_SIDE);
        let r2 = i64::from(radius) * i64::from(radius);
        for py in y.saturating_sub(radius)..=y.saturating_add(radius).min(h - 1) {
            for px in x.saturating_sub(radius)..=x.saturating_add(radius).min(w - 1) {
                let dx = i64::from(px) - i64::from(x);
                let dy = i64::from(py) - i64::from(y);
                if dx * dx + dy * dy <= r2 {
                    self.mask[(py * w + px) as usize] = if add { 255 } else { 0 };
                }
            }
        }
    }

    /// Export the selected pixels as PNG, preserving the imported image's alpha.
    pub(super) fn png(&self) -> Result<Vec<u8>, &'static str> {
        if !self.has_selection() {
            return Err("Select an area first");
        }
        let mut result = self.source.clone();
        for (pixel, &mask) in result.pixels_mut().zip(&self.mask) {
            pixel.0[3] = ((u16::from(pixel.0[3]) * u16::from(mask) + 127) / 255) as u8;
        }
        let mut bytes = Vec::new();
        ::image::codecs::png::PngEncoder::new(&mut bytes)
            .write_image(
                result.as_raw(),
                result.width(),
                result.height(),
                ::image::ExtendedColorType::Rgba8,
            )
            .map_err(|_| "Could not encode cutout")?;
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> Cutout {
        let source = RgbaImage::from_fn(4, 3, |x, y| ::image::Rgba([x as u8, y as u8, 7, 128]));
        Cutout {
            source,
            mask: vec![0; 12],
        }
    }
    #[::core::prelude::v1::test]
    fn selection_and_brush_preserve_original_alpha() {
        let mut c = sample();
        assert!(c.png().is_err());
        c.select_rect((2, 1), (1, 0));
        c.brush(1, 0, 0, false);
        c.brush(3, 2, 0, true);
        let out = ::image::load_from_memory(&c.png().unwrap())
            .unwrap()
            .to_rgba8();
        assert_eq!(out.get_pixel(1, 0).0[3], 0);
        assert_eq!(out.get_pixel(2, 0).0[3], 128);
        assert_eq!(out.get_pixel(3, 2).0[3], 128);
        assert_eq!(out.get_pixel(0, 2).0[3], 0);
        c.clear();
        assert!(!c.has_selection());
        c.select_all();
        assert!(c.has_selection());
    }
    #[::core::prelude::v1::test]
    fn rejects_invalid_and_oversized_input_and_round_trips_png() {
        assert!(Cutout::decode(b"not an image").is_err());
        assert!(Cutout::decode(&vec![0; MAX_INPUT + 1]).is_err());
        let mut c = sample();
        c.select_all();
        let decoded = Cutout::decode(&c.png().unwrap()).unwrap();
        assert_eq!(decoded.dimensions(), (4, 3));
        assert!(!decoded.has_selection());
    }
}

use super::*;

/// State retained by Studio; the preview comes from the explicitly pasted image.
pub(super) struct CutoutState {
    image: Option<Arc<Image>>,
    cutout: Option<Cutout>,
    add: bool,
    note: &'static str,
}
impl CutoutState {
    pub(super) fn new() -> Self {
        Self {
            image: None,
            cutout: None,
            add: true,
            note: "Paste an image to begin.",
        }
    }
}

impl Cutout {
    fn cell_bounds(&self, col: u32, row: u32, cols: u32, rows: u32) -> (u32, u32, u32, u32) {
        let (w, h) = self.dimensions();
        (
            col * w / cols,
            row * h / rows,
            (col + 1) * w / cols,
            (row + 1) * h / rows,
        )
    }
    fn paint_cell(&mut self, col: u32, row: u32, cols: u32, rows: u32, add: bool) {
        let (x0, y0, x1, y1) = self.cell_bounds(col, row, cols, rows);
        let (w, _) = self.dimensions();
        for y in y0..y1 {
            self.mask[(y * w + x0) as usize..(y * w + x1) as usize].fill(if add { 255 } else { 0 });
        }
    }
    fn cell_selected(&self, col: u32, row: u32, cols: u32, rows: u32) -> bool {
        let (x, y, _, _) = self.cell_bounds(col, row, cols, rows);
        self.mask[(y * self.dimensions().0 + x) as usize] != 0
    }
}

impl OrdinaryStartupView {
    pub(super) fn studio_cutout_view(&self, cx: &mut Context<Self>) -> Div {
        let state = &self.studio.cutout;
        let mut controls = div().flex().flex_wrap().gap_2().child(
            Button::new("cutout.paste")
                .label("Paste image")
                .on_activate(
                    false,
                    cx.listener(|v, _, _, cx| {
                        let image = cx.read_from_clipboard().and_then(|item| {
                            item.entries.into_iter().find_map(|entry| {
                                if let gpui_kit::ClipboardEntry::Image(image) = entry {
                                    Some(image)
                                } else {
                                    None
                                }
                            })
                        });
                        if let Some(image) = image {
                            match Cutout::decode(&image.bytes) {
                                Ok(cutout) => {
                                    v.studio.cutout.image = Some(Arc::new(image));
                                    v.studio.cutout.cutout = Some(cutout);
                                    v.studio.cutout.note =
                                        "Choose Add or Erase, then select grid cells.";
                                }
                                Err(message) => v.studio.cutout.note = message,
                            }
                        } else {
                            v.studio.cutout.note = "Copy an image to the clipboard first.";
                        }
                        cx.notify();
                    }),
                ),
        );
        if let (Some(image), Some(cutout)) = (&state.image, &state.cutout) {
            for (add, label) in [(true, "Add cells"), (false, "Erase cells")] {
                controls = controls.child(
                    Button::new(("cutout.mode", add as usize))
                        .label(label)
                        .selected(state.add == add)
                        .on_activate(
                            false,
                            cx.listener(move |v, _, _, cx| {
                                v.studio.cutout.add = add;
                                cx.notify();
                            }),
                        ),
                );
            }
            controls = controls
                .child(Button::new("cutout.all").label("Select all").on_activate(
                    false,
                    cx.listener(|v, _, _, cx| {
                        if let Some(c) = &mut v.studio.cutout.cutout {
                            c.select_all();
                        }
                        cx.notify();
                    }),
                ))
                .child(
                    Button::new("cutout.clear")
                        .label("Clear selection")
                        .on_activate(
                            false,
                            cx.listener(|v, _, _, cx| {
                                if let Some(c) = &mut v.studio.cutout.cutout {
                                    c.clear();
                                }
                                cx.notify();
                            }),
                        ),
                )
                .child(
                    Button::new("cutout.copy")
                        .label("Copy transparent PNG")
                        .on_activate(
                            !cutout.has_selection(),
                            cx.listener(|v, _, _, cx| {
                                if let Some(c) = &v.studio.cutout.cutout {
                                    match c.png() {
                                        Ok(bytes) => {
                                            cx.write_to_clipboard(ClipboardItem::new_image(
                                                &Image::from_bytes(ImageFormat::Png, bytes),
                                            ));
                                            v.studio.cutout.note = "Transparent cutout copied.";
                                        }
                                        Err(message) => v.studio.cutout.note = message,
                                    }
                                }
                                cx.notify();
                            }),
                        ),
                );
            let (width, height) = cutout.dimensions();
            let cols = width.min(8);
            let rows = height.min(8);
            let mut grid = div().absolute().size_full().flex().flex_col();
            for row in 0..rows {
                let mut line = div().flex().flex_1().w_full();
                for col in 0..cols {
                    let selected = cutout.cell_selected(col, row, cols, rows);
                    line = line.child(
                        div()
                            .id(("cutout.cell", (row * cols + col) as usize))
                            .role(Role::Button)
                            .aria_label(format!(
                                "{} row {}, column {}",
                                if selected { "Selected" } else { "Unselected" },
                                row + 1,
                                col + 1
                            ))
                            .flex_1()
                            .h_full()
                            .border_1()
                            .border_color(rgba(0xffffff66))
                            .bg(if selected {
                                rgba(0x3b82f655)
                            } else {
                                rgba(0x00000000)
                            })
                            .cursor_pointer()
                            .on_click(cx.listener(move |v, _, _, cx| {
                                let state = &mut v.studio.cutout;
                                if let Some(c) = &mut state.cutout {
                                    c.paint_cell(col, row, cols, rows, state.add);
                                }
                                cx.notify();
                            })),
                    );
                }
                grid = grid.child(line);
            }
            let scale = 280.0 / width.max(height) as f32;
            let preview = div()
                .relative()
                .w(px(width as f32 * scale))
                .h(px(height as f32 * scale))
                .child(img(image.clone()).size_full().object_fit(ObjectFit::Fill))
                .child(grid);
            return div()
                .flex()
                .flex_col()
                .gap_2()
                .mt_3()
                .child(
                    "Manual cutout · select grid cells; automatic object detection is unavailable.",
                )
                .child(controls)
                .child(preview)
                .child(state.note);
        }
        div()
            .flex()
            .flex_col()
            .gap_2()
            .mt_3()
            .child("Manual cutout · select grid cells; automatic object detection is unavailable.")
            .child(controls)
            .child(state.note)
    }
}
#[cfg(test)]
#[::core::prelude::v1::test]
fn cell_edits_cover_uneven_dimensions_without_gaps() {
    let mut c = Cutout {
        source: RgbaImage::new(5, 3),
        mask: vec![0; 15],
    };
    for row in 0..2 {
        for col in 0..2 {
            c.paint_cell(col, row, 2, 2, true);
        }
    }
    assert!(c.mask.iter().all(|&m| m == 255));
    c.paint_cell(1, 1, 2, 2, false);
    assert!(!c.cell_selected(1, 1, 2, 2));
    assert!(c.cell_selected(0, 1, 2, 2));
}
