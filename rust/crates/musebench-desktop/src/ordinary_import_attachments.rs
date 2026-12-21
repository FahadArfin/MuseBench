//! The import preview and the saved copy share a read-only viewer. Bytes always
//! come from a verified message. Neither names nor content become OS targets.
use super::*;
use musebench_core::conversation_import::{ArchiveDetails, ArchiveSource, Attachment};
use std::sync::OnceLock;

const TEXT_PAGE: usize = 4096;
const HEX_PAGE: usize = 256;

type Picture = (Arc<RenderImage>, u32, u32);

enum Content {
    Image(Arc<OnceLock<Option<Picture>>>, bool),
    Text(usize),
    Hex(usize, BytePreview),
}

#[derive(Clone, Copy)]
enum BytePreview { Image, Text, None }

#[derive(Default)]
pub(in crate::ordinary_startup_view) struct Viewer {
    opened: Option<(usize, Content)>,
}

#[derive(Clone, Copy)]
pub(in crate::ordinary_startup_view) enum Action {
    Open(usize),
    Enlarge(usize, bool),
    Hex(usize, usize),
    Text(usize, usize),
    Close,
}

fn raster(bytes: &[u8]) -> Option<&'static str> {
    match image::guess_format(bytes).ok()? {
        image::ImageFormat::Jpeg => Some("image/jpeg"),
        image::ImageFormat::Png => Some("image/png"),
        image::ImageFormat::WebP => Some("image/webp"),
        _ => None,
    }
}

fn preview(file: Attachment, mime: &str) -> Option<Picture> {
    let photo = musebench_platform::image_media::decode_raster(file.bytes(), mime)?;
    let (width, height) = (photo.width(), photo.height());
    let mut pixels = if width.max(height) > 960 {
        photo.thumbnail(960, 960).into_rgba8()
    } else {
        photo.into_rgba8()
    };
    for pixel in pixels.pixels_mut() { pixel.0.swap(0, 2); }
    Some((Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])), width, height))
}

fn text(bytes: &[u8]) -> Option<&str> {
    let value = std::str::from_utf8(bytes).ok()?;
    (!value.chars().any(|ch| ch.is_control() && !matches!(ch, '\t' | '\r' | '\n'))).then_some(value)
}

fn page_start(value: &str, n: usize) -> usize {
    let mut start = (n * TEXT_PAGE).min(value.len());
    while !value.is_char_boundary(start) { start -= 1; }
    if start > 0 && value.as_bytes().get(start) == Some(&b'\n') && value.as_bytes()[start - 1] == b'\r' {
        start -= 1;
    }
    start
}

fn hexadecimal(bytes: &[u8], part: usize) -> String {
    use std::fmt::Write as _;
    let offset = part * HEX_PAGE;
    let page = &bytes[offset..(offset + HEX_PAGE).min(bytes.len())];
    let mut rows = String::new();
    for (i, chunk) in page.chunks(16).enumerate() {
        let _ = write!(rows, "{:06x}   ", offset + i * 16);
        for b in chunk { let _ = write!(rows, "{b:02x} "); }
        for _ in chunk.len()..16 { rows.push_str("   "); }
        rows.push_str(" |");
        for &b in chunk { rows.push(if b.is_ascii_graphic() || b == b' ' { b as char } else { '.' }); }
        rows.push('|');
        rows.push('\n');
    }
    rows
}

pub(in crate::ordinary_startup_view) fn summary(source: &ArchiveSource) -> String {
    let mut value = format!(
        "Original chat · {} messages · {} shortened captures · {} file references · {} notes · {} system messages excluded · {} unavailable references · {} items withheld for privacy",
        source.message_count, source.truncated_captures, source.attachment_count,
        source.annotation_count, source.excluded_system_messages,
        source.unavailable_references, source.withheld_for_privacy,
    );
    if source.parts > 1 {
        value = format!("Import part {} of {} · {value}", source.part, source.parts);
    }
    value
}

fn note(text: &str) -> String {
    text.chars().map(|c| match c {
        '\t' | '\r' | '\n' => c,
        '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' |
        '\u{2060}'..='\u{206f}' | '\u{feff}' => '\u{fffd}',
        ch if ch.is_control() => '\u{fffd}',
        _ => c,
    }).collect()
}

