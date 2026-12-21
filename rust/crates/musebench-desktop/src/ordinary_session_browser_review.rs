//! One visible, explicitly enabled Code browser. A status, navigation or
//! screenshot is approved on its own and expires with the owning Muse turn.
use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use musebench_platform::process::{ChatImageAction as Action, ChatImageRequest as Request};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};
#[path="ordinary_session_browser_dom.rs"] mod dom;
#[path="ordinary_session_browser_input.rs"] mod input;
include!("ordinary_session_browser_elements.rs");

struct Preview {
    value: Value,
    description: String,
    pixels: Option<Arc<RenderImage>>,
}

pub(super) struct Review {
    request: Request,
    live: Arc<AtomicBool>,
    page: String,
    source: String,
    epoch: u64,
    geometry: geometry::Target,
    approved_until: Option<Instant>,
    capturing: bool,
    submitting: bool,
    staged: Option<Elements>,
    target: Option<Target>,
    preview: Option<Preview>,
}

impl Review {
    pub(super) fn covers_viewport(&self)->bool {self.preview.is_some() && self.approved_until.is_none()}

    pub(super) fn cancel(self) {
        self.live.store(false, Ordering::Release);
        if self.submitting {
            self.request.respond(Err("The browser closed during input. The action may already have reached the page."));
        } else if self.approved_until.is_some() {
            self.request.respond(Err("The approved browser request closed before dispatch. Nothing was submitted."));
        }
    }
}

// A review hides the WebView without changing the measured viewport. Read
// controller bounds independently of visibility; review_valid separately
// verifies the exact native placement and whether the child should be hidden.
fn input_review_bounds(web: &gpui_webview::WebView) -> Option<[i32; 4]> {
    let mut rect = windows::Win32::Foundation::RECT::default();
    unsafe { web.raw().controller().Bounds(&mut rect) }.ok()?;
    let width = rect.right.checked_sub(rect.left)?;
    let height = rect.bottom.checked_sub(rect.top)?;
    ((1..=8192).contains(&width) && (1..=8192).contains(&height)
        && i64::from(width) * i64::from(height) <= 16_000_000)
        .then_some([rect.left, rect.top, width, height])
}

fn reviewed_input_target(action: &Action, entries: &Elements, previewed: bool, reviewed: Option<&Target>) -> bool {
    if !previewed && reviewed.is_some() { return false; }
    match action {
        Action::BrowserClick { reference, .. } | Action::BrowserType { reference, .. } => {
            let mut matches = entries.rows.iter().filter(|(id, _)| id == reference);
            let Some((_, target)) = matches.next() else { return false; };
            let allowed = if matches!(action, Action::BrowserClick { .. }) { target.clickable } else { target.editable };
            matches.next().is_none() && target.backend > 0 && allowed
                && (!previewed || reviewed == Some(target))
        }
        Action::BrowserKey { .. } if previewed => reviewed.is_some_and(|target| {
            let mut matches = entries.rows.iter().filter(|(_, current)| current.backend == target.backend);
            target.backend > 0 && (target.editable || target.clickable)
                && matches.next().is_some_and(|(_, current)| current == target) && matches.next().is_none()
        }),
        Action::BrowserKey { .. } => entries.rows.iter().any(|(_, target)| target.backend > 0 && (target.editable || target.clickable)),
        Action::BrowserScroll { .. } => reviewed.is_none(),
        _ => false,
    }
}
fn origin(raw: &str) -> Option<String> {
    let url = security::web_url(raw, 4096)?;
    Some(format!("{}/", url.origin().ascii_serialization()))
}

fn status(url: &str, title: &str, loading: bool) -> Value {
    json!({"url":url,"title":title,"loading":loading,"visible":true,"controlEnabled":true})
}

impl OrdinaryStartupView {
    pub(super) fn browser_entry_busy(&self) -> bool {
        if self.browser_owner_current(None) {
            self.background_writes_active() || self.busy_with_cli(false) || self.reviewing_tool_data()
        } else { self.busy() }
    }

