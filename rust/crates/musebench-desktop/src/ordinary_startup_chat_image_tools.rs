//! A connection may offer image tools. Every response, including a file
//! listing, is held locally until this window approves the exact preview.
use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use musebench_platform::{
    ordinary_profile::ChatImageCatalog,
    process::{ChatImageAction, ChatImageRequest},
};
use serde_json::Value;
use std::sync::atomic::{AtomicBool, Ordering};

struct Preview {
    value: Value,
    photo: Option<Arc<RenderImage>>,
    lines: Vec<String>,
}

struct Review {
    request: Arc<ChatImageRequest>,
    live: Arc<AtomicBool>,
    loading: bool,
    preview: Option<Preview>,
}
impl Drop for Review {
    fn drop(&mut self) { self.live.store(false, Ordering::Release); }
}

#[derive(Default)]
pub(super) struct ImageTools {
    pub(super) opt_in: bool,
    enabled: bool,
    catalog: Option<ChatImageCatalog>,
    shared_ids: std::collections::HashSet<String>,
    review: Option<Review>,
    serial: u64,
}

fn matches_turn(owner: &Owners, request: &ChatImageRequest) -> bool {
    let opened = owner.peer.opened();
    !owner.needs_recovery && owner.peer.terminal().is_none() && opened.verified_binding()
        && request.project() == opened.project && request.task() == opened.task
        && request.session_id() == opened.session_id
        && owner.owned_turn.as_deref() == Some(request.turn_id()) && request.current()
}

impl ImageTools {
    pub(super) fn connected(enabled: bool) -> Self { Self { enabled, ..Default::default() } }
    pub(super) fn pending(&self) -> bool { self.review.is_some() }
    pub(super) fn disable(&mut self) {
        self.enabled = false;
        self.review = None;
        self.catalog = None;
        self.shared_ids.clear();
    }
    pub(super) fn poll(&mut self, owner: &Owners, visible: bool) -> (bool, Option<ChatImageRequest>) {
        let allowed = visible && self.enabled;
        let mut changed = false;
        if self.review.as_ref().is_some_and(|r| !allowed || !matches_turn(owner, &r.request)) {
            self.review = None;
            changed = true;
        }
        // Drain even while parked. A background chat cannot save a request
        // to present to the user later in a different context.
        if let Some(request) = owner.peer.take_image_request() {
            if self.enabled && self.review.is_none() && matches_turn(owner, &request) {
                match request.action() {
                    ChatImageAction::Chat(id) if !self.shared_ids.contains(id) => {
                        request.respond(Err("List and approve this chat’s current images first."));
                        return (changed, None);
                    }
                    ChatImageAction::List | ChatImageAction::Chat(_) | ChatImageAction::Project(_) => {
                        if !allowed { return (changed, None); }
                    }
                    _ => return (changed, Some(request)),
                }
                self.serial = self.serial.wrapping_add(1);
                self.review = Some(Review {
                    request: Arc::new(request), live: Arc::new(AtomicBool::new(true)),
                    loading: false, preview: None,
                });
                changed = true;
            }
        }
        (changed, None)
    }
}

// Render external text as data. Preserve the unmodified payload separately.
pub(super) fn visible(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_control() || matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}') {
            out.extend(c.escape_unicode());
        } else { out.push(c); }
    }
    out
}

fn item_label(item: &Value) -> Option<String> {
    let name = visible(item["name"].as_str()?);
    let kind = item["kind"].as_str().unwrap_or("project");
    let path = item["path"].as_str().map(visible);
    Some(match path {
        Some(path) if path != name => format!("{kind} · {name} · {path}"),
        _ => format!("{kind} · {name}"),
    })
}

fn prepare(value: Value, listing: bool) -> Option<Preview> {
    if listing {
        let items = value["items"].as_array()?;
        let omitted = value["omitted"].as_u64()?;
        let mut lines = vec![format!("{} images · {omitted} omitted. Share names, sources, relative paths and image IDs only.", items.len())];
        for item in items { lines.push(item_label(item)?); }
        return Some(Preview { value, photo: None, lines });
    }
    let encoded = value["imageDataUrl"].as_str()?.strip_prefix("data:image/jpeg;base64,")?;
    let jpeg = STANDARD.decode(encoded).ok()?;
    let photo = image::load_from_memory_with_format(&jpeg, image::ImageFormat::Jpeg).ok()?;
    if u64::from(photo.width()) != value["width"].as_u64()? || u64::from(photo.height()) != value["height"].as_u64()? {
        return None;
    }
    let mut pixels = photo.to_rgba8();
    for pixel in pixels.pixels_mut() { pixel.0.swap(0, 2); }
    let lines = vec![item_label(&value)?, format!(
        "Share a {} × {} JPEG, original dimensions, file details and hash.", photo.width(), photo.height()
    )];
    Some(Preview { value, photo: Some(Arc::new(RenderImage::new(vec![image::Frame::new(pixels)]))), lines })
}

