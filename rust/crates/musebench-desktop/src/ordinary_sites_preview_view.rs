use super::*;
use std::sync::Arc;
use crate::ordinary_code_actor::SitesPreviewTicket;
use crate::retained_site_preview::SitePreview;
#[path = "ordinary_sites_preview_controls.rs"]
mod controls;

pub(crate) type Owner = (String, String, String);
#[derive(Clone)]
pub(crate) enum EditorDestination {
    Source(String),
    Versions,
}
#[derive(Default)]
pub(crate) struct SitesPreviewUi {
    owner: Option<Owner>,
    pub(crate) return_to_editor: Option<(Owner, EditorDestination)>,
    ticket: Option<SitesPreviewTicket>,
    preview: Option<SitePreview>,
    closing: bool,
    retirement_hidden: bool,
    pub parent_close: bool,
    pub message: String,
    pub completed_message: Option<String>,
    shown: bool,
    width: controls::Width,
    choosing: bool,
    page_search: Option<Entity<InputState>>,
    page_query: String,
    page_offset: usize,
    page_focus: Option<usize>,
    show_events: bool,
    event_revision: u64,
    page_epoch: Arc<()>,
    measured: Option<u32>,
    placed: Option<[f32; 4]>,
}
const CLEANUP_UNKNOWN: &str = "Site preview cleanup is unconfirmed; keep this window open.";

// A confirmed hide is remembered only for this retirement. Once Close has
// been attempted, calling SetVisible again can fail on a closing controller.
fn ensure_retirement_hidden(hidden: &mut bool, hide: impl FnOnce() -> Result<(), ()>) -> Result<(), ()> {
    if !*hidden { hide()?; *hidden = true; }
    Ok(())
}

#[::core::prelude::v1::test]
fn retirement_retries_hide_until_confirmed_then_retries_close_without_hiding() {
    let mut hidden=false;
    assert!(ensure_retirement_hidden(&mut hidden, || Err(())).is_err());
    assert!(!hidden);
    assert!(ensure_retirement_hidden(&mut hidden, || Ok(())).is_ok());
    assert!(hidden);
    assert!(ensure_retirement_hidden(&mut hidden, || panic!("confirmed hide must not repeat")).is_ok());
}

fn set_cleanup_unknown(message: &mut String) -> bool {
    if message == CLEANUP_UNKNOWN { return false; }
    *message = CLEANUP_UNKNOWN.into();
    true
}

#[cfg(test)]
mod cleanup_status_tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn cleanup_uncertainty_notifies_once_and_preserves_status() {
        let mut message = "Closing site preview…".to_owned();
        assert!(set_cleanup_unknown(&mut message));
        assert_eq!(message, CLEANUP_UNKNOWN);
        assert!(!set_cleanup_unknown(&mut message));
    }
}

