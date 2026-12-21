//! Saved slide rehearsal and an independently closable, notes-free audience window.
use super::*;
use gpui_kit::component::FocusTrapElement;
use musebench_core::work::slide_presenter::{Deck, Navigation, Viewport};
use musebench_platform::ordinary_profile::WorkSaveError;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Bound background owner waits so closing a presenter releases queued work.
fn presenter_owner_lock<'a, T>(
    owner: &'a std::sync::Mutex<T>,
    live: impl Fn() -> bool,
    deadline: Instant,
) -> Result<std::sync::MutexGuard<'a, T>, WorkSaveError> {
    loop {
        if !live() || Instant::now() >= deadline {
            return Err(WorkSaveError::Rejected);
        }
        match owner.try_lock() {
            Ok(guard) => return Ok(guard),
            Err(std::sync::TryLockError::Poisoned(_)) => return Err(WorkSaveError::Unknown),
            Err(std::sync::TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(10)),
        }
    }
}

#[cfg(test)]
mod presenter_owner_lock_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn presenter_owner_lock_rejects_cancelled_and_expired_waits() {
        let owner = std::sync::Mutex::new(());
        let deadline = Instant::now() + Duration::from_secs(1);
        assert!(presenter_owner_lock(&owner, || true, deadline).is_ok());
        let _held = owner.lock().unwrap();
        assert!(matches!(presenter_owner_lock(&owner, || false, deadline), Err(WorkSaveError::Rejected)));
        assert!(matches!(presenter_owner_lock(&owner, || true, Instant::now()), Err(WorkSaveError::Rejected)));
    }
}

type Picture = Entity<Arc<RenderImage>>;

const GROUP: usize = 8;

pub(super) struct SlidePreviews {
    item: String,
    revision: u64,
    group: usize,
    live: Arc<AtomicBool>,
    pictures: Vec<(usize, Picture)>,
    finished: bool,
    failed: bool,
}
impl Drop for SlidePreviews {
    fn drop(&mut self) {
        self.live.store(false, Ordering::Release);
    }
}


#[derive(Clone)]
struct AudienceSlide {
    position: String,
    picture: Picture,
}

struct Audience {
    slide: Option<AudienceSlide>,
    focus: FocusHandle,
    keys: async_channel::Sender<Navigation>,
    queue_full: bool,
}

impl Render for Audience {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut body = div()
            .id("work.audience")
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .bg(rgb(0x101216))
            .track_focus(&self.focus)
            .role(Role::Group)
            .aria_label("Slide presentation")
            .on_key_down(cx.listener(|view, e: &KeyDownEvent, w, cx| {
                let k = &e.keystroke;
                if k.modifiers.alt || k.modifiers.control || k.modifiers.platform {
                    return;
                }
                if k.key == "escape" {
                    w.remove_window();
                    cx.stop_propagation();
                    return;
                }
                if let Some(action) = navigation(&k.key) {
                    view.queue_full = view.keys.try_send(action).is_err();
                    cx.notify();
                    cx.stop_propagation();
                }
            }));
        if self.queue_full {
            body = body.child(div().text_color(rgb(0xffffff)).child("Navigation is busy. Please press the key again."));
        }
        if let Some(frame) = &self.slide {
            body = body.child(
                div()
                    .id("work.audience.current")
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .role(Role::Group)
                    .aria_label(frame.position.clone())
                    .child(
                        img(frame.picture.read(cx).clone())
                            .w_full()
                            .flex_1()
                            .min_h_0()
                            .object_fit(ObjectFit::Contain),
                    ),
            );
        }
        body
    }
}

fn navigation(key: &str) -> Option<Navigation> {
    Some(match key {
        "right" | "pagedown" | "space" => Navigation::Next,
        "left" | "pageup" => Navigation::Previous,
        "home" => Navigation::First,
        "end" => Navigation::Last,
        _ => return None,
    })
}

struct Presented {
    id: String,
    picture: Picture,
    notes: String,
}

struct ProjectedFrame {
    slide: String,
    width: u32,
    height: u32,
    observed: Instant,
    started: bool,
    token: Arc<AtomicBool>,
    picture: Option<Picture>,
}
impl Drop for ProjectedFrame {
    fn drop(&mut self) {
        self.token.store(false, Ordering::Release);
    }
}
pub(super) struct Presenter {
    active: Arc<AtomicBool>,
    request: Arc<AtomicBool>,
    item: String,
    revision: u64,
    deck: Option<Deck>,
    current: Option<Presented>,
    next: Option<Presented>,
    focus: FocusHandle,
    restore: Option<FocusHandle>,
    started: Instant,
    shown_seconds: u64,
    private: bool,
    rehearsal: bool,
    fullscreen_owned: bool,
    message: Option<String>,
    audience: Option<WindowHandle<Audience>>,
    projected: Option<ProjectedFrame>,
    keys: async_channel::Receiver<Navigation>,
    send_keys: async_channel::Sender<Navigation>,
}

