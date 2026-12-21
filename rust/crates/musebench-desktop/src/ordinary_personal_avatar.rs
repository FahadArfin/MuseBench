use super::*;
use crate::platform_runtime::chosen::{Choice, Chooser, PreviewFile};
use ::image::{imageops::FilterType, ImageEncoder, RgbaImage};
use std::io::Read;

const SIDE: u32 = SavedLocalProfile::PHOTO_SIDE;
const INVALID: &str = "Choose a still PNG, JPEG or WebP up to 8 MB and 16 megapixels.";

struct Crop {
    raster: RgbaImage,
    zoom: u32,
    x: u32,
    y: u32,
}

impl Crop {
    fn read(file: std::fs::File) -> Option<Self> {
        const MAX: u64 = 8 * 1024 * 1024;
        let len = file.metadata().ok()?.len();
        if len == 0 || len > MAX { return None; }
        let leaf = crate::native_file_name::import_file_name(&file, "documentPreview").ok()?;
        let mime = match leaf.rsplit_once('.')?.1.to_ascii_lowercase().as_str() {
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "webp" => "image/webp",
            _ => return None,
        };
        let mut bytes = Vec::with_capacity(len as usize);
        file.take(MAX + 1).read_to_end(&mut bytes).ok()?;
        if bytes.len() as u64 != len { return None; }
        let image = musebench_platform::image_media::decode_raster(&bytes, mime)?;
        let raster = if image.width().max(image.height()) > 1024 {
            image.resize(1024, 1024, FilterType::Triangle).into_rgba8()
        } else {
            image.into_rgba8()
        };
        Some(Self { raster, zoom: 4, x: 5, y: 5 })
    }

    fn pixels(&self) -> Vec<u8> {
        let (w, h) = self.raster.dimensions();
        let side = (w.min(h) * 4 / self.zoom).max(1);
        let x = (w - side) * self.x / 10;
        let y = (h - side) * self.y / 10;
        let square = ::image::imageops::crop_imm(&self.raster, x, y, side, side);
        ::image::imageops::resize(&*square, SIDE, SIDE, FilterType::Triangle).into_raw()
    }
}

fn photo(pixels: &[u8]) -> Option<Arc<Image>> {
    let mut png = Vec::new();
    ::image::codecs::png::PngEncoder::new(&mut png)
        .write_image(pixels, SIDE, SIDE, ::image::ExtendedColorType::Rgba8).ok()?;
    Some(Arc::new(Image::from_bytes(ImageFormat::Png, png)))
}

pub(super) struct Picture {
    default: u8,
    mascot: Option<u8>,
    pixels: Option<Vec<u8>>,
    preview: Arc<Image>,
    crop: Option<Crop>,
    picking: bool,
    notice: &'static str,
}

impl Picture {
    pub(super) fn new(record: &SavedLocalProfile, provider: &str) -> Self {
        let name = if record.name().is_empty() { provider } else { record.name() };
        let default = (name.chars().fold(0u32, |sum, ch| sum.wrapping_mul(31).wrapping_add(ch as u32)) % 12) as u8;
        let mascot = record.mascot();
        let pixels = record.photo();
        let preview = pixels.as_deref().and_then(photo).unwrap_or_else(|| preset(mascot.unwrap_or(default)));
        Self { default, mascot, pixels, preview, picking: false, crop: None, notice: "" }
    }

    pub(super) fn pending(&self) -> bool { self.picking || self.crop.is_some() }
    pub(super) fn selection(&self) -> (Option<u8>, Option<Vec<u8>>) { (self.mascot, self.pixels.clone()) }

    fn adjust(&mut self, action: &str) {
        self.notice = "";
        if let Some(crop) = &mut self.crop {
            match action {
                "in" => crop.zoom = (crop.zoom + 1).min(12),
                "out" => crop.zoom = crop.zoom.saturating_sub(1).max(4),
                "left" => crop.x = crop.x.saturating_sub(1),
                "right" => crop.x = (crop.x + 1).min(10),
                "up" => crop.y = crop.y.saturating_sub(1),
                "down" => crop.y = (crop.y + 1).min(10),
                "apply" => {
                    let pixels = crop.pixels();
                    if photo(&pixels).is_none() { self.notice = INVALID; return; }
                    self.pixels = Some(pixels);
                    self.mascot = None;
                    self.crop = None;
                }
                "cancel" => self.crop = None,
                _ => return,
            }
        } else {
            let index = self.mascot.unwrap_or(self.default);
            self.mascot = match action {
                "previous" => Some((index + 11) % 12),
                "next" => Some((index + 1) % 12),
                "reset" => None,
                _ => return,
            };
            self.pixels = None;
        }
        self.refresh();
    }