pub(in crate::ordinary_startup_view) fn archive(
    source: &ArchiveSource, details: &ArchiveDetails,
) -> Div {
    let mut origin = format!("{} · request origin {} · original message {}",
        source.coverage, source.request_origin, details.ordinal);
    if let Some(at) = &source.created_at { origin.push_str(&format!(" · created {at}")); }
    if let Some(at) = &source.updated_at { origin.push_str(&format!(" · updated {at}")); }
    if details.initial_request { origin.push_str(" · initial request"); }
    if details.content_withheld { origin.push_str(" · content withheld for privacy"); }
    if let Some(outcome) = &details.outcome { origin.push_str(&format!(" · {outcome}")); }
    let mut panel = div().flex().flex_col().gap_1().flex_shrink_0()
        .child(summary(source)).child(div().text_sm().child(origin));
    for (i, text) in details.notes.iter().enumerate() {
        panel = panel.child(format!("Page note {} · {}", i + 1, note(text)));
    }
    for (i, reference) in details.references.iter().enumerate() {
        let target = match (reference.file, reference.size) {
            (Some(index), _) => format!("attachment {}", index + 1),
            (_, None) => "unavailable in original export".to_owned(),
            (_, Some(bytes)) => format!("{bytes} bytes omitted · missing, unverified or over the import limit"),
        };
        panel = panel.child(format!("Reference {} · {} · {} · {target}",
            i + 1, reference.name, reference.mime.as_deref().unwrap_or("file")));
        if reference.file.is_none() {
            panel = panel.child(div().text_sm().child(format!("Reported SHA-256  {}", reference.sha256)));
        }
        for (j, comment) in reference.comments.iter().enumerate() {
            panel = panel.child(format!("Image comment {} at {:.1}%, {:.1}% · {}",
                j + 1, comment.x * 100., comment.y * 100., note(&comment.text)));
        }
    }
    panel
}

impl Viewer {
    pub(in crate::ordinary_startup_view) fn apply(
        &mut self, files: &[Attachment], action: Action, cx: &mut Context<OrdinaryStartupView>,
    ) {
        match action {
            Action::Close => self.opened = None,
            Action::Enlarge(index, enlarged) => {
                let Some((i, Content::Image(slot, large))) = self.opened.as_mut() else { return; };
                if *i != index || !matches!(slot.get(), Some(Some(_))) { return; }
                *large = enlarged;
            }
            Action::Open(index) => {
                let Some(file) = files.get(index) else { return; };
                let content = if let Some(mime) = raster(file.bytes()) {
                    let slot = Arc::new(OnceLock::new());
                    // A closed or changed selection drops the only strong
                    // reference to this slot. Never publish to the next row.
                    let target = Arc::downgrade(&slot);
                    let file = file.clone();
                    let task = cx.background_executor().spawn(async move {
                        if target.strong_count() == 0 { return; }
                        let picture = preview(file, mime);
                        if let Some(slot) = target.upgrade() { let _ = slot.set(picture); }
                    });
                    cx.spawn(async move |this, cx| {
                        task.await;
                        let _ = this.update(cx, |_, cx| cx.notify());
                    }).detach();
                    Content::Image(slot, false)
                } else if text(file.bytes()).is_some() {
                    Content::Text(0)
                } else {
                    Content::Hex(0, BytePreview::None)
                };
                self.opened = Some((index, content));
            }
            Action::Hex(index, part) => {
                if !files.get(index).is_some_and(|f| part < f.bytes().len().div_ceil(HEX_PAGE)) { return; }
                let Some((_, current)) = self.opened.as_ref().filter(|(i, _)| *i == index) else { return; };
                let preview = match current {
                    Content::Image(..) => BytePreview::Image,
                    Content::Text(_) => BytePreview::Text,
                    Content::Hex(_, preview) => *preview,
                };
                self.opened = Some((index, Content::Hex(part, preview)));
            }
            Action::Text(index, part) => {
                if !files.get(index).is_some_and(|f| part < f.bytes().len().div_ceil(TEXT_PAGE)
                    && text(f.bytes()).is_some()) { return; }
                self.opened = Some((index, Content::Text(part)));
            }
        }
        cx.notify();
    }