impl Drop for Presenter {
    fn drop(&mut self) {
        self.request.store(false, Ordering::Release);
        self.active.store(false, Ordering::Release);
    }
}

fn presentation_label(id: &'static str, text: String) -> impl IntoElement {
    div()
        .id(id)
        .role(Role::Group)
        .aria_label(text.clone())
        .child(text)
}

impl Presenter {
    fn close_audience(&mut self, cx: &mut App) {
        self.projected = None;
        if let Some(handle) = self.audience.take() {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        }
    }

    fn open_audience(&mut self, display: DisplayId, cx: &mut App) -> Result<(), String> {
        let monitor = cx
            .displays()
            .into_iter()
            .find(|d| d.id() == display)
            .ok_or("The selected display is unavailable.")?;
        self.close_audience(cx);
        let slide = self.audience_slide();
        let keys = self.send_keys.clone();
        let active = self.active.clone();
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Fullscreen(monitor.bounds())),
            display_id: Some(display),
            titlebar: Some(TitlebarOptions {
                title: Some("MuseBench presentation".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let handle = cx
            .open_window(options, move |w, cx| {
                cx.new(|cx| {
                    let focus = cx.focus_handle();
                    focus.focus(w, cx);
                    cx.spawn_in(w, async move |view, cx| {
                        loop {
                            cx.background_executor()
                                .timer(Duration::from_millis(160))
                                .await;
                            if !active.load(Ordering::Acquire) {
                                let _ = view.update_in(cx, |_, w, _| w.remove_window());
                                break;
                            }
                            if view.update(cx, |_, _| ()).is_err() {
                                break;
                            }
                        }
                    })
                    .detach();
                    Audience { slide, keys, focus, queue_full: false }
                })
            })
            .map_err(|_| "The presentation window could not open.".to_string())?;
        self.audience = Some(handle);
        Ok(())
    }

    fn audience_slide(&self) -> Option<AudienceSlide> {
        let deck = self.deck.as_ref()?;
        let id = &deck.current().id;
        let position = self.position();
        if let Some(projected) = self.projected.as_ref().filter(|p| p.slide == *id) {
            if let Some(picture) = &projected.picture {
                if let Ok(viewport) = Viewport::new(projected.width, projected.height) {
                    if let Ok((width, height)) = viewport.fit(deck.width(), deck.height()) {
                        return Some(AudienceSlide {
                            picture: picture.clone(),
                            position: format!("{position} · {width} × {height} pixels"),
                        });
                    }
                }
            }
        }
        let current = self.current.as_ref().filter(|p| p.id == *id)?;
        Some(AudienceSlide {
            picture: current.picture.clone(),
            position,
        })
    }

    fn update_audience(&mut self, cx: &mut App) {
        if let Some(handle) = self.audience {
            let frame = self.audience_slide();
            if handle
                .update(cx, move |audience, _, cx| {
                    audience.slide = frame;
                    cx.notify();
                })
                .is_err()
            {
                self.audience = None;
            }
        }
    }
}
impl Presenter {
    fn position(&self) -> String {
        self.deck.as_ref().map_or_else(
            || "Loading presentation".into(),
            |d| format!("Slide {} of {}", d.position() + 1, d.count()),
        )
    }
}

impl WorkBrowse {
    fn load_slide_previews(
        &mut self, item: String, revision: u64, group: usize,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        if self.busy || self.fenced || self.has_unsaved() { return; }
        let Some((_, _, doc)) = self.selected.as_ref()
            .filter(|(id, rev, _)| *id == item && *rev == revision) else { return };
        let Some(slide) = &doc.controls.slide else { return };
        if group >= slide.order.len().div_ceil(GROUP) { return; }
        let first = group * GROUP;
        let end = (first + GROUP).min(slide.order.len());
        let live = Arc::new(AtomicBool::new(true));
        self.slide_previews = Some(SlidePreviews {
            item: item.clone(), revision, group, live: live.clone(), pictures: Vec::new(), finished: false, failed: false,
        });
        let owner = self.owner.clone();
        let token = live.clone();
        let renderer = cx.svg_renderer();
        let pending = surface_preview::VisualJob::from_counter(self.visual_jobs.clone());
        // Present the first available preview without waiting for the rest of
        // the group. A slow or cancelled consumer cannot accumulate full frames.
        let (send, receive) = async_channel::bounded(1);
        let task = cx.background_executor().spawn(async move {
            let _pending = pending;
            let current = || live.load(Ordering::Acquire);
            let viewport = Viewport::new(256, 144).map_err(|_| WorkSaveError::Rejected)?;
            let deck = presenter_owner_lock(&owner, current, Instant::now() + Duration::from_secs(5))?
                .as_ref().ok_or(WorkSaveError::Rejected)?
                .presenter_deck(&item, revision, first, current)?;
            for position in first..end {
                if !current() { return Err(WorkSaveError::Rejected); }
                if deck.slide(position).is_none() { continue; }
                let frame = presenter_owner_lock(&owner, current, Instant::now() + Duration::from_secs(5))?
                    .as_ref().ok_or(WorkSaveError::Rejected)?
                    .presenter_audience_frame(&deck, position, viewport, current, |saved, id, size| {
                        crate::work_document_export::presenter_audience_png(saved, id, size, &current)
                            .map_err(|_| WorkSaveError::Compatibility)
                    });
                let frame = match frame {
                    Ok(frame) => frame,
                    Err(WorkSaveError::Compatibility) => continue,
                    Err(error) => return Err(error),
                };
                if !current() { return Err(WorkSaveError::Rejected); }
                if let Ok(image) = Image::from_bytes(ImageFormat::Png, frame.png)
                    .to_image_data(renderer.clone()) {
                    send.send((position, image)).await.map_err(|_| WorkSaveError::Rejected)?;
                }
            }
            Ok(())
        });
        cx.spawn(async move |view, cx| {
            while let Ok((position, image)) = receive.recv().await {
                let accepted = view.update(cx, |v, cx| {
                    let work = &mut v.work;
                    let Some(state) = work.slide_previews.as_mut()
                        .filter(|p| Arc::ptr_eq(&p.live, &token)) else { return false };
                    if !work.selected.as_ref().is_some_and(|(id, rev, _)| id == &state.item && *rev == state.revision) {
                        work.slide_previews = None;
                        return false;
                    }
                    let picture = cx.new(|cx: &mut Context<Arc<RenderImage>>| {
                        cx.on_release(|image, cx| cx.drop_image(image.clone(), None)).detach();
                        image
                    });
                    state.pictures.push((position, picture));
                    cx.notify();
                    true
                });
                if accepted.ok() != Some(true) { return; }
            }
            let result = task.await;
            let _ = view.update(cx, |v, cx| {
                let work = &mut v.work;
                let Some(state) = work.slide_previews.as_mut().filter(|p| Arc::ptr_eq(&p.live, &token)) else { return };
                if !work.selected.as_ref().is_some_and(|(id, rev, _)| id == &state.item && *rev == state.revision) {
                    work.slide_previews = None;
                    return;
                }
                if result.is_err() { state.pictures.clear(); state.failed = true; }
                state.finished = true;
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    /// Page the strip independently of document text. Never expose notes in
    /// the navigator or use the presenter's visible-only sequence for editing.
    fn slide_order_group(&self, item: &str, revision: u64, current: usize, count: usize) -> usize {
        self.slide_strip.as_ref()
            .filter(|(id, rev, _)| id == item && *rev == revision)
            .map_or(current / GROUP, |(_, _, page)| *page)
            .min(count.saturating_sub(1) / GROUP)
    }

    pub(super) fn slide_order(
        &self,
        body: Div,
        item: &str,
        revision: u64,
        doc: &WorkDocumentRead,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Div {
        let Some(slide) = &doc.controls.slide else { return body };
        let count = slide.order.len();
        if count == 0 { return body; }
        let busy = self.busy || self.fenced || self.has_unsaved();
        let current = slide.position;
        let group = self.slide_order_group(item, revision, current, count);
        let last = (count - 1) / GROUP;
        let first = group * GROUP;
        let end = (first + GROUP).min(count);
        let previews = self.slide_previews.as_ref()
            .filter(|p| p.item == item && p.revision == revision && p.group == group);
        let showing = previews.is_some();
        let target = item.to_owned();
        let mut toolbar = div().flex().flex_wrap().items_center().gap_2()
            .child(Button::new("work.slide.order.preview")
                .label(if showing { "Hide slide thumbnails" } else { "Show slide thumbnails" })
                .on_activate(!showing && busy, cx.listener(move |v, _, _, cx| {
                    if showing {
                        v.work.slide_previews = None;
                        cx.notify();
                    } else {
                        v.work.load_slide_previews(target.clone(), revision, group, cx);
                    }
                })))
            .child(format!("Editing slide {} of {} · Showing {}–{}", current + 1, count, first + 1, end));
        if previews.is_some_and(|p| p.failed) {
            let retry_item = item.to_owned();
            toolbar = toolbar.child("Slide previews could not acquire the workspace or render. Retry when the workspace is available.")
                .child(Button::new("work.slide.order.preview.retry").label("Retry thumbnails")
                    .on_activate(busy, cx.listener(move |v, _, _, cx| {
                        v.work.load_slide_previews(retry_item.clone(), revision, group, cx);
                    })));
        }
        if last > 0 {
            for (key, label, page) in [
                ("first", "First slides", 0),
                ("back", "Previous slides", group.saturating_sub(1)),
                ("current", "Show current slide", current / GROUP),
                ("forward", "Next slides", (group + 1).min(last)),
                ("last", "Last slides", last),
            ] {
                let owner = item.to_owned();
                toolbar = toolbar.child(Button::new(SharedString::from(format!("work.slide.order.{key}")))
                    .label(label).on_activate(busy || page == group, cx.listener(move |v, _, _, cx| {
                        v.work.slide_strip = Some((owner.clone(), revision, page));
                        if showing { v.work.load_slide_previews(owner.clone(), revision, page, cx); }
                        cx.notify();
                    })));
            }
        }
        let mut strip = div().id("work.slide.order").role(Role::Group)
            .aria_label("Slide order").flex().flex_wrap().gap_2();
        for position in first..end {
            let entry = &slide.order[position];
            let title = if entry.title.trim().is_empty() { "Untitled" } else { entry.title.as_str() };
            let state = if position == current { "Current slide" } else { "Edit slide" };
            let hidden = if entry.hidden { " · Hidden" } else { "" };
            let owner = item.to_owned();
            let mut card = div().flex().flex_col().gap_1();
            if let Some(previews) = previews {
                let preview = div().w(px(160.)).h(px(90.)).flex().items_center().justify_center();
                card = card.child(if entry.hidden {
                    preview.child("Hidden")
                } else if let Some((_, picture)) = previews.pictures.iter().find(|(n, _)| *n == position) {
                    preview.child(img(picture.read(cx).clone()).size_full().object_fit(ObjectFit::Contain))
                } else if previews.finished {
                    preview.child("No preview")
                } else {
                    preview.child("Loading…")
                });
            }
            card = card.child(Button::new(("work.slide.order.select", position))
                .label(format!("{state} {} · {title}{hidden}", position + 1))
                .on_activate(busy || position == current, cx.listener(move |v, _, _, cx| {
                    if v.work.busy || v.work.fenced || v.work.has_unsaved()
                        || !v.work.selected.as_ref().is_some_and(|(id, rev, _)| id == &owner && *rev == revision)
                    { return; }
                    v.work.request(Request::Slide { item: owner.clone(), revision, position }, cx);
                })));
            use musebench_core::work::creative_edit::controls::{Action, DeckAction};
            let (op, control, label, done) = if position == current {
                (DeckAction::Duplicate, "work.slide.order.duplicate",
                    format!("Duplicate slide {}", current + 1), "Slide duplicated")
            } else {
                (DeckAction::MoveTo(position), "work.slide.order.move",
                    format!("Move slide {} to position {}", current + 1, position + 1), "Slide moved")
            };
            if slide.permits(op) {
                let deck = item.to_owned();
                let source = slide.id.clone();
                let destination = entry.id.clone();
                card = card.child(Button::new((control, position))
                    .label(label)
                    .on_activate(busy, cx.listener(move |v, _, _, cx| {
                        let work = &mut v.work;
                        let Some((id, rev, doc)) = &work.selected else { return };
                        let Some(active) = &doc.controls.slide else { return };
                        if work.busy || work.fenced || work.has_unsaved() || work.presenter.is_some()
                            || id != &deck || *rev != revision || active.id != source
                            || active.position != current || active.order.len() != count
                            || work.slide_order_group(id, *rev, current, count) != group
                            || !active.order.get(position).is_some_and(|row| row.id == destination)
                        {
                            return;
                        }
                        work.apply_direct(
                            v.saved.inputs.work_package(),
                            editing::DirectEdit::Manage(Action::Deck {
                                slide: source.clone(),
                                action: op,
                            }),
                            done,
                            cx,
                        );
                    })));
            }
            strip = strip.child(card);
        }
        body.child(toolbar).child(strip)
    }

    pub(super) fn presenter_controls(
        &self,
        mut row: Div,
        doc: &WorkDocumentRead,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Div {
        if doc.kind != "slides" {
            return row;
        }
        let Some(active) = &doc.controls.slide else { return row };
        let visible = active.order.iter().filter(|entry| !entry.hidden).count();
        if visible == 0 {
            row = row.child("Show at least one slide to rehearse or present.");
        } else if visible < active.order.len() {
            row = row.child(format!("{visible} of {} slides will appear in the presentation.", active.order.len()));
        }
        for (id, label, rehearsal) in [
            ("work.slides.rehearsal", "Rehearse slides", true),
            ("work.slides.present", "Present slides", false),
        ] {
            row = row.child(Button::new(id).label(label).on_activate(
                visible == 0 || self.busy || self.fenced || self.has_unsaved(),
                cx.listener(move |v, _, w, cx| v.work.open_presenter(rehearsal, w, cx)),
            ));
        }
        row
    }

    fn open_presenter(
        &mut self,
        rehearsal: bool,
        w: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        if self.busy || self.fenced || self.has_unsaved() || self.presenter.is_some() {
            return;
        }
        let Some((item, revision, doc)) = &self.selected else {
            return;
        };
        let Some(slide) = &doc.controls.slide else {
            return;
        };
        if !slide.order.iter().any(|entry| !entry.hidden) {
            return;
        }
        let (item, revision, index) = (item.clone(), *revision, slide.position);
        self.visual = None;
        let focus = cx.focus_handle();
        let restore = w.focused(cx);
        focus.focus(w, cx);
        let (send_keys, keys) = async_channel::bounded(4);
        let active = Arc::new(AtomicBool::new(true));
        self.presenter = Some(Presenter {
            active: active.clone(),
            request: Arc::new(AtomicBool::new(true)),
            item: item.clone(),
            revision,
            deck: None,
            current: None,
            next: None,
            focus,
            restore,
            started: Instant::now(),
            shown_seconds: 0,
            private: true,
            rehearsal,
            fullscreen_owned: false,
            message: None,
            audience: None,
            projected: None,
            keys,
            send_keys,
        });
        let owner = self.owner.clone();
        let live = active.clone();
        let task = cx.background_executor().spawn(async move {
            let lock = presenter_owner_lock(&owner, || live.load(Ordering::Acquire), Instant::now() + Duration::from_secs(5))?;
            lock.as_ref()
                .ok_or(WorkSaveError::Rejected)?
                .presenter_deck(&item, revision, index, || live.load(Ordering::Acquire))
        });
        let serial = active.clone();
        cx.spawn(async move |view, cx| {
            let deck = task.await;
            let _ = view.update(cx, |v, cx| {
                let Some(p) = v
                    .work
                    .presenter
                    .as_mut()
                    .filter(|p| Arc::ptr_eq(&p.active, &serial))
                else {
                    return;
                };
                match deck {
                    Ok(deck) => {
                        p.deck = Some(deck);
                        v.work.load_presenter_pages(cx);
                    }
                    Err(_) => {
                        p.message =
                            Some("The saved presentation could not be loaded. Close and reopen the presenter to retry.".into())
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.spawn_in(w, async move |view, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(120))
                    .await;
                let keep = view.update_in(cx, |v, w, cx| {
                    let Some(p) = v
                        .work
                        .presenter
                        .as_mut()
                        .filter(|p| Arc::ptr_eq(&p.active, &active))
                    else {
                        return false;
                    };
                    if !matches!(v.section, crate::ordinary_startup_view::Section::Work)
                        || !v
                            .work
                            .selected
                            .as_ref()
                            .is_some_and(|(id, rev, _)| *id == p.item && *rev == p.revision)
                    {
                        v.work.close_presenter(w, cx);
                        return false;
                    }
                    let elapsed = p.started.elapsed().as_secs();
                    if elapsed != p.shown_seconds {
                        p.shown_seconds = elapsed;
                        cx.notify();
                    }
                    if p.audience.is_some_and(|h| h.read(cx).is_err()) {
                        p.audience = None;
                        p.projected = None;
                        cx.notify();
                    }
                    let actions: Vec<_> = std::iter::from_fn(|| p.keys.try_recv().ok()).collect();
                    for action in actions {
                        v.work.presenter_step(action, cx);
                    }
                    v.work.refresh_projector_size(cx);
                    true
                });
                if !matches!(keep, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    fn presenter_step(&mut self, action: Navigation, cx: &mut Context<OrdinaryStartupView>) {
        if self
            .presenter
            .as_mut()
            .and_then(|p| p.deck.as_mut())
            .is_some_and(|d| d.navigate(action))
        {
            self.load_presenter_pages(cx);
            cx.notify();
        }
    }

    pub(in crate::ordinary_startup_view) fn close_presenter(
        &mut self,
        w: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        if let Some(mut p) = self.presenter.take() {
            p.close_audience(cx);
            if p.fullscreen_owned && w.is_fullscreen() {
                w.toggle_fullscreen();
            }
            if let Some(f) = p.restore.as_ref() {
                f.focus(w, cx);
            }
            cx.notify();
        }
    }

    fn refresh_projector_size(&mut self, cx: &mut Context<OrdinaryStartupView>) {
        let Some(p) = self.presenter.as_mut() else {
            return;
        };
        let (Some(handle), Some(deck)) = (p.audience, p.deck.as_ref()) else {
            return;
        };
        let Ok((w, h)) = handle.update(cx, |_, w, _| {
            let size = w.viewport_size();
            let dpi = w.scale_factor();
            (
                (f32::from(size.width) * dpi).round() as u32,
                (f32::from(size.height) * dpi).round() as u32,
            )
        }) else {
            return;
        };
        if w == 0 || h == 0 {
            return;
        }
        let reduction = (4096. / f64::from(w.max(h)))
            .min((8847360. / (f64::from(w) * f64::from(h))).sqrt())
            .min(1.);
        let width = (f64::from(w) * reduction).floor().max(1.) as u32;
        let height = (f64::from(h) * reduction).floor().max(1.) as u32;
        let id = &deck.current().id;
        if !p
            .projected
            .as_ref()
            .is_some_and(|s| s.slide == *id && s.width == width && s.height == height)
        {
            p.projected = Some(ProjectedFrame {
                slide: id.clone(),
                width,
                height,
                observed: Instant::now(),
                started: false,
                token: Arc::new(AtomicBool::new(true)),
                picture: None,
            });
            return;
        }
        let state = p.projected.as_mut().unwrap();
        if state.started || state.observed.elapsed() < Duration::from_millis(150) {
            return;
        }
        let Ok(viewport) = Viewport::new(width, height) else {
            return;
        };
        state.started = true;
        let token = state.token.clone();
        let current = token.clone();
        let deck = deck.clone();
        let source = deck.current().source_index;
        let owner = self.owner.clone();
        let renderer = cx.svg_renderer();
        let pending = surface_preview::VisualJob::from_counter(self.visual_jobs.clone());
        let task = cx.background_executor().spawn(async move {
            let _pending = pending;
            let live = || current.load(Ordering::Acquire);
            if !live() {
                return Err(WorkSaveError::Rejected);
            }
            let guard = presenter_owner_lock(&owner, live, Instant::now() + Duration::from_secs(5))?;
            let frame = guard
                .as_ref()
                .ok_or(WorkSaveError::Rejected)?
                .presenter_audience_frame(
                    &deck,
                    source,
                    viewport,
                    live,
                    |saved, id, viewport| {
                        crate::work_document_export::presenter_audience_png(
                            saved, id, viewport, &live,
                        )
                        .map_err(|_| WorkSaveError::Compatibility)
                    },
                )?;
            drop(guard);
            if !live() {
                return Err(WorkSaveError::Rejected);
            }
            Image::from_bytes(ImageFormat::Png, frame.png)
                .to_image_data(renderer)
                .map_err(|_| WorkSaveError::Compatibility)
        });
        cx.spawn(async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |v, cx| {
                let Some(p) = v.work.presenter.as_mut() else {
                    return;
                };
                let Some(s) = p
                    .projected
                    .as_mut()
                    .filter(|s| Arc::ptr_eq(&s.token, &token))
                else {
                    return;
                };
                match result {
                    Ok(image) => {
                        s.picture = Some(cx.new(|cx: &mut Context<Arc<RenderImage>>| {
                            cx.on_release(|image, cx| cx.drop_image(image.clone(), None))
                                .detach();
                            image
                        }));
                        p.update_audience(cx);
                    }
                    Err(_) => {
                        p.message =
                            Some("The projector is showing the rehearsal resolution.".into())
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn load_presenter_pages(&mut self, cx: &mut Context<OrdinaryStartupView>) {
        let Some(panel) = self.presenter.as_mut() else {
            return;
        };
        let Some(deck) = panel.deck.clone() else {
            return;
        };
        panel.request.store(false, Ordering::Release);
        panel.request = Arc::new(AtomicBool::new(true));
        panel.message = None;
        let mut old = [panel.current.take(), panel.next.take()];
        let mut cached = |id: &str| {
            old.iter_mut()
                .find(|p| p.as_ref().is_some_and(|p| p.id == id))
                .and_then(Option::take)
        };
        panel.current = cached(&deck.current().id);
        panel.next = deck.next().and_then(|s| cached(&s.id));
        panel.update_audience(cx);
        let pages = [
            (true, Some(deck.current()), panel.current.is_none()),
            (false, deck.next(), panel.next.is_none()),
        ];
        for (current, slide, needed) in pages {
            let Some(slide) = slide.filter(|_| needed) else {
                continue;
            };
            let index = slide.source_index;
            let owner = self.owner.clone();
            let request = panel.request.clone();
            let token = request.clone();
            let deck = deck.clone();
            let renderer = cx.svg_renderer();
            let pending = surface_preview::VisualJob::from_counter(self.visual_jobs.clone());
            let task = cx.background_executor().spawn(async move {
                let _pending = pending;
                let live = || request.load(Ordering::Acquire);
                if !live() {
                    return Err(WorkSaveError::Rejected);
                }
                let guard = presenter_owner_lock(&owner, live, Instant::now() + Duration::from_secs(5))?;
                let page = guard
                    .as_ref()
                    .ok_or(WorkSaveError::Rejected)?
                    .presenter_slide(&deck, index, live, |saved, id| {
                        crate::work_document_export::scene_preview(saved, id, false, &live)
                            .map_err(|_| WorkSaveError::Compatibility)
                    })?;
                drop(guard);
                if !live() {
                    return Err(WorkSaveError::Rejected);
                }
                let image = Image::from_bytes(ImageFormat::Png, page.audience.png)
                    .to_image_data(renderer)
                    .map_err(|_| WorkSaveError::Compatibility)?;
                Ok((page.audience.slide.id, page.private_notes, image))
            });
            cx.spawn(async move |view,cx|{
                let result=task.await;
                let _=view.update(cx,|v,cx|{
                    let Some(p)=v.work.presenter.as_mut().filter(|p|Arc::ptr_eq(&p.request,&token)) else{return};
                    match result {
                        Ok((id,notes,image))=>{
                            let picture=cx.new(|cx:&mut Context<Arc<RenderImage>>|{
                                cx.on_release(|image,cx|cx.drop_image(image.clone(),None)).detach();
                                image
                            });
                            let page=Presented{id,notes,picture};
                            if current {p.current=Some(page);p.update_audience(cx);} else {p.next=Some(page);}
                        }
                        Err(_)=>{p.message=Some("The saved slide could not be rendered. Close the presentation and reopen the deck.".into());}
                    }
                    cx.notify();
                });
            }).detach();
        }
    }
}
impl WorkBrowse {
    pub(super) fn presenter_panel(
        &self,
        window: &Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Option<Div> {
        let panel = self.presenter.as_ref()?;
        let elapsed = panel.shown_seconds;
        let mut buttons = div().flex().flex_wrap().gap_2();
        for (id, label, action, available) in [
            (
                "work.presentation.previous",
                "Previous slide",
                Navigation::Previous,
                panel.deck.as_ref().is_some_and(|d| d.previous().is_some()),
            ),
            (
                "work.presentation.next",
                "Next slide",
                Navigation::Next,
                panel.deck.as_ref().is_some_and(|d| d.next().is_some()),
            ),
        ] {
            buttons = buttons.child(Button::new(id).label(label).on_activate(
                !available,
                cx.listener(move |v, _, _, cx| v.work.presenter_step(action, cx)),
            ));
        }
        buttons = buttons.child(
            Button::new("work.presentation.notes")
                .label(if panel.private {
                    "Hide speaker notes"
                } else {
                    "Show speaker notes"
                })
                .on_activate(
                    false,
                    cx.listener(|v, _, _, cx| {
                        if let Some(p) = v.work.presenter.as_mut() {
                            p.private = !p.private;
                            cx.notify();
                        }
                    }),
                ),
        );
        if !panel.rehearsal {
            buttons = buttons.child(
                Button::new("work.presentation.fullscreen")
                    .label("Toggle full screen")
                    .on_activate(
                        false,
                        cx.listener(|v, _, w, cx| {
                            if let Some(p) = v.work.presenter.as_mut() {
                                p.fullscreen_owned = !w.is_fullscreen();
                                w.toggle_fullscreen();
                                cx.notify();
                            }
                        }),
                    ),
            );
            if panel.audience.is_some() {
                buttons = buttons.child(
                    Button::new("work.presentation.end_audience")
                        .label("Close projector display")
                        .on_activate(
                            false,
                            cx.listener(|v, _, _, cx| {
                                if let Some(p) = v.work.presenter.as_mut() {
                                    p.close_audience(cx);
                                    cx.notify();
                                }
                            }),
                        ),
                );
            } else {
                for (n, display) in cx.displays().into_iter().enumerate() {
                    let id = display.id();
                    buttons = buttons.child(
                        Button::new(("work.presentation.display", n))
                            .label(format!("Open projector on display {}", n + 1))
                            .on_activate(
                                panel.current.is_none(),
                                cx.listener(move |v, _, _, cx| {
                                    if let Some(p) = v.work.presenter.as_mut() {
                                        if let Err(msg) = p.open_audience(id, cx) {
                                            p.message = Some(msg);
                                        }
                                        cx.notify();
                                    }
                                }),
                            ),
                    );
                }
            }
        }
        buttons = buttons.child(
            Button::new("work.presentation.close")
                .label("Close presentation")
                .on_activate(
                    false,
                    cx.listener(|v, _, w, cx| v.work.close_presenter(w, cx)),
                ),
        );
        let mut body = div()
            .id("work.presenter")
            .size_full()
            .flex()
            .flex_col()
            .gap_3()
            .p_3()
            .track_focus(&panel.focus)
            .role(Role::Dialog)
            .aria_label(if panel.rehearsal {
                "Slide rehearsal"
            } else {
                "Presenter view"
            })
            .on_key_down(cx.listener(|v, event: &KeyDownEvent, w, cx| {
                let k = &event.keystroke;
                if k.modifiers.alt || k.modifiers.control || k.modifiers.platform {
                    return;
                }
                if k.key == "escape" {
                    v.work.close_presenter(w, cx);
                    cx.stop_propagation();
                } else if let Some(action) = navigation(&k.key) {
                    if k.key == "space"
                        && !v
                            .work
                            .presenter
                            .as_ref()
                            .is_some_and(|p| p.focus.is_focused(w))
                    {
                        return;
                    }
                    v.work.presenter_step(action, cx);
                    cx.stop_propagation();
                }
            }))
            .child(buttons)
            .child(presentation_label(
                "work.presentation.status",
                format!(
                    "{} · {}:{:02}",
                    panel.position(),
                    elapsed / 60,
                    elapsed % 60
                ),
            ));
        let mut content = div().flex_1().min_h_0().flex().gap_3();
        let mut slide = div()
            .flex_1()
            .min_w_0()
            .min_h(px(160.))
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(0x101216));
        if let Some(current) = &panel.current {
            slide = slide.child(
                div()
                    .id("work.presentation.current")
                    .size_full()
                    .role(Role::Group)
                    .aria_label(format!(
                        "Current slide · {}",
                        panel.deck.as_ref()?.current().name
                    ))
                    .child(
                        img(current.picture.read(cx).clone())
                            .size_full()
                            .object_fit(ObjectFit::Contain),
                    ),
            );
        } else {
            slide = slide.child("Loading slide…");
        }
        content = content.child(slide);
        if panel.private {
            let mut notes = div()
                .id("work.presentation.private")
                .flex()
                .flex_col()
                .gap_2()
                .w(px(260.))
                .max_w(relative(0.4))
                .overflow_y_scroll()
                .child("Next slide");
            if let Some(next) = &panel.next {
                notes = notes.child(
                    div()
                        .id("work.presentation.preview_next")
                        .w_full()
                        .h(px(140.))
                        .role(Role::Group)
                        .aria_label(format!(
                            "Next slide · {}",
                            panel.deck.as_ref()?.next()?.name
                        ))
                        .child(
                            img(next.picture.read(cx).clone())
                                .size_full()
                                .object_fit(ObjectFit::Contain),
                        ),
                );
            } else if panel.deck.as_ref().is_some_and(|d| d.next().is_none()) {
                notes = notes.child(presentation_label(
                    "work.presentation.end",
                    "End of presentation".into(),
                ));
            }
            notes = notes.child("Speaker notes");
            if let Some(current) = &panel.current {
                notes = notes.child(presentation_label(
                    "work.presentation.private.notes",
                    if current.notes.is_empty() {
                        "No notes".into()
                    } else {
                        current.notes.clone()
                    },
                ));
            }
            content = content.child(notes);
        }
        body = body.child(content);
        if let Some(message) = &panel.message {
            body = body.child(presentation_label(
                "work.presentation.message",
                message.clone(),
            ));
        }
        Some(
            div()
                .w_full()
                .h((window.viewport_size().height - px(100.)).max(px(240.)))
                .flex_shrink_0()
                .child(body.focus_trap("work.presentation.focus", &panel.focus)),
        )
    }
}
