//! Local annotation of an immutable viewport. An explicit second capture
//! mode pairs the image with read-only element metadata, never input handles.
use super::*;
use crate::accessibility::DirectControlActivation as _;
use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::component::{button::ButtonVariants as _, Selectable as _};
use serde_json::{Value, json};
use std::{cell::Cell, sync::atomic::{AtomicBool, Ordering}};
use windows::Win32::Foundation::RECT;

include!("ordinary_session_browser_markup.rs");
include!("ordinary_project_snapshot_notes.rs");
include!("ordinary_session_browser_note_elements.rs");

#[derive(Default)]
pub(super) struct Notes {
    ticket: Option<Arc<AtomicBool>>,
    editor: Option<Editor>,
}
impl Notes {
    pub(super) fn editing(&self) -> bool { self.ticket.is_some() }
    pub(super) fn capturing(&self) -> bool { self.editing() && self.editor.is_none() }
    fn owns(&self, ticket: &Arc<AtomicBool>) -> bool {
        self.ticket.as_ref().is_some_and(|t| Arc::ptr_eq(t, ticket))
    }
    fn current(&self, ticket: &Arc<AtomicBool>) -> bool {
        self.owns(ticket) && ticket.load(Ordering::Acquire)
    }
    // Keep only an already-open editor for explicit text recovery. Revoked
    // tickets never authorize insertion or capture against the new page.
    pub(super) fn preserve_after_navigation(&mut self) -> bool {
        if self.editor.is_none() { self.reset(); return false; }
        if let Some(ticket) = &self.ticket { ticket.store(false, Ordering::Release); }
        true
    }
    pub(super) fn reset(&mut self) {
        if let Some(ticket) = self.ticket.take() { ticket.store(false, Ordering::Release); }
        self.editor = None;
    }
}
impl Drop for Notes {
    fn drop(&mut self) { self.reset(); }
}

#[derive(Clone, Copy, PartialEq)]
struct Area { x: f32, y: f32, width: f32, height: f32 }
impl Area {
    const FULL: Self = Self { x: 0., y: 0., width: 1., height: 1. };
    fn between((x, y): (f32, f32), (u, v): (f32, f32)) -> Self {
        let interval = |a: f32, b: f32| {
            let size = (b - a).abs();
            if size < 0.005 { ((a - 0.025).clamp(0., 0.95), 0.05) }
            else { (a.min(b), size) }
        };
        let (x, width) = interval(x, u);
        let (y, height) = interval(y, v);
        Self { x, y, width, height }
    }
    fn describe(&self) -> String {
        format!("Left {:.1}% · Top {:.1}% · Width {:.1}% · Height {:.1}%",
            self.x * 100., self.y * 100., self.width * 100., self.height * 100.)
    }
    fn overlay(&self, selected: bool) -> Div {
        div().absolute()
            .left(relative(self.x)).top(relative(self.y))
            .w(relative(self.width)).h(relative(self.height))
            .border(px(2.)).border_color(rgb(if selected { 0xf97316 } else { 0x2563eb }))
    }
}
#[derive(Clone)]
struct Row {
    area: Area,
    element: Option<usize>,
    note: String,
    styles: Requests,
}
struct Editor {
    owner: Selection,
    web: Option<Entity<gpui_webview::WebView>>,
    viewport: [i32; 4],
    status: Rc<RefCell<security::Status>>,
    epoch: u64,
    url: String,
    page: String,
    jpeg: Arc<Vec<u8>>,
    image: Arc<RenderImage>,
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    anchor: Option<((f32, f32), Area, Option<usize>)>,
    selection: Area,
    elements: Option<ElementList>,
    element: Option<usize>,
    markup: Markup,
    input: Entity<TextareaState>,
    _subscription: Subscription,
    rows: Vec<Row>,
    editing: Option<usize>,
    saving: bool,
}

#[derive(Debug, PartialEq, Eq)]
enum AnnotationError { InvalidInput, EntropyUnavailable, ElementUnavailable }

fn annotation_id(kind: &str, fill: impl FnOnce(&mut [u8; 16]) -> bool) -> Result<String, AnnotationError> {
    let mut bytes = [0_u8; 16];
    if !fill(&mut bytes) { return Err(AnnotationError::EntropyUnavailable); }
    Ok(format!("{kind}-{:032x}", u128::from_be_bytes(bytes)))
}