impl SitesPreviewUi {
    pub(crate) fn local_document(spec:crate::retained_site_preview::PreviewSpec)->Result<Self,String>{
        Ok(Self{preview:Some(SitePreview::begin(spec).map_err(|e|e.to_string())?),..Self::default()})
    }
    pub(crate) fn poll_document(&mut self,window:&mut Window,cx:&mut App)->Result<bool,()>{
        let preview=self.preview.as_mut().ok_or(())?;
        preview.poll(window,cx);
        if preview.failed() || !preview.owner_live(){return Err(());}
        Ok(preview.entity().is_some())
    }
    pub(crate) fn hide_document(&mut self,cx:&App)->Result<(),()>{
        if let Some(preview)=&self.preview{preview.set_visible_checked(false,cx)?;}
        self.shown=false;self.placed=None;Ok(())
    }
    // Local document owners keep this UI until the controller and pending
    // environment are retired. `false` means preparation is still settling.
    pub(crate) fn retire_document(&mut self,cx:&App)->Result<bool,()>{
        let mut hidden=self.retirement_hidden;
        ensure_retirement_hidden(&mut hidden, || self.hide_document(cx))?;
        self.retirement_hidden=hidden;
        let Some(preview)=self.preview.as_mut() else {return Ok(true);};
        let done=if preview.cleanup_unknown(){preview.retry_cleanup()}else{preview.revoke()};
        if done {self.preview=None;Ok(true)}
        else if preview.cleanup_unknown(){Err(())}else{Ok(false)}
    }
    pub(crate) fn document_zoom(&self,zoom:u32)->Result<(),()>{
        self.preview.as_ref().ok_or(())?.zoom_document(zoom)
    }
    pub(crate) fn document_element<T:'static>(&self, cx:&mut Context<T>, locate:fn(&mut T)->Option<&mut SitesPreviewUi>)->Option<AnyElement>{
        let entity=self.entity()?;
        Some(div().w_full().h_full().min_h_0().child(Placement {inner:entity.into_any_element(),owner:cx.entity().downgrade(),locate}).into_any_element())
    }

    pub(crate) fn document_rect(&self)->Option<[f32;4]> { self.placed }
    pub(crate) fn capture_surface(&self, cx: &App) -> Option<crate::retained_site_preview::CapturedSurface> {
        if !self.shown || self.closing || self.placed.is_none() { return None; }
        self.preview.as_ref()?.capture_surface(cx)
    }
    pub fn active(&self) -> bool {
        self.owner.is_some() || self.ticket.is_some() || self.preview.is_some()
    }
    #[cfg(not(feature = "standalone"))]
    pub fn open(
        &mut self,
        actor: &OrdinaryCodeActor,
        owner: Owner,
    ) -> Result<(), musebench_bridge::HostError> {
        self.open_with(owner, |o| actor.sites_preview_prepare(o.0.clone(),o.1.clone(),o.2.clone()))
    }
    pub(crate) fn open_with(
        &mut self, owner: Owner,
        prepare: impl FnOnce(&Owner) -> Result<SitesPreviewTicket, musebench_bridge::HostError>,
    ) -> Result<(), musebench_bridge::HostError> {
        if self.active() {
            return Err(musebench_bridge::HostError::Rejected);
        }
        let ticket = prepare(&owner)?;
        self.return_to_editor = None;
        self.owner = Some(owner);
        self.ticket = Some(ticket);
        self.closing = false;
        self.retirement_hidden = false;
        self.parent_close = false;
        self.completed_message = None;
        self.choosing = false;
        self.show_events = false;
        self.event_revision = 0;
        self.page_search = None;
        self.page_query.clear();
        self.page_offset = 0;
        self.page_focus = None;
        self.page_epoch = Arc::new(());
        self.measured = None;
        self.message = "Preparing the saved site preview…".into();
        Ok(())
    }
    // Retain the same controller after an uncertain Close. Only the explicit
    // retry control may retry it; ordinary polling must not silently do so.
    fn retry_uncertain_cleanup(&mut self) {
        if self.closing {
            if let Some(preview) = self.preview.as_mut().filter(|p| p.cleanup_unknown()) {
                let _ = preview.retry_cleanup();
                if !preview.cleanup_unknown() {
                    self.message = "Closing site preview…".into();
                }
            }
        }
    }
    pub fn request_close(&mut self, parent: bool, cx: &mut App) {
        self.return_to_editor = None;
        self.parent_close |= parent;
        self.closing = true;
        if let Some(preview) = self.preview.as_ref() {
            let _ = preview.set_visible_checked(false, cx);
        }
        self.shown = false;
        self.placed = None;
        if self.message.is_empty()
            || self.message.starts_with("Preparing")
            || self.message.starts_with("Saved site preview")
        {
            self.message = "Closing site preview…".into();
        }
    }
    pub fn poll(
        &mut self,
        current: Option<Owner>,
        actor_stopped: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let mut changed = false;
        if self.active() && !self.closing && (actor_stopped || self.owner != current) {
            self.message = "Site selection or ownership changed; closing the preview.".into();
            self.request_close(false, cx);
            changed = true;
        }
        if let Some(ticket) = self.ticket.take() {
            if let Some(result) = ticket.poll() {
                changed = true;
                if !self.closing {
                    match result {
                        Ok(prepared)
                            if self.owner.as_ref().is_some_and(|o| {
                                o.0 == prepared.item
                                    && o.1 == prepared.revision
                                    && o.2 == prepared.draft_hash
                            }) =>
                        {
                            match SitePreview::begin(prepared.spec) {
                                Ok(preview) => {
                                    self.page_search = Some(cx.new(|cx| InputState::new(window,cx)
                                        .placeholder("Find saved pages")
                                        .validate(|s,_|s.encode_utf16().count() <= 512 && !s.chars().any(char::is_control))));
                                    self.preview = Some(preview);
                                    self.message = "Opening saved site preview…".into();
                                }
                                Err(_) => {
                                    self.message = "Saved site preview could not start.".into();
                                    self.closing = true;
                                }
                            }
                        }
                        _ => {
                            self.message = "Saved site preview could not be verified.".into();
                            self.closing = true;
                        }
                    }
                }
            } else {
                self.ticket = Some(ticket);
            }
        }
        if let Some(preview) = self.preview.as_mut() {
            if !self.closing && !preview.owner_live() {
                self.message = "Site preview ownership ended; closing the preview.".into();
                self.closing = true;
                changed = true;
            }
            if !self.closing {
                let before = preview.entity().is_some();
                preview.poll(window, cx);
                let ready = preview.entity().is_some();
                if ready && !before {
                    self.message = controls::READY.into();
                    changed = true;
                }
                if ready {
                    if let Some((revision,_,_))=preview.site_event_snapshot() {
                        if revision != self.event_revision { self.event_revision=revision; changed=true; }
                    }
                    if preview.refresh_site_page() {
                        // Retire any page-finder callback captured before the
                        // observed navigation changed the selected page.
                        self.page_epoch = Arc::new(());
                        changed = true;
                    }
                    let measured = self.placed.map(|r| r[2].round() as u32);
                    changed |= measured != self.measured;
                    self.measured = measured;
                }
                if preview.failed() {
                    self.message = "Saved site preview failed; closing it safely.".into();
                    self.closing = true;
                    changed = true;
                }
            }
            if self.closing {
                if preview.revoke() {
                    self.preview = None;
                    changed = true;
                } else if preview.cleanup_unknown() {
                    // Poll callers repaint only when this returns changed. Make
                    // the uncertainty visible even if revoke made no progress.
                    changed |= set_cleanup_unknown(&mut self.message);
                }
            }
        }
        if self.closing && self.ticket.is_none() && self.preview.is_none() {
            self.owner = None;
            self.show_events = false;
            self.event_revision = 0;
            self.page_search = None;
            self.page_query.clear();
            self.page_offset = 0;
            self.page_focus = None;
            self.page_epoch = Arc::new(());
            self.closing = false;
            self.shown = false;
            self.placed = None;
            self.completed_message = Some(self.message.clone());
            changed = true;
        }
        changed
    }
    pub fn entity(&self) -> Option<Entity<gpui_webview::WebView>> {
        self.preview.as_ref()?.entity()
    }
    fn place(
        &mut self,
        bounds: Bounds<Pixels>,
        clip: Bounds<Pixels>,
        viewport: [f32; 2],
        cx: &mut App,
    ) {
        let Some(preview) = self.preview.as_ref() else {
            return;
        };
        let rect = [
            f32::from(bounds.origin.x),
            f32::from(bounds.origin.y),
            f32::from(bounds.size.width),
            f32::from(bounds.size.height),
        ];
        let fits = rect.iter().all(|v| v.is_finite())
            && rect[2] > 0.
            && rect[3] > 0.
            && bounds.intersect(&clip) == bounds
            && viewport.iter().all(|v| v.is_finite() && *v > 0.)
            && rect[0] >= 0.
            && rect[1] >= 0.
            && rect[0] + rect[2] <= viewport[0]
            && rect[1] + rect[3] <= viewport[1];
        if !fits || self.closing || !preview.owner_live() {
            if self.shown && preview.set_visible_checked(false, cx).is_err() {
                self.message = "Site preview visibility is unconfirmed.".into();
                self.closing = true;
            }
            self.shown = false;
            self.placed = None;
            return;
        }
        let Some(entity) = preview.entity() else {
            return;
        };
        if self.placed != Some(rect) || !self.shown {
            let ok = entity
                .read(cx)
                .set_bounds(wry::Rect {
                    position: wry::dpi::LogicalPosition::new(
                        f64::from(rect[0]),
                        f64::from(rect[1]),
                    )
                    .into(),
                    size: wry::dpi::LogicalSize::new(f64::from(rect[2]), f64::from(rect[3])).into(),
                })
                .is_ok()
                && preview.set_visible_checked(true, cx).is_ok();
            if ok {
                self.shown = true;
                self.placed = Some(rect);
            } else {
                let _ = preview.set_visible_checked(false, cx);
                self.shown = false;
                self.placed = None;
                self.message = "Site preview placement failed; closing it safely.".into();
                self.closing = true;
            }
        }
    }
}
pub(crate) trait PreviewHost: Sized + 'static {
    fn can_return_to_editor(&self) -> bool { false }
    fn sites_preview_ui(&self) -> &SitesPreviewUi;
    fn sites_preview_ui_mut(&mut self) -> &mut SitesPreviewUi;
}
#[cfg(not(feature = "standalone"))]
impl PreviewHost for OrdinaryCodeView {
    fn sites_preview_ui(&self) -> &SitesPreviewUi { &self.sites_preview }
    fn sites_preview_ui_mut(&mut self) -> &mut SitesPreviewUi { &mut self.sites_preview }
}
pub(crate) fn surface<T: PreviewHost>(this: &T, cx: &mut Context<T>) -> Stateful<Div> {
    controls::render(this, cx)
}
struct Placement<T: 'static> {
    locate: fn(&mut T)->Option<&mut SitesPreviewUi>,
    pub inner: AnyElement,
    pub owner: WeakEntity<T>,
}
impl<T: 'static> IntoElement for Placement<T> {
    type Element = Self;
    fn into_element(self) -> Self {
        self
    }
}
impl<T: 'static> Element for Placement<T> {
    type RequestLayoutState = ();
    type PrepaintState = ();
    fn id(&self) -> Option<ElementId> {
        None
    }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }
    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.inner.request_layout(window, cx), ())
    }
    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.inner.prepaint(window, cx);
    }
    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.inner.paint(window, cx);
        let clip = window.content_mask().bounds;
        let size = window.viewport_size();
        let viewport = [f32::from(size.width), f32::from(size.height)];
        let _ = self.owner.update(cx, |this, cx| {
            if let Some(ui)=(self.locate)(this){ui.place(bounds,clip,viewport,cx)}
        });
    }
}