    fn refresh(&mut self) {
        self.preview = if let Some(crop) = &self.crop {
            photo(&crop.pixels())
        } else {
            self.pixels.as_deref().and_then(photo)
        }.unwrap_or_else(|| preset(self.mascot.unwrap_or(self.default)));
    }

    pub(super) fn controls(&self, id: EntityId, busy: bool, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let picture = img(self.preview.clone());
        let mut panel = div().flex().items_center().flex_wrap().gap_1()
            .child(if self.crop.is_some() { picture.size(px(96.)) } else { picture.size(px(58.)).rounded_full() });
        let buttons: &[(&'static str, &'static str)] = if let Some(crop) = &self.crop {
            panel = panel.child(format!("Crop · {}%", crop.zoom * 25));
            &[("out","Zoom out"), ("in","Zoom in"), ("left","Left"), ("right","Right"),
                ("up","Up"), ("down","Down"), ("apply","Use photo"), ("cancel","Cancel crop")]
        } else {
            let label = if self.pixels.is_some() { "Photo" } else { PRESETS[self.mascot.unwrap_or(self.default) as usize].0 };
            panel = panel.child(label);
            &[("previous","Previous mascot"), ("next","Next mascot"), ("reset","Reset picture"), ("choose","Preview photo")]
        };
        for &(action, label) in buttons {
            panel = panel.child(Button::new(SharedString::from(format!("personal.avatar.{action}")))
                .label(label).on_activate(busy || self.picking, cx.listener(move |this, _, w, cx| {
                    if this.busy() { return; }
                    if action == "choose" {
                        this.choose_avatar(id, w, cx);
                    } else if let Some(form) = this.avatar_form(id) {
                        if !form.avatar.picking {
                            form.avatar.adjust(action);
                            form.saved = false;
                            cx.notify();
                        }
                    }
                })));
        }
        if !self.notice.is_empty() {
            panel = panel.child(self.notice);
        } else if self.crop.is_none() {
            panel = panel.child("Choose Images in the preview dialog.");
        }
        panel
    }
}

impl OrdinaryStartupView {
    fn avatar_form(&mut self, id: EntityId) -> Option<&mut Form> {
        let pane = &mut self.personal_browser;
        if self.closing || self.section != Section::Personal || !pane.same_personal_profile(&self.saved.profile)
            || pane.discard_stale_profile() { return None; }
        pane.local_profile.as_mut()?.form.as_mut().filter(|f| f.name.entity_id() == id)
    }

    fn choose_avatar(&mut self, id: EntityId, w: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = self.avatar_form(id) else { return };
        if form.avatar.pending() { return; }
        let Ok(mut chooser) = Chooser::<PreviewFile>::open(w, cx) else {
            form.avatar.notice = "The preview dialog could not open.";
            cx.notify();
            return;
        };
        form.avatar.picking = true;
        form.avatar.notice = "Preparing photo preview…";
        cx.notify();
        cx.spawn_in(w, async move |view, cx| {
            let mut result = Ok(None);
            loop {
                let step = view.update_in(cx, |this, w, cx| {
                    let current = this.avatar_form(id).is_some_and(|f| f.avatar.picking);
                    chooser.poll(current, w, cx)
                });
                match step {
                    Ok(Choice::Selected(file, grant)) => {
                        result = cx.background_executor().spawn(async move {
                            if !grant.is_current() { return Err(INVALID); }
                            let crop = Crop::read(file).ok_or(INVALID)?;
                            if !grant.is_current() { return Err(INVALID); }
                            Ok(Some(crop))
                        }).await;
                        chooser.finish();
                    }
                    Ok(Choice::Closed) | Err(_) => break,
                    Ok(Choice::Cancelled) if chooser.failed() => result = Err(INVALID),
                    Ok(Choice::Pending | Choice::Cancelled) => {}
                }
                cx.background_executor().timer(Duration::from_millis(30)).await;
            }
            let _ = view.update_in(cx, |this, _, cx| {
                let Some(form) = this.avatar_form(id) else { return };
                form.avatar.picking = false;
                form.avatar.notice = "";
                match result {
                    Ok(Some(crop)) => {
                        form.avatar.crop = Some(crop);
                        form.avatar.refresh();
                    }
                    Ok(None) => {}
                    Err(message) => form.avatar.notice = message,
                }
                cx.notify();
            });
        }).detach();
    }
}

include!("ordinary_personal_mascots.rs");

#[cfg(test)]
mod preserved_selection_tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn taking_a_save_snapshot_preserves_the_photo_draft() {
        let picture = Picture { default: 0, mascot: None, pixels: Some(vec![1, 2, 3, 4]),
            preview: preset(0), crop: None, picking: false, notice: "" };
        let mut sent = picture.selection();
        sent.1.as_mut().unwrap()[0] = 9;
        assert_eq!(picture.selection().1.unwrap(), vec![1, 2, 3, 4]);
    }
}