impl Editor {
    fn valid_input(&self, cx: &App) -> bool {
        let text = self.input.read(cx).value();
        self.markup.requests(cx).is_ok_and(|styles| !text.trim().is_empty() || !styles.is_empty())
            && !text.contains('\0') && text.encode_utf16().take(4001).count() <= 4000
            && (self.rows.len() < 20 || self.editing.is_some())
    }
    fn pending(&self, cx: &App) -> Option<Row> {
        if !self.valid_input(cx) { return None; }
        Some(Row {
            area: self.selection, note: self.input.read(cx).value().trim().to_owned(),
            element: self.element,
            styles: self.markup.requests(cx).ok()?,
        })
    }
    fn place(&mut self, start: bool, p: Point<Pixels>) {
        if self.saving { return; }
        let Some(bounds) = self.bounds.get() else { return };
        let x = f32::from(p.x - bounds.origin.x) / f32::from(bounds.size.width).max(1.);
        let y = f32::from(p.y - bounds.origin.y) / f32::from(bounds.size.height).max(1.);
        let point = (x.clamp(0., 1.), y.clamp(0., 1.));
        if start { self.anchor = Some((point, self.selection, self.element)); }
        if let Some((anchor, initial, _)) = self.anchor {
            let area = match self.markup.tool {
                Tool::Draw => Area::between(anchor, point),
                Tool::Move => initial.adjust(point.0 - anchor.0, point.1 - anchor.1, false),
                Tool::Resize => initial.adjust(point.0 - anchor.0, point.1 - anchor.1, true),
            };
            self.set_area(area);
        }
    }
    fn annotations(&self, cx: &App) -> Result<Vec<Value>, AnnotationError> {
        let pending = self.pending(cx);
        if pending.is_none() && (self.editing.is_some() || self.has_input(cx)) {
            return Err(AnnotationError::InvalidInput);
        }
        let mut notes = Vec::new();
        for (i, row) in self.rows.iter().enumerate().chain(
            pending.iter().filter(|_| self.editing.is_none()).map(|row| (self.rows.len(), row))
        ) {
            let row = if self.editing == Some(i) { pending.as_ref().ok_or(AnnotationError::InvalidInput)? } else { row };
            let Area { x, y, width, height } = row.area;
            let (kind, target) = if let Some(index) = row.element {
                // Keep the original f64 rectangle. The overlay's f32 drawing
                // coordinates must not replace exact element metadata.
                ("element", self.bound(index, row.area).ok_or(AnnotationError::ElementUnavailable)?.value.clone())
            } else {
                ("viewport", json!({
                    "selector": "html > body", "tag": "body",
                    "title": if self.web.is_none() { "Local project HTML snapshot (project.invalid is the project root)" } else { "User-selected viewport region" },
                    "text": format!("Region {} on a {} × {} px viewport. Coordinates are normalized from the top left. No element is attached.",
                                    i + 1, self.viewport[2], self.viewport[3]),
                    "rect": { "x": x, "y": y, "width": width, "height": height }
                }))
            };
            let mut item = json!({
                "id": annotation_id(kind, |bytes| getrandom::fill(bytes).is_ok())?,
                "page": self.page,
                "target": target,
                "note": row.note
            });
            if !row.styles.is_empty() { item["styleChanges"] = json!(row.styles); }
            notes.push(item);
        }
        if notes.is_empty() { Err(AnnotationError::InvalidInput) } else { Ok(notes) }
    }
}

fn page_reference(raw: &str) -> Option<String> {
    let mut page = url::Url::parse(raw).ok()?;
    if !matches!(page.scheme(), "http" | "https") || !page.username().is_empty()
        || page.password().is_some() || page.host_str().is_none() { return None; }
    page.set_query(None);
    page.set_fragment(None);
    let name = page.to_string();
    (name.encode_utf16().count() <= 4000).then_some(name)
}

pub(super) fn geometry(web: &gpui_webview::WebView) -> Option<[i32; 4]> {
    viewport_geometry(web, true)
}

