use super::*;
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use musebench_core::document_comments::FileComment;
use std::{cell::Cell, rc::Rc};

#[path = "ordinary_file_comment_voice.rs"]
mod voice;
#[path = "ordinary_viewer_comment_history.rs"]
mod history;
#[path = "ordinary_viewer_comment_search.rs"]
mod search;
use history::{Change, History, LIMIT};

pub(super) struct Comments {
    search: Option<search::Search>,
    history: History,
    voice: voice::NoteVoice,
    pub(super) active: bool,
    pub(super) html_image: Option<(Arc<RenderImage>, f32, f32)>,
    pub(super) capturing: bool,
    point: Option<(u32, f64, f64)>,
    editing: Option<usize>,
    note: Entity<TextareaState>,
    quote: Entity<TextareaState>,
    _events: Vec<Subscription>,
    rect: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub(super) rows: Vec<FileComment>,
    pub(super) writing: bool,
}
impl Comments {
    pub(super) fn new(w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> Self {
        let note = cx.new(|cx| {
            TextareaState::new(w, cx)
                .auto_grow(1, 3)
                .placeholder("Write a file comment")
        });
        let quote = cx.new(|cx| {
            TextareaState::new(w, cx)
                .auto_grow(1, 2)
                .placeholder("Optional quote")
        });
        let events = [&note, &quote]
            .into_iter()
            .map(|i| {
                cx.subscribe_in(i, w, |_, _, e, _, cx| {
                    if matches!(e, InputEvent::Change) {
                        cx.notify()
                    }
                })
            })
            .collect();
        Self {
            search: None,
            history: History::default(),
            html_image: None,
            capturing: false,
            voice: Default::default(),
            active: false,
            point: None,
            editing: None,
            note,
            quote,
            _events: events,
            rect: Rc::new(Cell::new(None)),
            rows: Vec::new(),
            writing: false,
        }
    }
    fn make_comment(&self, cx: &App) -> Option<FileComment> {
        let (page, x, y) = self.point?;
        let quote = self.quote.read(cx).value().to_string();
        let c = FileComment {
            page,
            x,
            y,
            note: self.note.read(cx).value().to_string(),
            quote: (!quote.is_empty()).then_some(quote),
        };
        c.validate().then_some(c)
    }
    // Inspect only the focused comment field, leaving unrelated editors in control.
    pub(super) fn focused_composing(&self, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> bool {
        if self.search.as_ref().is_some_and(|search| search.focused_composing(w,cx)) { return true; }
        self.point.is_some() && [&self.note, &self.quote].iter().any(|input| {
            input.read(cx).focus_handle(cx).is_focused(w)
                && input.update(cx, |field,cx| field.marked_text_range(w,cx).is_some())
        })
    }
    pub(super) fn input_focused(&self, w: &Window, cx: &App) -> bool {
        self.search.as_ref().is_some_and(|s| s.focused(w, cx)) || self.point.is_some()
            && [&self.note, &self.quote]
                .iter()
                .any(|field| field.read(cx).focus_handle(cx).is_focused(w))
    }
    pub(super) fn cancel_point(&mut self) {
        if !self.voice.busy() && !self.voice.has_unsaved() {
            self.point = None;
            self.editing = None;
        }
    }
    pub(super) fn stop_speech(&self) -> bool {
        self.voice.stop();
        self.voice.busy()
    }
    pub(super) fn has_unsaved_voice(&self) -> bool { self.voice.has_unsaved() }
    pub(super) fn speech_busy(&self) -> bool {
        self.voice.busy()
    }
    pub(super) fn reset(&mut self) {
        self.search = None;
        self.history.clear();
        self.voice = Default::default();
        self.active = false;
        self.point = None;
        self.editing = None;
        self.html_image = None;
        self.capturing = false;
        self.rows.clear();
        self.rect.set(None);
    }
}

// A stale row index must never operate on a different pin after a reload,
// an attachment, a deletion or a history step.
fn list_ready(v: &Viewer, stamp: u64, revision: u64) -> bool {
    let c = &v.comments;
    v.snapshot.as_ref().is_some_and(|doc| doc.stamp == stamp && doc.comment_source.is_some())
        && v.project.as_ref().is_some_and(|p| p.owner.is_some())
        && c.history.revision == revision
        && !v.pending && !v.saving && !c.capturing && !c.writing
        && !c.voice.busy() && !c.voice.has_unsaved() && c.point.is_none()
}

fn selected_text(v: &Viewer, doc: &Snapshot, cx: &App) -> Option<String> {
    match &doc.content {
        Content::Pdf(_) if v.raster.is_some() => v.pdf_text.selected(),
        Content::Office(_) | Content::Text(_) | Content::Html(_) if v.reading.visible(v, doc) =>
            v.reading.quote(v, cx),
        Content::Text(_) => v.selection.quote(doc.stamp, v.show_source, cx),
        Content::Html(_) if v.show_source => v.selection.quote(doc.stamp, true, cx),
        _ => None,
    }
}
impl OrdinaryStartupView {
    fn attach_selected_excerpt(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(v) = &mut self.document_viewer else { return };
        if v.pending || v.saving || v.comments.capturing || v.comments.writing
            || v.comments.voice.busy() || v.comments.voice.has_unsaved() || v.comments.point.is_some()
        {
            return;
        }
        let Some(doc) = &v.snapshot else { return };
        let Some(folder) = v.project.as_ref().and_then(|browser| browser.owner.clone()) else { return };
        let Some(source) = doc.comment_source.clone() else { return };
        let Some(quote) = selected_text(v, doc, cx).filter(|q| !q.trim().is_empty()) else {
            v.notice = "Select the passage to add to your draft.".into();
            cx.notify();
            return;
        };
        if quote.encode_utf16().take(8001).count() > 8000 {
            v.notice = "Select up to 8,000 characters to add to your draft.".into();
            cx.notify();
            return;
        }
        let Some(page) = u32::try_from(v.page).ok().and_then(|page| page.checked_add(1)) else {
            v.notice = "This page number cannot be attached to a comment.".into();
            cx.notify();
            return;
        };
        let (serial, sha) = (v.serial, doc.sha.clone());
        v.comments.writing = true;
        self.save_reviewed_file_excerpt(serial, sha, folder, source, page, quote, w, cx);
    }
    fn attach_document_comments(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(v) = &mut self.document_viewer else {
            return;
        };
        let Some(doc) = &v.snapshot else {
            return;
        };
        let Some(folder) = v.project.as_ref().and_then(|b| b.owner.clone()) else {
            return;
        };
        let Some(source) = doc.comment_source.clone() else {
            return;
        };
        if v.comments.writing
            || v.comments.voice.busy()
            || v.comments.voice.has_unsaved()
            || v.comments.point.is_some()
            || v.pending
            || v.comments.rows.is_empty()
        {
            return;
        }
        let (serial, sha, rows) = (v.serial, doc.sha.clone(), v.comments.rows.clone());
        v.comments.writing = true;
        self.save_reviewed_file_comments(serial, sha, folder, source, rows, w, cx);
    }
    pub(in super::super) fn file_feedback_finished(
        &mut self,
        serial: u64,
        clear: bool,
        message: &str,
        cx: &mut Context<Self>,
    ) {
        if let Some(v) = self.document_viewer.as_mut().filter(|v| v.serial == serial) {
            v.comments.writing = false;
            if clear {
                v.comments.reset();
            }
            v.notice = message.into();
            cx.notify();
        }
    }

    fn set_file_comment_point(&mut self, x: f64, y: f64, w: &mut Window, cx: &mut Context<Self>) {
        let Some(v) = self.document_viewer.as_mut() else {
            return;
        };
        if !v.comments.active
            || v.comments.writing
            || v.comments.voice.busy()
            || v.comments.voice.has_unsaved()
            || v.comments.point.is_some()
            || v.comments.rows.len() >= LIMIT
            || v.pending
        {
            return;
        }
        let quote = v.snapshot.as_ref().and_then(|doc| selected_text(v, doc, cx)).unwrap_or_default();
        let mut used = 0;
        let quote: String = quote
            .chars()
            .take_while(|c| {
                used += c.len_utf16();
                used <= 2000
            })
            .collect();
        let Some(page) = u32::try_from(v.page).ok().and_then(|page| page.checked_add(1)) else {
            v.notice = "This page number cannot be attached to a comment.".into();
            cx.notify();
            return;
        };
        v.comments.point = Some((page, x, y));
        v.comments.note.update(cx, |i, cx| i.set_value("", w, cx));
        v.comments
            .quote
            .update(cx, |i, cx| i.set_value(quote, w, cx));
        v.comments.note.read(cx).focus_handle(cx).focus(w, cx);
        cx.notify();
    }
    fn toggle_document_comments(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(v) = &mut self.document_viewer else {
            return;
        };
        if v.pending || v.comments.capturing || v.comments.writing || v.comments.voice.busy()
            || v.comments.point.is_some() || v.comments.voice.has_unsaved()
        {
            return;
        }
        v.comments.point = None;
        if v.comments.active {
            v.comments.active = false;
            v.comments.html_image = None;
            v.focus.focus(w, cx);
            cx.notify();
            return;
        }
        let Some(ui) = v.html.as_ref().filter(|_| !v.show_source) else {
            v.comments.active = true;
            v.focus.focus(w, cx);
            cx.notify();
            return;
        };
        let Some((_, web, nav)) = ui.capture_surface(cx) else {
            v.notice = "Wait for the HTML page to finish loading.".into();
            cx.notify();
            return;
        };
        let Some(rect) = ui.document_rect() else {
            return;
        };
        let serial = v.serial;
        let deadline = Instant::now() + Duration::from_secs(4);
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        if crate::retained_site_preview::pixels::capture(&web, deadline, move |bytes| {
            let _ = tx.try_send(bytes);
        })
        .is_none()
        {
            v.notice = "Could not capture the HTML page for commenting.".into();
            cx.notify();
            return;
        }
        v.comments.capturing = true;
        let job = cx.background_executor().spawn(async move {
            let bytes = rx
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .ok()??;
            let reader = image::ImageReader::with_format(
                std::io::Cursor::new(&bytes),
                image::ImageFormat::Jpeg,
            );
            let (width, height) = reader.into_dimensions().ok()?;
            if width == 0
                || height == 0
                || width > 8192
                || height > 8192
                || u64::from(width) * u64::from(height) > 16_777_216
            {
                return None;
            }
            let mut pixels = image::load_from_memory_with_format(&bytes, image::ImageFormat::Jpeg)
                .ok()?
                .to_rgba8();
            for p in pixels.pixels_mut() {
                p.0.swap(0, 2);
            }
            Some(Arc::new(RenderImage::new(vec![image::Frame::new(pixels)])))
        });
        cx.spawn_in(w, async move |this, cx| {
            let image = job.await;
            let _ = this.update_in(cx, |this, w, cx| {
                let Some(v) = this
                    .document_viewer
                    .as_mut()
                    .filter(|v| v.serial == serial && v.comments.capturing)
                else {
                    return;
                };
                v.comments.capturing = false;
                if image.is_none() {
                    v.notice = "The HTML page could not be captured for commenting. Try again.".into();
                    cx.notify();
                    return;
                }
                let ready = v.html.as_mut().filter(|ui| {
                    ui.document_rect() == Some(rect)
                        && ui.capture_surface(cx).is_some_and(|(_, _, n)| n == nav)
                });
                if let (Some(ui), Some(image)) = (ready, image) {
                    if ui.hide_document(cx).is_ok() {
                        v.comments.html_image = Some((image, rect[2], rect[3]));
                        v.comments.active = true;
                        v.notice.clear();
                        v.focus.focus(w, cx);
                        cx.notify();
                        return;
                    }
                }
                v.notice =
                    "The HTML page changed while being captured. Open comments again.".into();
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    pub(super) fn comment_controls(&self, mut controls: Div, cx: &mut Context<Self>) -> Div {
        let v = self.document_viewer.as_ref().unwrap();
        if v.project.as_ref().and_then(|p| p.owner.as_ref()).is_none()
            || v.snapshot
                .as_ref()
                .and_then(|s| s.comment_source.as_ref())
                .is_none()
        {
            return controls;
        }
        let active = v.comments.active;
        if v.snapshot.as_ref().is_some_and(|doc| match &doc.content {
            Content::Text(_) => true,
            Content::Office(_) => v.reading.visible(v, doc),
            Content::Html(_) => v.show_source,
            Content::Pdf(_) => v.pdf_text.enabled,
            _ => false,
        }) {
            controls = controls.child(Button::new("ordinary.document.excerpt")
                .label("Add selected text to draft")
                .on_activate(v.pending || v.saving || v.comments.writing || v.comments.point.is_some()
                    || v.comments.capturing || v.comments.voice.busy() || v.comments.voice.has_unsaved()
                    || self.document_draft_busy() || !self.composer.preview_ready(&self.selected),
                    cx.listener(|this, _, w, cx| this.attach_selected_excerpt(w, cx))));
        }
        controls = controls.child(
            Button::new("ordinary.document.comments.toggle")
                .label(if active {
                    "Finish placing comments"
                } else {
                    "Comment on this file"
                })
                .on_activate(
                    v.pending
                        || v.comments.writing
                        || v.comments.capturing
                        || v.comments.point.is_some()
                        || v.comments.voice.busy(),
                    cx.listener(|this, _, w, cx| this.toggle_document_comments(w, cx)),
                ),
        );
        controls
    }
    pub(super) fn comment_panel(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let v = self.document_viewer.as_ref().unwrap();
        let comments = &v.comments;
        let stamp = v.snapshot.as_ref().map_or(0, |doc| doc.stamp);
        let revision = comments.history.revision;
        let blocked = !list_ready(v, stamp, revision);
        let mut form = div()
            .id("ordinary.document.comments.panel")
            .flex()
            .flex_col()
            .gap_1()
            .max_h(px(245.))
            .overflow_y_scroll();
        if comments.history.available(false) || comments.history.available(true) {
            let mut tools = div().flex().flex_wrap().items_center().gap_2()
                .child(format!("File comments · {} / {LIMIT}", comments.rows.len()));
            for (redo, id, label) in [
                (false, "ordinary.document.comments.undo", "Undo comment change"),
                (true, "ordinary.document.comments.redo", "Redo comment change"),
            ] {
                tools = tools.child(Button::new(id).label(label)
                    .on_activate(blocked || !comments.history.available(redo),
                        cx.listener(move |this, _, _, cx| {
                            let Some(v) = this.document_viewer.as_mut() else { return };
                            if !list_ready(v, stamp, revision) { return; }
                            let c = &mut v.comments;
                            c.history.step(&mut c.rows, redo);
                            cx.notify();
                        })));
            }
            form = form.child(tools);
        }
        if comments.active {
            form = form.child(
                Button::new("ordinary.document.comments.center")
                    .label("Place comment at page center")
                    .on_activate(
                        v.pending
                            || comments.writing
                            || comments.voice.busy()
                            || comments.point.is_some()
                            || comments.rows.len() >= LIMIT,
                        cx.listener(|this, _, w, cx| this.set_file_comment_point(0.5, 0.5, w, cx)),
                    ),
            );
        }
        if let Some((page, x, y)) = comments.point {
            let editing = comments.editing;
            form = form
                .child(format!(
                    "Page {page} · {:.1}% across, {:.1}% down",
                    x * 100.,
                    y * 100.
                ))
                .child(
                    Textarea::new(&comments.note)
                        .aria_label("File comment")
                        .disabled(comments.writing),
                )
                .child(
                    Textarea::new(&comments.quote)
                        .aria_label("Quoted text from file")
                        .disabled(comments.writing),
                )
                .child(self.comment_voice_controls(cx))
                .child(Button::new("ordinary.document.comments.cancel")
                    .label("Cancel file comment")
                    .on_activate(comments.writing || comments.voice.busy() || comments.voice.has_unsaved(),
                        cx.listener(|this, _, w, cx| {
                            if let Some(v) = &mut this.document_viewer {
                                v.comments.cancel_point();
                                v.focus.focus(w, cx);
                                cx.notify();
                            }
                        })))
                .child(
                    Button::new("ordinary.document.comments.add")
                        .label(if comments.editing.is_some() { "Update file comment" } else { "Add file comment" })
                        .on_activate(
                            comments.writing || v.pending || v.saving || comments.capturing
                                || comments.voice.busy()
                                || comments.voice.has_unsaved()
                                || comments.editing.is_none() && comments.rows.len() >= LIMIT
                                || comments.make_comment(cx).is_none(),
                            cx.listener(move |this, _, _, cx| {
                                let Some(v) = &mut this.document_viewer else {
                                    return;
                                };
                                let c = &mut v.comments;
                                if v.snapshot.as_ref().is_none_or(|d| d.stamp != stamp)
                                    || c.history.revision != revision || c.point != Some((page, x, y))
                                    || c.editing != editing || v.pending || v.saving || c.capturing
                                    || c.writing || c.voice.busy() || c.voice.has_unsaved() { return; }
                                let Some(row) = c.make_comment(cx) else { return };
                                let change = match c.editing {
                                    Some(i) => Change::Edit(i, row),
                                    None => Change::Insert(c.rows.len(), row),
                                };
                                if c.history.change(&mut c.rows, change) {
                                    c.cancel_point();
                                    cx.notify();
                                }
                            }),
                        ),
                );
        }
        let visible = if comments.point.is_none() && (!comments.rows.is_empty() || comments.search.is_some()) {
            let (bar, indices) = self.comment_search_controls(v, stamp, revision, cx);
            form = form.child(bar);
            indices
        } else {
            (0..comments.rows.len()).collect()
        };
        for i in visible {
            let row = &comments.rows[i];
            let destination = (row.page as usize).checked_sub(1)
                .filter(|&page| page != v.page && v.snapshot.as_ref().is_some_and(|doc| page < doc.count()));
            let unit = v.snapshot.as_ref().map_or("Page", |doc| doc.unit());
            form = form.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_2()
                    .child(format!(
                        "{} · {unit} {}: {}",
                        i + 1,
                        row.page,
                        row.note.trim()
                    ))
                    .children(row.quote.as_ref().filter(|_| comments.search.is_some())
                        .map(|text| div().text_sm().child(format!("Quote · {text}"))))
                    .children(destination.map(|target| {
                        Button::new(("ordinary.document.comments.jump", i))
                            .label(format!("Go to {} {}", unit.to_ascii_lowercase(), target + 1))
                            .on_activate(blocked, cx.listener(move |this, _, _, cx| {
                                let Some(v) = this.document_viewer.as_ref() else { return };
                                if !list_ready(v, stamp, revision) || v.comments.rows.get(i)
                                    .is_none_or(|r| r.page as usize != target + 1) { return; }
                                let zoom = v.zoom;
                                this.show_document_page(target, zoom, cx);
                            }))
                    }))
                    .child(Button::new(("ordinary.document.comments.edit", i))
                        .label(format!("Edit file comment {}", i + 1))
                        .on_activate(blocked,
                            cx.listener(move |this, _, w, cx| {
                                let Some(v) = &mut this.document_viewer else { return };
                                if !list_ready(v, stamp, revision) { return; }
                                let c = &mut v.comments;
                                let Some(row) = c.rows.get(i).cloned() else { return };
                                c.point = Some((row.page, row.x, row.y));
                                c.editing = Some(i);
                                c.note.update(cx, |field, cx| field.set_value(row.note, w, cx));
                                c.quote.update(cx, |field, cx| field.set_value(row.quote.unwrap_or_default(), w, cx));
                                c.note.read(cx).focus_handle(cx).focus(w, cx);
                                cx.notify();
                            })))
                    .child(
                        Button::new(("ordinary.document.comments.delete", i))
                            .label(format!("Delete file comment {}", i + 1))
                            .on_activate(
                                blocked,
                                cx.listener(move |this, _, _, cx| {
                                    if let Some(v) = &mut this.document_viewer {
                                        if list_ready(v, stamp, revision) {
                                            let c = &mut v.comments;
                                            c.history.change(&mut c.rows, Change::Delete(i));
                                            cx.notify();
                                        }
                                    }
                                }),
                            ),
                    ),
            );
        }
        if !comments.rows.is_empty() {
            let label = format!(
                "Attach {}{} {}",
                if comments.search.is_some() { "all " } else { "" },
                comments.rows.len(),
                if comments.rows.len() == 1 {
                    "comment"
                } else {
                    "comments"
                }
            );
            form = form.child(
                Button::new("ordinary.document.comments.attach")
                    .label(label)
                    .on_activate(
                        blocked || self.document_draft_busy() || !self.composer.preview_ready(&self.selected),
                        cx.listener(move |this, _, w, cx| {
                            if this.document_viewer.as_ref().is_some_and(|v| list_ready(v, stamp, revision))
                                && !this.document_draft_busy() && this.composer.preview_ready(&this.selected)
                            {
                                this.attach_document_comments(w, cx);
                            }
                        }),
                    ),
            );
        }
        form
    }
    pub(super) fn comment_layer(
        &self,
        body: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let v = self.document_viewer.as_ref().unwrap();
        if !v.comments.active && v.comments.rows.is_empty() {
            return body;
        }
        let stamp = v.comments.rect.clone();
        let point = stamp.clone();
        let measure = canvas(move |bounds, _, _| stamp.set(Some(bounds)), |_, _, _, _| {})
            .absolute()
            .size_full();
        let mut layer = div()
            .id("ordinary.document.comments.layer")
            .absolute()
            .top_0()
            .left_0()
            .size_full();
        let selected = v.comments.search.as_ref()
            .and_then(|s| s.current(v.comments.history.revision));
        if let Some(search) = &v.comments.search {
            search.reveal_pdf(v);
        }
        if v.comments.active {
            layer = layer
                .cursor(CursorStyle::Crosshair)
                .child(measure)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, event: &MouseDownEvent, w, cx| {
                        let Some(b) = point.get() else {
                            return;
                        };
                        let width = f32::from(b.size.width);
                        let height = f32::from(b.size.height);
                        if width <= 0. || height <= 0. {
                            return;
                        }
                        let x = f32::from(event.position.x - b.origin.x) / width;
                        let y = f32::from(event.position.y - b.origin.y) / height;
                        if (0.0..=1.).contains(&x) && (0.0..=1.).contains(&y) {
                            this.set_file_comment_point(x.into(), y.into(), w, cx);
                            cx.stop_propagation();
                        }
                    }),
                );
        }
        for (i, c) in v
            .comments
            .rows
            .iter()
            .enumerate()
            .filter(|(_, r)| r.page as usize == v.page + 1)
        {
            layer = layer.child(
                div()
                    .absolute()
                    .left(relative(c.x as f32))
                    .top(relative(c.y as f32))
                    .px_1()
                    .rounded_full()
                    .bg(rgb(if selected == Some(i) { 0x984300 } else { 0x176fbb }))
                    .text_color(rgb(0xffffff))
                    .child((i + 1).to_string()),
            );
        }
        body.relative().child(layer)
    }
}