    pub(in crate::ordinary_startup_view) fn render(
        &self, files: &[Attachment], disabled: bool, cx: &mut Context<OrdinaryStartupView>,
        apply: impl Fn(&mut OrdinaryStartupView, Action, &mut Context<OrdinaryStartupView>) + Copy + 'static,
    ) -> Div {
        let mut panel = div().flex().flex_col().gap_2().flex_shrink_0();
        // Keep the selected file in reach when arriving from another message.
        let first = self.opened.as_ref().map(|(i, _)| *i).filter(|&i| i < files.len());
        for i in first.into_iter().chain((0..files.len()).filter(|&i| Some(i) != first)) {
            let file = &files[i];
            let current = self.opened.as_ref().filter(|(index, _)| *index == i);
            let button = |id: &str, label: &'static str, blocked: bool, action: Action| {
                Button::new(SharedString::from(format!("ordinary.import.file.{i}.{id}")))
                    .label(label).on_activate(disabled || blocked, cx.listener(move |view, _, _, cx| {
                        apply(view, action, cx);
                    }))
            };
            let name = format!("Attachment {} · {} · {} bytes", i + 1, file.name(), file.bytes().len());
            let hash = format!("SHA-256  {}", file.sha256());
            panel = panel.child(div().id(SharedString::from(format!("ordinary.import.file.{i}")))
                .role(Role::Label).aria_value(name.clone()).child(name))
                .child(div().text_sm().child(hash));
            if file.bytes().is_empty() {
                panel = panel.child("Empty file");
                if current.is_some() {
                    panel = panel.child(button("hide", "Close attachment", false, Action::Close));
                }
                continue;
            }
            let Some((_, content)) = current else {
                panel = panel.child(button("show", "View attachment", false, Action::Open(i)));
                continue;
            };
            let mut controls = div().flex().flex_wrap().gap_1()
                .child(button("hide", "Close attachment", false, Action::Close));
            let bytes = file.bytes();
            let (part, pages, body, hex, start, end) = match content {
                Content::Image(slot, large) => {
                    controls = controls.child(button("bytes", "View bytes", false, Action::Hex(i, 0)));
                    if matches!(slot.get(), Some(Some(_))) {
                        controls = controls.child(button("enlarge",
                            if *large { "Fit preview" } else { "Enlarge image" }, false,
                            Action::Enlarge(i, !*large)));
                    }
                    panel = panel.child(controls);
                    panel = match slot.get() {
                        Some(Some((picture, width, height))) => {
                            let panel = panel.child(format!("{width} × {height} pixels · still preview"));
                            let image = img(picture.clone()).object_fit(ObjectFit::Contain);
                            if *large {
                                let scale = 960. / (*width).max(*height).max(1) as f32;
                                panel.child(div().id(SharedString::from(format!("ordinary.import.zoom.{i}")))
                                    .w_full().overflow_x_scroll()
                                    .child(image.w(px(*width as f32 * scale)).h(px(*height as f32 * scale))))
                            } else {
                                panel.child(image.w_full().h(px(300.)))
                            }
                        }
                        Some(None) => panel.child("A safe image preview is unavailable. The original bytes are preserved."),
                        None => panel.child("Loading image…"),
                    };
                    continue;
                }
                Content::Text(n) => {
                    let Some(value) = std::str::from_utf8(bytes).ok() else { continue; };
                    let (start, end) = (page_start(value, *n), page_start(value, n + 1));
                    // Open the hex page containing this part's nominal boundary.
                    // Both directions then land on the same text part even if
                    // the first scalar straddles the boundary.
                    controls = controls.child(button("bytes", "View bytes", false,
                        Action::Hex(i, n * TEXT_PAGE / HEX_PAGE)));
                    (*n, bytes.len().div_ceil(TEXT_PAGE), note(&value[start..end]), false, start, end)
                }
                Content::Hex(n, preview) => {
                    let start = n * HEX_PAGE;
                    controls = match preview {
                        BytePreview::Image => controls.child(button("image", "View image", false, Action::Open(i))),
                        BytePreview::Text => controls.child(button("text", "View text", false, Action::Text(i, start / TEXT_PAGE))),
                        BytePreview::None => controls,
                    };
                    (*n, bytes.len().div_ceil(HEX_PAGE), hexadecimal(bytes, *n), true,
                        start, (start + HEX_PAGE).min(bytes.len()))
                }
            };
            let page = |n| if hex { Action::Hex(i, n) } else { Action::Text(i, n) };
            if pages > 2 {
                controls = controls.child(button("first", "First part", part == 0, page(0)));
            }
            if pages > 1 {
                controls = controls
                    .child(button("prev", "Previous part", part == 0, page(part.saturating_sub(1))))
                    .child(button("next", "Next part", part + 1 >= pages, page(part + 1)));
            }
            if pages > 2 {
                controls = controls.child(button("last", "Last part", part + 1 == pages, page(pages - 1)));
            }
            for (step, back_id, forward_id, back, forward) in [
                (10, "back10", "forward10", "Back 10 parts", "Forward 10 parts"),
                (100, "back100", "forward100", "Back 100 parts", "Forward 100 parts"),
            ] {
                if pages > 2 * step {
                    controls = controls
                        .child(button(back_id, back, part < step, page(part.saturating_sub(step))))
                        .child(button(forward_id, forward, part + step >= pages, page(part + step)));
                }
            }
            let mut contents = div().id(SharedString::from(format!("ordinary.import.page.{i}.{hex}.{part}")))
                .max_h(px(400.)).overflow_y_scroll()
                .child(div().id(SharedString::from(format!("ordinary.import.contents.{i}")))
                    .role(Role::Label).aria_value(body.clone()).child(body));
            if hex {
                contents = contents.font_family("Consolas").text_sm().overflow_x_scroll().whitespace_nowrap();
            }
            panel = panel.child(controls)
                .child(format!("{} · part {} of {pages} · bytes {}–{end} of {}",
                    if hex { "Hexadecimal" } else { "Plain text" }, part + 1, start + 1, bytes.len()))
                .child(contents);
        }
        panel
    }
}