fn viewport_geometry(web: &gpui_webview::WebView, expected_visible: bool) -> Option<[i32; 4]> {
    let mut rect = RECT::default();
    let mut visible = windows::core::BOOL::default();
    let controller = web.raw().controller();
    unsafe {
        controller.IsVisible(&mut visible).ok()?;
        controller.Bounds(&mut rect).ok()?;
    }
    let width = rect.right.checked_sub(rect.left)?;
    let height = rect.bottom.checked_sub(rect.top)?;
    (visible.as_bool() == expected_visible && (1..=8192).contains(&width) && (1..=8192).contains(&height)
        && i64::from(width) * i64::from(height) <= 16_000_000)
        .then_some([rect.left, rect.top, width, height])
}

impl OrdinaryStartupView {
    fn browser_note_current(
        &self, owner: &Selection, status: &Rc<RefCell<security::Status>>,
        epoch: u64, url: &str, cx: &App,
    ) -> bool {
        let b = &self.session_browser;
        if !self.session_browser_current() || b.closing || b.request.is_some() || b.owner.as_ref() != Some(owner)
            || self.selected.as_ref() != Some(owner) || !Rc::ptr_eq(&b.status, status) {
            return false;
        }
        {
            let s = status.borrow();
            if !s.ready() || s.loading || s.failed || s.epoch != epoch || s.url != url { return false; }
        }
        let Some(web) = b.web.as_ref() else { return false };
        let mut source = windows::core::PWSTR::null();
        unsafe {
            web.read(cx).raw().webview().Source(&mut source).is_ok()
                && webview2_com::take_pwstr(source) == url
        }
    }

    pub(in crate::ordinary_startup_view) fn note_voice_target(&self)->Option<(Entity<TextareaState>,u64)> {
        let notes=&self.session_browser.notes;
        let e=notes.editor.as_ref()?;
        (!e.saving && e.anchor.is_none() && notes.current(notes.ticket.as_ref()?)).then(||(e.input.clone(),e.markup.revision))
    }
    fn end_browser_notes(&mut self, message: &str, cx: &mut Context<Self>) {
        let snapshot = self.session_browser.notes.editor.as_ref().is_some_and(|e| e.web.is_none());
        self.session_browser.notes.reset();
        if snapshot {
            self.session_browser = SessionBrowser::default();
            self.status = message.into();
        }
        self.session_browser.status.borrow_mut().notes_live = None;
        self.session_browser.message = message.into();
        // Returning from the editor mounts the measured viewport. It owns the
        // next visibility transition, including any resize while annotating.
        cx.notify();
    }

    pub(super) fn begin_browser_notes(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.capture_browser_notes(false, w, cx);
    }

    pub(super) fn begin_browser_element_notes(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.capture_browser_notes(true, w, cx);
    }

    pub(super) fn cancel_browser_note_capture(&mut self, cx: &mut Context<Self>) {
        if self.session_browser.notes.capturing() {
            self.end_browser_notes("Capture canceled. Nothing was added to the draft.", cx);
        }
    }