    fn request_page_ready(&self) -> bool {
        let b = &self.session_browser;
        let s = b.status.borrow();
        self.session_browser_current() && !b.notes.editing() && b.web.is_some() && !b.preparing
            && b.initial.is_none() && b.creating.is_none() && s.ready() && !s.failed
            && !s.loading && origin(&s.url).is_some()
    }

    fn consent_context_current(&self,w:&Window,cx:&App,target:Option<geometry::Target>,authority:&Option<(u64,String,Option<String>)>,epoch:u64)->bool {
        w.is_window_active() && w.is_visible() && self.request_page_ready()
            && self.session_browser.request.is_none() && authority.is_some()
            && self.browser_consent_stamp().as_ref()==authority.as_ref()
            && target.is_some_and(|target|target.window_current(w)
                && self.session_browser.verified_visible_target(cx)==Some(target))
            && self.session_browser.status.borrow().epoch==epoch
    }

    pub(super) fn browser_request_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let b = &self.session_browser;
        if !self.browser_owner_current(None) && !b.requests_enabled { return None; }
        let enabled = b.requests_enabled;
        let signal = b.status.clone();
        let controls=b.controls.clone();
        let consent=b.consent.clone();
        let target=b.visible_target;
        let authority=self.browser_consent_stamp();
        let epoch=b.status.borrow().epoch;
        Some(Button::new("ordinary.browser.consent")
            .label(if enabled { "Stop Muse requests" } else { "Review Muse requests" })
            .on_activate(!enabled && (!self.request_page_ready() || target.is_none() || authority.is_none() || b.request.is_some()), cx.listener(move |v, _, w, cx| {
                if !Rc::ptr_eq(&signal, &v.session_browser.status)
                    || !Rc::ptr_eq(&controls,&v.session_browser.controls)
                    || !Rc::ptr_eq(&consent,&v.session_browser.consent)
                    || v.session_browser.requests_enabled != enabled { return; }
                if enabled {
                    v.session_browser.revoke_request_consent();
                    v.finish_browser_review("Muse requests stopped for this browser.", cx);
                } else if v.consent_context_current(w,cx,target,&authority,epoch)
                {
                    v.session_browser.requests_enabled = true;
                    v.session_browser.consent=Rc::new(());
                    v.session_browser.message = "Review page reads and navigation here. Page input has its own switch. Closing this browser stops requests.".into();
                    cx.notify();
                }
            })).into_any_element())
    }

    pub(in crate::ordinary_startup_view) fn offer_browser_request(
        &mut self, request: Request, w: &mut Window, cx: &mut Context<Self>,
    ) {
        let b = &self.session_browser;
        if !b.requests_enabled || b.request.is_some() || !self.request_page_ready()
            || !w.is_visible() || !w.is_window_active() || !self.browser_owner_current(Some(&request))
        {
            request.respond(Err("Open and enable this chat’s visible browser before requesting a page."));
            return;
        }
        let Some(web) = b.web.as_ref() else { request.respond(Err("Wait for the browser viewport before requesting a page."));return };
        let Some(bounds) = notes::geometry(web.read(cx)) else { request.respond(Err("Wait for the browser viewport before requesting a page."));return };
        let Some(geometry)=b.verified_visible_target(cx).filter(|target|target.window_current(w)) else {
            request.respond(Err("Wait for the browser viewport before requesting a page."));
            return;
        };
        if input_action(request.action()) && (!b.input_enabled
            || b.elements.as_ref().is_none_or(|e| !e.accepts(&request,bounds)))
        {
            request.respond(Err("This browser needs input enabled and a fresh approved inspection in this turn."));
            return;
        }
        let (source, epoch, title) = {
            let s = b.status.borrow();
            (s.url.clone(), s.epoch, s.title.clone())
        };
        let Some(page) = origin(&source) else { return };
        let preview = match request.action() {
            Action::BrowserStatus => Some(Preview {
                description: format!("Share the site, title and visible browser status with Muse?\n\n{page}\n{title}"),
                value: status(&page, &title, false),
                pixels: None,
            }),
            Action::BrowserNavigate(target) => {
                let Some(url) = security::web_url(target, 4096).filter(|url| url.as_str() == target.as_str()) else { return };
                Some(Preview {
                    description: format!("Navigate this browser from {page} to the following address?\n\n{url}\n\nThis can send information to the destination and change the current page. Muse receives only confirmation that navigation was submitted."),
                    value: status(target, "", true),
                    pixels: None,
                })
            }
            Action::BrowserCapture | Action::BrowserDom | Action::BrowserInspect {..} => None,
            op if input_action(op) => None,
            _ => return,
        };
        let live = Arc::new(AtomicBool::new(true));
        // Notes and tool reviews are exclusive. Both must be revoked by the
        // same WebView2 callbacks, including child-frame document changes.
        b.status.borrow_mut().notes_live = Some(Arc::downgrade(&live));
        if preview.is_some() && (web.read(cx).set_visible(false).is_err() || !b.hidden_native(cx)) {
            b.status.borrow_mut().notes_live = None;
            return;
        }
        self.session_browser.external_review = None;
        self.session_browser.request = Some(Review { request, page, source, live, epoch, geometry, approved_until:None, capturing: false, preview,
            submitting: false, staged: None, target: None });
        cx.notify();
    }

    fn pending_browser(&self, ticket: &Arc<AtomicBool>) -> bool {
        self.session_browser.request.as_ref().is_some_and(|r| Arc::ptr_eq(&r.live, ticket))
    }

    fn review_valid(&self, w: &Window, cx: &App) -> bool {
        let b = &self.session_browser;
        let Some(r) = b.request.as_ref() else { return false };
        let Some(web) = b.web.as_ref() else { return false };
        if !w.is_visible() || !w.is_window_active() || !self.request_page_ready()
            || !b.requests_enabled || !self.browser_owner_current(Some(&r.request))
            || !r.live.load(Ordering::Acquire) || !r.request.current()
            || !r.geometry.window_current(w) || !r.geometry.matches(web.read(cx))
            || r.approved_until.is_some_and(|until|Instant::now()>=until) { return false; }
        if input_action(r.request.action()) {
            if !b.input_enabled { return false; }
            // References remain mandatory while preparing or awaiting approved
            // placement. Dispatch consumes them before the first write, so the
            // submitting phase still uses its separate live/owner/geometry fence.
            if !r.submitting {
                let Some(bounds) = input_review_bounds(web.read(cx)) else { return false; };
                let Some(entries) = b.elements.as_ref() else { return false; };
                if !entries.accepts(&r.request, bounds)
                    || !reviewed_input_target(r.request.action(), entries, r.preview.is_some(), r.target.as_ref())
                { return false; }
            }
        }
        let visible=b.verified_visible_target(cx)==Some(r.geometry);
        if r.covers_viewport() {
            if !b.hidden_native(cx) {return false;}
        } else if !visible && !(r.approved_until.is_some() && b.hidden_native(cx)) {return false;}
        let mut raw = windows::core::PWSTR::null();
        if unsafe { web.read(cx).raw().webview().Source(&mut raw) }.is_err() { return false; }
        let source = webview2_com::take_pwstr(raw);
        let s = b.status.borrow();
        source == r.source && s.epoch == r.epoch && s.url == r.source
            && r.live.load(Ordering::Acquire)
            && (!matches!(r.request.action(), Action::BrowserStatus)
                || r.preview.as_ref().is_some_and(|p| p.value["title"].as_str() == Some(s.title.as_str())))
    }

    pub(super) fn reconcile_browser_review(&mut self, w: &Window, cx: &mut Context<Self>) {
        if self.session_browser.request.is_some() && !self.review_valid(w, cx) {
            let message = if self.session_browser.request.as_ref().is_some_and(|r| r.submitting) {
                "The page changed during input. Check the page before trying again."
            } else { "The page or request changed. Nothing was shared." };
            self.finish_browser_review(message, cx);
        }
        if self.session_browser.requests_enabled && self.browser_consent_stamp().is_none() {
            self.session_browser.revoke_request_consent();
            cx.notify();
        }
        if self.session_browser.elements.as_ref().is_some_and(|e|
            !e.live.load(Ordering::Acquire) || !self.browser_turn_current(&e.session, &e.turn))
        {
            self.session_browser.status.borrow_mut().elements_live = None;
            self.session_browser.elements = None;
        }
    }

    fn finish_browser_review(&mut self, message: &str, cx: &mut Context<Self>) {
        let b = &mut self.session_browser;
        if let Some(r) = b.request.take() {
            r.live.store(false, Ordering::Release);
            b.status.borrow_mut().notes_live = None;
            if r.submitting {
                r.request.respond(Err("Input was interrupted. It may have reached the page. Inspect before retrying."));
            } else if r.approved_until.is_some() {
                r.request.respond(Err("The approved browser request was canceled before dispatch. Nothing was submitted."));
            }
        }
        b.message = message.into();
        cx.notify();
    }

    fn approve_page(&mut self, ticket: &Arc<AtomicBool>, w: &mut Window, cx: &mut Context<Self>) {
        if !self.pending_browser(ticket) || !self.session_browser.request.as_ref()
            .is_some_and(|r|r.covers_viewport() && !r.capturing && !r.submitting) {return;}
        if !self.review_valid(w,cx){
            self.finish_browser_review("The page or request changed. Nothing was shared.",cx);
            return;
        }
        let b = &mut self.session_browser;
        let Some(review) = b.request.as_mut().filter(|r| r.covers_viewport() && !r.capturing && !r.submitting) else { return };
        // Approval releases the review panel, not the native child or a
        // protocol write. Only the actual measured viewport can dispatch it.
        review.approved_until=Some(Instant::now()+geometry::PLACEMENT_BUDGET);
        cx.notify();
    }

    pub(super) fn pending_browser_approval(&self)->Option<(Arc<AtomicBool>,geometry::Target)> {
        let review=self.session_browser.request.as_ref()?;
        (review.approved_until.is_some() && review.preview.is_some() && !review.submitting)
            .then(||(review.live.clone(),review.geometry))
    }

    pub(super) fn browser_approval_valid(&self,w:&Window,cx:&App,target:geometry::Target)->bool {
        self.pending_browser_approval().is_some_and(|(_,expected)|expected==target)
            && self.review_valid(w,cx)
    }

    pub(super) fn reject_pending_browser_approval(&mut self,cx:&mut Context<Self>) {
        if self.pending_browser_approval().is_some() {
            self.finish_browser_review("The approved page or viewport changed. Nothing was submitted.",cx);
        }
    }

    pub(super) fn dispatch_browser_approval(&mut self,ticket:Arc<AtomicBool>,target:geometry::Target,w:&mut Window,cx:&mut Context<Self>) {
        if !self.pending_browser_approval().is_some_and(|(current,_)|Arc::ptr_eq(&ticket,&current)){return;}
        if !self.browser_approval_valid(w,cx,target) || self.session_browser.verified_visible_target(cx)!=Some(target) {
            self.reject_pending_browser_approval(cx);
            return;
        }
        let b=&mut self.session_browser;
        let Some(review)=b.request.as_ref().filter(|r|r.approved_until.is_some() && r.preview.is_some()) else{return};
        let Some(web) = b.web.as_ref() else { return };
        if !review.live.load(Ordering::Acquire) || !review.request.current() || notes::geometry(web.read(cx)).is_none() {
            self.finish_browser_review("The request expired. Nothing was shared.", cx);
            return;
        }
        if input_action(review.request.action()) {
            self.submit_browser_input(ticket.clone(), w, cx);
            return;
        }
        let Some(review) = b.request.take() else { return };
        b.status.borrow_mut().notes_live = None;
        if !review.live.swap(false, Ordering::AcqRel) { cx.notify(); return; }
        let Some(preview) = review.preview else { return };
        if let Some(entries) = review.staged {
            if notes::geometry(web.read(cx)) != Some(entries.bounds) || !entries.live.load(Ordering::Acquire) {
                b.message = "The page view changed. Inspect it again.".into();
                cx.notify();
                return;
            }
            b.status.borrow_mut().elements_live = Some(Arc::downgrade(&entries.live));
            b.elements = Some(entries);
        }
        if let Action::BrowserNavigate(target) = review.request.action() {
            b.elements = None;
            // Never feed tool arguments to the address bar's search fallback.
            if !review.request.current() { cx.notify(); return; }
            if unsafe { web.read(cx).raw().webview().Navigate(&HSTRING::from(target.as_str())) }.is_err() {
                review.request.respond(Err("Navigation was not confirmed. Inspect before retrying."));
                b.message = "Windows could not confirm navigation.".into();
                cx.notify();
                return;
            }
            b.message = "Submitted the approved address. Redirects and page results are private.".into();
        } else {
            b.message = "Approved this one response to Muse.".into();
        }
        review.request.respond(Ok(preview.value));
        cx.notify();
    }
}