impl OrdinaryStartupView {
    pub(super) fn tool_review_available(&self, attempt: u64) -> bool {
        !self.session_browser_open() && self.review_owner_current(attempt)
    }
    #[cfg(feature = "standalone")]
    pub(in crate::ordinary_startup_view) fn browser_owner_current(&self, request: Option<&ChatImageRequest>) -> bool {
        let cli = &self.local_cli;
        self.review_owner_current(cli.attempt) && cli.live.images.enabled && !cli.transitioning()
            && request.is_none_or(|r| cli.live.owners.as_ref().is_some_and(|o| matches_turn(o, r)))
    }
    // Stamp a visible consent control with the exact live authority it was
    // rendered for. Re-rendering alone never grants anything to a new turn.
    #[cfg(feature = "standalone")]
    pub(in crate::ordinary_startup_view) fn browser_consent_stamp(&self)->Option<(u64,String,Option<String>)> {
        if !self.browser_owner_current(None){return None;}
        let cli=&self.local_cli;
        let owner=cli.live.owners.as_ref()?;
        if owner.needs_recovery || owner.peer.terminal().is_some(){return None;}
        Some((cli.attempt,owner.peer.opened().session_id.clone(),owner.owned_turn.clone()))
    }
    #[cfg(feature = "standalone")]
    pub(in crate::ordinary_startup_view) fn browser_turn_current(&self, session: &str, turn: &str) -> bool {
        self.browser_owner_current(None) && self.local_cli.live.owners.as_ref().is_some_and(|owner|
            !owner.needs_recovery && owner.peer.terminal().is_none() && owner.peer.opened().session_id == session
                && owner.owned_turn.as_deref() == Some(turn))
    }
    fn review_owner_current(&self, attempt: u64) -> bool {
        let cli = &self.local_cli;
        cli.attempt == attempt && self.section == Section::Code
            && !self.closing && !self.opening && !self.navigation.writing && !cli.uncertain
            && self.document_viewer.is_none() && !self.temporary_chat.open()
            && !self.gallery.open()
            && !cli.live.close_requested && cli.live.stopped.is_none() && !cli.live.prompts.has_pending()
            && self.selected == self.saved.sidebar.active && self.selected == cli.owner
            && cli.live.owners.as_ref().is_some_and(|o| self.selected.as_ref().is_some_and(|s|
                s.project_id == o.peer.opened().project && s.task_id.as_ref() == Some(&o.peer.opened().task)))
    }
    pub(in crate::ordinary_startup_view) fn reviewing_tool_data(&self) -> bool {
        self.local_cli.live.images.pending() || self.local_cli.live.desktop.pending()
            || self.local_cli.live.discovery.pending()
    }
    pub(in crate::ordinary_startup_view) fn revoke_reviewed_requests(&mut self) {
        self.cancel_image_request();
        self.local_cli.live.desktop.revoke();
        self.local_cli.live.discovery.revoke();
    }
    fn cancel_image_request(&mut self) {
        self.local_cli.live.images.review = None;
    }
    fn image_review_current(&self, attempt: u64, serial: u64) -> bool {
        let live = &self.local_cli.live;
        self.tool_review_available(attempt) && live.images.enabled && live.images.serial == serial
            && live.images.review.as_ref().is_some_and(|r| live.owners.as_ref().is_some_and(|o| matches_turn(o, &r.request)))
    }

    fn prepare_image_request(&mut self, attempt: u64, serial: u64, w: &mut Window, cx: &mut Context<Self>) {
        if !w.is_visible() || !w.is_window_active() || !self.image_review_current(attempt, serial) { return; }
        let images = &mut self.local_cli.live.images;
        let Some(review) = images.review.as_mut() else { return };
        if review.loading || review.preview.is_some() { return; }
        let request = review.request.clone();
        let live = review.live.clone();
        review.loading = true;
        let mut catalog = images.catalog.take().unwrap_or_else(||
            ChatImageCatalog::new(self.saved.profile.clone(), request.project(), request.task()));
        let job = cx.background_executor().spawn(async move {
            let until = Instant::now() + Duration::from_secs(12);
            let current = || live.load(Ordering::Acquire) && request.current() && Instant::now() < until;
            let value = match request.action() {
                ChatImageAction::List => catalog.list(until, current),
                ChatImageAction::Chat(id) => catalog.chat(id, until, current),
                ChatImageAction::Project(path) => catalog.project(path, until, current),
                _ => return (catalog, None),
            };
            let preview = value.ok().filter(|_| current())
                .and_then(|v| prepare(v, matches!(request.action(), ChatImageAction::List)))
                .filter(|_| current());
            (catalog, preview)
        });
        cx.spawn_in(w, async move |view, cx| {
            let (catalog, preview) = job.await;
            let _ = view.update_in(cx, |v, w, cx| {
                if v.local_cli.attempt != attempt || v.local_cli.live.images.serial != serial { return; }
                if !w.is_visible() || !v.image_review_current(attempt, serial) {
                    v.cancel_image_request();
                } else if let Some(preview) = preview {
                    let images = &mut v.local_cli.live.images;
                    images.catalog = Some(catalog);
                    if let Some(review) = &mut images.review {
                        review.loading = false;
                        review.preview = Some(preview);
                    }
                } else {
                    v.cancel_image_request();
                    v.status = "Couldn’t prepare this image request. Nothing was shared. Try listing the current images again.".into();
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn share_image_once(&mut self, attempt: u64, serial: u64, w: &mut Window, cx: &mut Context<Self>) {
        if !w.is_visible() || !w.is_window_active() || !self.image_review_current(attempt, serial) { return; }
        let state = &mut self.local_cli.live.images.review;
        let Some(preview) = state.as_mut().and_then(|r| r.preview.take()) else { return };
        let Some(review) = state.take() else { return };
        let request = review.request.clone();
        drop(review);
        // Consume the very request and byte buffer that produced this preview.
        // No second file read and no automatic approval of a later request.
        if let Ok(request) = Arc::try_unwrap(request) {
            if matches!(request.action(), ChatImageAction::List) && request.current() {
                self.local_cli.live.images.shared_ids = preview.value["items"].as_array()
                    .into_iter().flatten().filter_map(|item| item["id"].as_str().map(str::to_owned)).collect();
            }
            request.respond(Ok(preview.value));
        }
        cx.notify();
    }
}
include!("ordinary_startup_chat_image_approval.rs");