    fn capture_browser_notes(&mut self, find: bool, w: &mut Window, cx: &mut Context<Self>) {
        let b = &self.session_browser;
        if !w.is_window_active() || !w.is_visible() || b.notes.editing() || !self.session_browser_current() { return; }
        let (Some(owner), Some(web)) = (b.owner.clone(), b.web.clone()) else { return };
        let status = b.status.clone();
        let (epoch, url) = { let s = status.borrow(); (s.epoch, s.url.clone()) };
        let Some((page, rect)) = page_reference(&url).zip(geometry(web.read(cx)))
            .filter(|_| self.browser_note_current(&owner, &status, epoch, &url, cx))
        else {
            self.session_browser.message = "Wait for the page to load or reduce the browser size before capturing.".into();
            cx.notify();
            return;
        };
        let deadline = Instant::now() + Duration::from_secs(5);
        // WebView2 navigation can race a draft write between UI polls. Give
        // the status callback a weak revocation handle for this exact capture.
        let ticket = Arc::new(AtomicBool::new(true));
        status.borrow_mut().notes_live = Some(Arc::downgrade(&ticket));
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let raw = web.read(cx).raw().webview();
        if crate::retained_site_preview::pixels::capture(&raw, deadline, move |bytes| {
            let _ = tx.try_send(bytes);
        }).is_none() {
            status.borrow_mut().notes_live = None;
            self.session_browser.message = "Windows could not capture the browser viewport.".into();
            cx.notify();
            return;
        }
        self.session_browser.notes.ticket = Some(ticket.clone());
        self.session_browser.message = if find {
            "Finding page elements locally. Keep this page still and the window active…".into()
        } else { "Capturing the visible page…".into() };
        let capture = NoteCapture {
            owner, status, epoch, url, web, rect, ticket: ticket.clone(),
            expires: if find { deadline + Duration::from_secs(27) } else { deadline },
        };
        let active = ticket.clone();
        let job = cx.background_executor().spawn(async move {
            let bytes = rx.recv_timeout(deadline.saturating_duration_since(Instant::now())).ok()??;
            if !active.load(Ordering::Acquire) { return None; }
            decode_note_viewport(bytes, rect)
        });
        cx.spawn_in(w, async move |this, cx| {
            let image = job.await.filter(|_| Instant::now() < deadline);
            let elements = if find {
                if let Some((jpeg, _)) = image.as_ref() {
                    capture.identify(raw, jpeg, this.clone(), cx).await
                } else { None }
            } else { None };
            let _ = this.update_in(cx, |s, w, cx| {
                if !s.session_browser.notes.current(&ticket) { return; }
                let Some((jpeg, image)) = image.filter(|_| capture.valid(s, w, cx) && (!find || elements.is_some())) else {
                    s.end_browser_notes(if find {
                        "The page elements could not be matched to this screenshot. Try again on a still page or use Annotate page."
                    } else { "The page changed or capture timed out. Try again with a smaller viewport." }, cx);
                    return;
                };
                let NoteCapture { owner, status, epoch, url, web, .. } = capture;
                if web.read(cx).set_visible(false).is_err() {
                    s.end_browser_notes("The browser could not switch to annotation mode.", cx);
                    return;
                }
                let (input, subscription) = note_input(w, cx);
                s.session_browser.notes.editor = Some(Editor {
                    owner, status, epoch, url, web: Some(web), viewport: rect, page, jpeg, image, input,
                    elements, element: None,
                    _subscription: subscription, bounds: Rc::new(Cell::new(None)),
                    anchor: None, selection: Area::FULL, markup: Markup::new(w, cx),
                    rows: Vec::new(), editing: None, saving: false,
                });
                s.session_browser.message.clear();
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn edit_browser_note(
        &mut self, ticket: &Arc<AtomicBool>, action: impl FnOnce(&mut Editor, &mut Context<Self>),
        cx: &mut Context<Self>,
    ) {
        let notes = &mut self.session_browser.notes;
        if !notes.owns(ticket) { return; }
        if let Some(editor) = notes.editor.as_mut().filter(|e| !e.saving) {
            action(editor, cx);
            cx.notify();
        }
    }

    fn commit_browser_notes(
        &mut self, ticket: &Arc<AtomicBool>, screenshot: bool, review: bool,
        w: &mut Window, cx: &mut Context<Self>,
    ) {
        if !self.session_browser.notes.owns(ticket) { return; }
        if !self.session_browser.notes.current(ticket) {
            self.session_browser.message = "The page changed. Copy your note text before discarding and capturing it again.".into();
            cx.notify();
            return;
        }
        let Some(editor) = self.session_browser.notes.editor.as_ref().filter(|e| !e.saving) else { return };
        if !w.is_visible() || !w.is_window_active() { return; }
        let current = if let Some(web) = &editor.web {
            self.browser_note_current(&editor.owner, &editor.status, editor.epoch, &editor.url, cx)
                && self.session_browser.web.as_ref() == Some(web)
                && editor.status.borrow().notes_live.as_ref().and_then(|weak| weak.upgrade())
                    .is_some_and(|live| Arc::ptr_eq(&live, ticket))
        } else {
            self.session_browser_current() && self.session_browser.web.is_none()
                && self.session_browser.owner.as_ref() == Some(&editor.owner)
                && Rc::ptr_eq(&self.session_browser.status, &editor.status)
        };
        if !current {
            ticket.store(false, Ordering::Release);
            self.session_browser.message = "The page changed. Copy your note text before discarding and capturing it again.".into();
            cx.notify();
            return;
        }
        if editor.anchor.is_some() || editor.composing(w, cx) {
            return;
        }
        if editor.elements.is_some() && editor.web.as_ref().and_then(|web| viewport_geometry(web.read(cx), false)) != Some(editor.viewport) {
            if let Some(editor) = &mut self.session_browser.notes.editor { editor.clear_elements(); }
            self.session_browser.message = "The browser size changed. Element references were removed. Review the screenshot areas before adding them to your draft.".into();
            cx.notify();
            return;
        }
        let rows = match editor.annotations(cx) {
            Ok(rows) => rows,
            Err(reason) => {
                self.session_browser.message = match reason {
                    AnnotationError::InvalidInput => "Enter a note or requested style. Use up to 4,000 characters per note and 20 notes per draft.",
                    AnnotationError::EntropyUnavailable => "Could not create note identifiers. Your notes are still here; try again.",
                    AnnotationError::ElementUnavailable => "An element reference is no longer available. Review the selected area and try again.",
                }.into();
                cx.notify();
                return;
            }
        };
        if serde_json::to_string(&rows).map_or(true, |encoded| encoded.encode_utf16().take(20_001).count() > 20_000) {
            self.session_browser.message = "The selected notes and style requests exceed 20,000 characters including page references. Shorten the notes or remove a few.".into();
            cx.notify();
            return;
        }
        let image = screenshot.then(|| editor.jpeg.clone());
        let token = ticket.clone();
        if let Some(editor) = &mut self.session_browser.notes.editor { editor.saving = true; }
        self.session_browser.message = "Saving to this chat’s draft…".into();
        self.save_browser_notes_to_draft(rows, image, review, ticket.clone(), w, cx, move |s, ok, unchanged, message, w, cx| {
            if !s.session_browser.notes.owns(&token) { return; }
            if !s.session_browser.notes.current(&token) {
                if let Some(editor) = &mut s.session_browser.notes.editor { editor.saving = false; }
                s.session_browser.message = "The page changed while saving. Check the draft before retrying; copy these notes before discarding.".into();
                cx.notify();
                return;
            }
            if ok {
                s.end_browser_notes(message, cx);
                if review && unchanged && s.selected == s.saved.sidebar.active {
                    if s.session_browser.active() && !s.session_browser.hide_for_chat(cx) { return; }
                    if let Some(handle) = s.composer.focus_input(cx) { handle.focus(w, cx); }
                    if w.is_window_active() && s.cli_target().is_some() && !s.muse_requires_recovery() {
                        s.review_saved_turn(w, cx);
                    }
                }
            } else {
                if let Some(editor) = &mut s.session_browser.notes.editor { editor.saving = false; }
                s.session_browser.message = message.into();
                cx.notify();
            }
        });
    }

    pub(super) fn browser_notes_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let b = &self.session_browser;
        let shell = div().id("ordinary.browser.notes").role(Role::Group)
            .aria_label("Annotate browser viewport").flex().flex_col().gap_2().text_sm()
            .flex_1().min_w_0().min_h_0();
        let (Some(e), Some(token)) = (&b.notes.editor, &b.notes.ticket) else { return shell };
        let size = e.image.size(0);
        let ratio = size.width.0.max(1) as f32 / size.height.0.max(1) as f32;
        let measured = e.bounds.clone();
        let start = token.clone();
        let keys = token.clone();
        let update = token.clone();
        let finish = token.clone();
        let out = token.clone();
        let mut viewport = div().id("ordinary.browser.notes.viewport").relative().w_full()
            .max_w(px((ratio * 480.).min(1100.))).aspect_ratio(ratio).flex_shrink_0().overflow_hidden()
            .track_focus(&crate::accessibility::tab_target(&e.markup.focus, true))
            .role(Role::Group).aria_label("Screenshot. Use arrow keys to move or resize the selected area. Press Enter to write a note.")
            .child(img(e.image.clone()).size_full())
            .child(canvas(move |bounds, _, _| measured.set(Some(bounds)), |_, _, _, _| {})
                .absolute().size_full())
            .on_key_down(cx.listener(move |s, event: &KeyDownEvent, w, cx| {
                s.edit_browser_note(&keys, |e, cx| e.key(event, w, cx), cx);
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(move |s, event: &MouseDownEvent, w, cx| {
                s.edit_browser_note(&start, |e, cx| {
                    e.markup.focus.focus(w, cx);
                    e.place(true, event.position);
                }, cx);
            }))
            .on_mouse_move(cx.listener(move |s, event: &MouseMoveEvent, _, cx| {
                if event.dragging() {
                    s.edit_browser_note(&update, |e, _| e.place(false, event.position), cx);
                }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(move |s, event: &MouseUpEvent, w, cx| {
                s.edit_browser_note(&finish, |e, cx| {
                    if e.anchor.is_some() {
                        e.place(false, event.position);
                        e.anchor = None;
                        e.input.read(cx).focus_handle(cx).focus(w, cx);
                    }
                }, cx);
            }))
            .on_mouse_up_out(MouseButton::Left, cx.listener(move |s, event: &MouseUpEvent, _, cx| {
                if s.session_browser.notes.editor.as_ref().is_some_and(|e| e.anchor.is_some()) {
                    s.edit_browser_note(&out, |e, _| {
                        e.place(false, event.position);
                        e.anchor = None;
                    }, cx);
                }
            }));
        for (index, row) in e.rows.iter().enumerate() {
            if Some(index) != e.editing { viewport = viewport.child(row.area.overlay(false)); }
        }
        if e.anchor.is_some() || e.editing.is_some() || e.has_input(cx) ||
            e.selection.width < 1. || e.selection.height < 1. {
            viewport = viewport.child(e.selection.overlay(true));
        }
        let lock_pins = e.saving || e.anchor.is_some() || e.editing.is_some() || e.has_input(cx);
        let revision = e.markup.revision;
        for (index, row) in e.rows.iter().enumerate() {
            let area = if Some(index) == e.editing { e.selection } else { row.area };
            let pin = token.clone();
            let number = index + 1;
            let owner = cx.weak_entity();
            let mut badge = div().id(("ordinary.browser.notes.pin", index))
                .accessibility_id(format!("ordinary.browser.notes.pin.{index}"))
                .role(Role::Button).aria_label(format!("Edit browser note {number}"))
                .absolute().left(relative(area.x.min(0.92))).top(relative(area.y.min(0.90)))
                .bg(rgb(if Some(index) == e.editing { 0xc2410c } else { 0x1687ee }))
                .rounded_full().border_1().border_color(rgb(0xffffff)).size(px(26.)).flex().items_center().justify_center()
                .text_color(rgb(0xffffff)).px_1().child(number.to_string())
                .on_control_press(lock_pins, move |w, cx| {
                    let _ = owner.update(cx, |s, cx| {
                        s.edit_browser_note(&pin, |editor, cx| {
                            editor.operate(RowAction::Edit(index), revision, w, cx);
                        }, cx);
                    });
                });
            if !lock_pins { badge = badge.cursor_pointer(); }
            viewport = viewport.child(badge);
        }
        let cancel = token.clone();
        let full = token.clone();
        let add = token.clone();
        let selection = e.selection.describe();
        let valid = e.valid_input(cx);
        let blank = !e.has_input(cx);
        let blocked = e.saving || e.anchor.is_some();
        let can_save = valid || (blank && !e.rows.is_empty() && e.editing.is_none());
        let units = e.input.read(cx).value().encode_utf16().count();
        let total = e.rows.len() + usize::from(valid && e.editing.is_none());
        let batch = token.clone();
        let source = if e.web.is_none() {
            e.page.trim_start_matches("https://project.invalid/").to_owned()
        } else { e.page.clone() };
        let header = div().flex().items_center().flex_wrap().gap_2().flex_shrink_0()
            .child(div().flex_1().min_w_0().flex().flex_col()
                .child(format!("{} · {total}/20", if e.web.is_none() { "Project notes" } else { "Page notes" }))
                .child(div().text_xs().text_color(cx.theme().muted_foreground).truncate().child(source)))
            .child(Button::new("ordinary.browser.notes.batch").primary().rounded_full()
                .label("Review with screenshot").icon(ShellIcon::ArrowRight)
                .tooltip("Attach all notes and the full screenshot to this chat for review")
                .on_activate(blocked || !can_save, cx.listener(move |s, _, w, cx| {
                    s.commit_browser_notes(&batch, true, true, w, cx);
                })))
            .child(Button::new("ordinary.browser.notes.cancel").ghost().rounded_full().label("Discard")
                .tooltip(if e.web.is_none() { "Discard notes and return to chat" } else { "Discard notes and return to browser" })
                .on_activate(e.saving, cx.listener(move |s, _, _, cx| {
                    if s.session_browser.notes.owns(&cancel)
                        && s.session_browser.notes.editor.as_ref().is_some_and(|e| !e.saving) {
                        s.end_browser_notes("Browser notes discarded.", cx);
                    }
                })));
        let toolbar = div().flex().flex_wrap().items_center().gap_1().flex_shrink_0()
            .child(self.browser_area_tools(e, token, cx))
            .child(Button::new("ordinary.browser.notes.whole").ghost().compact().rounded_full().label("Whole view")
                .accessibility_label("Select whole viewport")
                .on_activate(blocked, cx.listener(move |s, _, _, cx| {
                    s.edit_browser_note(&full, |e, _| {
                        e.element = None;
                        e.set_area(Area::FULL);
                        e.markup.tool = Tool::Draw;
                    }, cx);
                })))
            .child(div().text_xs().text_color(cx.theme().muted_foreground)
                .child(if e.rows.is_empty() { "Click or drag to mark a change" } else { "Select a pin to edit" }));
        let mut panel = div().id("ordinary.browser.notes.content").flex().flex_col().gap_2()
            .flex_1().min_w_0().min_h_0().overflow_y_scroll()
            .child(toolbar)
            .child(div().flex().justify_center().w_full().flex_shrink_0().bg(cx.theme().muted)
                .rounded(px(12.)).overflow_hidden().child(viewport))
            .child(div().text_xs().text_color(cx.theme().muted_foreground).child(selection));
        if e.elements.is_some() {
            panel = panel.child(self.browser_note_elements(e, token, cx));
        }
        panel = panel.children(self.live_voice_panel(&e.input,cx)).children(self.live_mic(&e.input,e.saving,cx))
            .child(Textarea::new(&e.input).aria_label("Browser note").disabled(e.saving));
        if units >= 3500 {
            panel = panel.child(format!("{units} / 4,000 characters"));
        }
        if units > 4000 {
            panel = panel.child("Shorten the current note to 4,000 characters before attaching it.");
        } else if e.rows.len() == 20 && e.editing.is_none() && !blank {
            panel = panel.child("The draft holds 20 notes. Cancel this note, then edit or remove an existing one.");
        }
        if !token.load(Ordering::Acquire) {
            let copy = token.clone();
            panel = panel.child(Button::new("ordinary.browser.notes.copy-recovery")
                .label("Copy note text")
                .on_activate(e.saving, cx.listener(move |s, _, _, cx| {
                    let notes = &s.session_browser.notes;
                    if !notes.owns(&copy) { return; }
                    let Some(editor) = notes.editor.as_ref().filter(|e| !e.saving) else { return; };
                    let text = recovery_text(editor.rows.iter().map(|row| row.note.as_str()),
                        editor.editing, editor.input.read(cx).value().as_ref());
                    s.session_browser.message = if text.is_empty() {
                        "No note text to copy. Style requests remain visible in the editor."
                    } else if super::super::feedback::copy_report(text, cx) {
                        "Note text copied. Style requests and screenshot areas are not included."
                    } else {
                        "Clipboard unavailable. Your notes are still here."
                    }.into();
                    cx.notify();
                })));
        }
        let mut actions = div().flex().items_center().flex_wrap().gap_1()
            .child(Button::new("ordinary.browser.notes.stage").primary().rounded_full()
                .icon(if e.editing.is_some() { ShellIcon::Check } else { ShellIcon::Plus })
                .label(if e.editing.is_some() { "Update note" } else { "Add comment" })
                .on_activate(blocked || !valid, cx.listener(move |s, _, w, cx| {
                    s.edit_browser_note(&add, |e, cx| {
                        if e.composing(w, cx) { return; }
                        let Some(row) = e.pending(cx) else { return; };
                        e.checkpoint();
                        if let Some(i) = e.editing.take() {
                            if let Some(current) = e.rows.get_mut(i) { *current = row; }
                        } else {
                            e.rows.push(row);
                        }
                        e.reset_note(w, cx);
                    }, cx);
                })));
        if e.editing.is_some() || !blank {
            let stop = token.clone();
            actions = actions.child(Button::new("ordinary.browser.notes.stop_edit").ghost().rounded_full()
                .label("Cancel edit").on_activate(blocked, cx.listener(move |s, _, w, cx| {
                    s.edit_browser_note(&stop, |e, cx| {
                        if !e.composing(w, cx) { e.reset_note(w, cx); }
                    }, cx);
                })));
        }
        for (id, label, screenshot) in [
            ("ordinary.browser.notes.save", "Draft notes only", false),
            ("ordinary.browser.notes.share", "Draft with screenshot", true),
        ] {
            let save = token.clone();
            actions = actions.child(Button::new(id).ghost().rounded_full().label(label)
                .on_activate(blocked || !can_save, cx.listener(move |s, _, w, cx| {
                    s.commit_browser_notes(&save, screenshot, false, w, cx);
                })));
        }
        panel = panel.child(actions).child(self.browser_style_requests(e, token, cx))
            .child(div().text_xs().text_color(cx.theme().muted_foreground).child(if e.elements.is_some() {
            "Includes the page address, areas and chosen element text and selectors. Screenshots show the entire view. Drafts stay unsent."
        } else {
            "Includes the page address and marked areas. Screenshots show the entire view. Drafts stay unsent."
        }));
        if !b.message.is_empty() {
            panel = panel.child(div().id("ordinary.browser.notes.notice").role(Role::Status)
                .aria_label(b.message.clone()).child(b.message.clone()));
        }
        shell.child(header).child(panel.child(self.browser_staged_notes(e, token, cx)))
    }
}

// Recover the current edit in place of its staged row, without duplicating it.
fn recovery_text<'a>(rows: impl Iterator<Item = &'a str>, editing: Option<usize>, current: &str) -> String {
    let mut out = Vec::new();
    for (index, text) in rows.enumerate() {
        let text = if editing == Some(index) { current } else { text };
        if !text.trim().is_empty() { out.push(text.to_owned()); }
    }
    if editing.is_none() && !current.trim().is_empty() { out.push(current.to_owned()); }
    out.join("\n\n")
}

#[cfg(test)]
mod annotation_id_tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn revoked_editor_ticket_cannot_authorize_save_or_new_owner() {
        let old = Arc::new(AtomicBool::new(true));
        let mut notes = Notes { ticket: Some(old.clone()), editor: None };
        assert!(notes.current(&old));
        old.store(false, Ordering::Release);
        assert!(notes.owns(&old));
        assert!(!notes.current(&old));
        // An interrupted capture has no editor to recover and must be reset.
        assert!(!notes.preserve_after_navigation());
        assert!(!notes.editing());
        let fresh = Arc::new(AtomicBool::new(true));
        notes.ticket = Some(fresh.clone());
        assert!(!notes.owns(&old));
        assert!(notes.current(&fresh));
    }
    #[::core::prelude::v1::test]
    fn recovery_text_preserves_pending_and_replaced_notes() {
        assert_eq!(recovery_text(["first", "old"].into_iter(), Some(1), "edited"), "first\n\nedited");
        assert_eq!(recovery_text(["first"].into_iter(), None, "pending"), "first\n\npending");
        assert_eq!(recovery_text(["first"].into_iter(), Some(0), ""), "");
    }
    #[::core::prelude::v1::test]
    fn unavailable_entropy_does_not_create_a_note_id() {
        assert_eq!(annotation_id("viewport", |_| false), Err(AnnotationError::EntropyUnavailable));
        assert_eq!(annotation_id("viewport", |bytes| { bytes[15] = 1; true }).unwrap(),
            "viewport-00000000000000000000000000000001");
    }
}