include!("ordinary_session_browser_capture.rs");
include!("ordinary_session_browser_prompt.rs");

#[cfg(test)]
mod staged_input_tests {
    use super::*;

    fn target(backend: i64, clickable: bool, editable: bool) -> Target {
        Target { value: json!({"sample":backend}), backend, x: 10, y: 10, editable, clickable, fingerprint: [0; 32] }
    }

    fn entries(rows: Vec<(String, Target)>) -> Elements {
        Elements { document: "document".into(), turn: "turn".into(), session: "session".into(),
            live: Arc::new(AtomicBool::new(true)), bounds: [0, 0, 640, 480], rows }
    }

    #[::core::prelude::v1::test]
    fn pending_input_requires_the_exact_still_eligible_reference() {
        let button = target(1, true, false);
        let field = target(2, false, true);
        let mut inspected = entries(vec![("button".into(), button.clone()), ("field".into(), field.clone())]);
        let click = Action::BrowserClick { document: "document".into(), reference: "button".into() };
        let typing = Action::BrowserType { document: "document".into(), reference: "field".into(), text: "fixture".into() };
        assert!(reviewed_input_target(&click, &inspected, false, None));
        assert!(reviewed_input_target(&click, &inspected, true, Some(&button)));
        assert!(!reviewed_input_target(&click, &inspected, true, None));
        assert!(!reviewed_input_target(&click, &inspected, true, Some(&field)));
        assert!(reviewed_input_target(&typing, &inspected, true, Some(&field)));
        inspected.rows[1].1.editable = false;
        assert!(!reviewed_input_target(&typing, &inspected, true, Some(&field)));
        inspected.rows[0].1.fingerprint[0] = 1;
        assert!(!reviewed_input_target(&click, &inspected, true, Some(&button)));
        inspected.rows.push(("button".into(), button.clone()));
        assert!(!reviewed_input_target(&click, &inspected, false, None));
        inspected.rows.retain(|(id, _)| id != "button");
        assert!(!reviewed_input_target(&click, &inspected, false, None));
    }

    #[::core::prelude::v1::test]
    fn pending_key_matches_one_reviewed_target_and_scroll_has_no_target() {
        let field = target(2, false, true);
        let mut inspected = entries(vec![("field".into(), field.clone())]);
        let key = Action::BrowserKey { document: "document".into(), key: "Tab".into() };
        let scroll = Action::BrowserScroll { document: "document".into(), x: 0, y: 10 };
        assert!(reviewed_input_target(&key, &inspected, false, None));
        assert!(reviewed_input_target(&key, &inspected, true, Some(&field)));
        assert!(reviewed_input_target(&scroll, &inspected, true, None));
        assert!(!reviewed_input_target(&scroll, &inspected, true, Some(&field)));
        inspected.rows.push(("another".into(), field.clone()));
        assert!(!reviewed_input_target(&key, &inspected, true, Some(&field)));
        inspected.rows.clear();
        assert!(!reviewed_input_target(&key, &inspected, false, None));
        assert!(reviewed_input_target(&scroll, &inspected, false, None));
    }
}
