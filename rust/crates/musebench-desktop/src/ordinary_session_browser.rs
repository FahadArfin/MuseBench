//! One user-operated, InPrivate WebView2 controller per active chat.
//! A visited site never gets a native message channel or Personal's cookies.
use super::*;
use gpui_kit::component::{input::{Input,InputEvent,InputState}};
#[path="ordinary_session_browser_security.rs"]
mod security;
#[path="ordinary_session_browser_notes.rs"]
mod notes;
#[path="ordinary_session_browser_review.rs"]
mod review;
#[path="ordinary_session_browser_geometry.rs"]
pub(super) mod geometry;

struct Starting {
    since: Instant,
    task: InitializationTask<(wry::WebView,wry::WebContext),BrowserError,Lease>,
}
#[derive(Default)]
pub(in crate::ordinary_startup_view) struct SessionBrowser {
    owner: Option<Selection>,
    hidden: bool,
    restoring: bool,
    restore_deadline: Option<Instant>,
    placement: Option<(Option<geometry::Target>, Instant)>,
    visible_target: Option<geometry::Target>,
    controls: Rc<()>,
    consent: Rc<()>,
    focus_scope: Option<FocusHandle>,
    requests_enabled: bool,
    input_enabled: bool,
    elements: Option<review::Elements>,
    request: Option<review::Review>,
    field: Option<(Entity<InputState>,Subscription)>,
    status: Rc<RefCell<security::Status>>,
    storage: Option<Arc<PersonalPartition>>,
    web: Option<Entity<gpui_webview::WebView>>,
    context: Option<wry::WebContext>,
    creating: Option<Starting>,
    preparing: bool,
    initial: Option<(String,Instant)>,
    polling: bool,
    closing: bool,
    drain: BrowserDrain,
    message: String,
    epoch: u64,
    shown_url: String,
    external_review: Option<Rc<(u64, String)>>,
    size: usize,
    notes: notes::Notes,
}
impl SessionBrowser {
    fn active(&self)->bool {self.owner.is_some() && !self.hidden}
    fn retained(&self)->bool {self.owner.is_some() && self.hidden}

    // The owner is checked by the host against the current saved chat before
    // calling either transition. Retain only a settled, protected document.
    fn settled_document(&self,cx:&App)->bool {
        if self.owner.as_ref().and_then(|owner|owner.task_id.as_ref()).is_none()
            || self.closing || self.preparing || self.creating.is_some() || self.initial.is_some()
            || self.storage.is_none() || self.context.is_none() || self.field.is_none()
            || self.notes.editing() || self.request.is_some() {return false;}
        let Some(view)=&self.web else{return false};
        let url={
            let status=self.status.borrow();
            if !status.ready() || status.failed || status.loading || status.epoch!=self.epoch
                || status.url!=self.shown_url || security::web_url(&status.url,4096).is_none() {return false;}
            status.url.clone()
        };
        security::current_source(&view.read(cx).raw().webview()).ok().as_ref()==Some(&url)
    }

    // Called from the GPUI UI entity. The borrowed view owns the controller
    // throughout these synchronous COM calls. ParentWindow and GetFocus return
    // borrowed HWNDs, never owned handles. Check the child before querying
    // visibility and do not retain either handle across a frame or callback.
    fn hidden_native(&self,cx:&App)->bool {
        use windows::Win32::{Foundation::HWND,UI::WindowsAndMessaging::{IsChild,IsWindow,IsWindowVisible}};
        #[link(name="user32")]
        unsafe extern "system" {fn GetFocus()->isize;}
        let Some(view)=&self.web else{return false};
        let native=view.read(cx);
        let controller=native.raw().controller();
        let mut shown=windows::core::BOOL::default();
        let mut child=HWND::default();
        if native.visible() || unsafe{controller.IsVisible(&mut shown)}.is_err() || shown.as_bool()
            || unsafe{controller.ParentWindow(&mut child)}.is_err() || child.is_invalid()
            || !unsafe{IsWindow(Some(child))}.as_bool() || unsafe{IsWindowVisible(child)}.as_bool() {return false;}
        // Wry's child HWND is the controller parent. Check that neither that
        // child nor any descendant still owns keyboard focus after hiding.
        let focus=HWND(unsafe{GetFocus()} as *mut std::ffi::c_void);
        focus.is_invalid() || (focus!=child && !unsafe{IsChild(child,focus)}.as_bool())
    }

    fn revoke_input_consent(&mut self) {
        self.consent=Rc::new(());
        self.input_enabled=false;
        self.elements=None;
        if let Some(ticket)=self.status.borrow_mut().elements_live.take().and_then(|ticket|ticket.upgrade()) {
            ticket.store(false,std::sync::atomic::Ordering::Release);
        }
    }

    fn revoke_request_consent(&mut self) {
        self.requests_enabled=false;
        self.revoke_input_consent();
    }

    fn revoke_browser_controls(&mut self) {
        self.controls=Rc::new(());
        self.revoke_request_consent();
        self.external_review=None;
        self.notes.reset();
        if let Some(ticket)=self.status.borrow_mut().notes_live.take().and_then(|ticket|ticket.upgrade()) {
            ticket.store(false,std::sync::atomic::Ordering::Release);
        }
    }

    fn close_unverified(&mut self,cx:&App)->bool {
        self.message="Browser closed because its private visibility or document could not be verified.".into();
        self.close(cx);
        false
    }

    fn hide_for_chat(&mut self,cx:&App)->bool {
        if !self.active() || self.restoring || !self.settled_document(cx) {return false;}
        self.revoke_browser_controls();
        let hidden=self.web.as_ref().is_some_and(|view|view.read(cx).set_visible(false).is_ok());
        if !hidden || !self.hidden_native(cx) || !self.settled_document(cx) {
            return self.close_unverified(cx);
        }
        self.hidden=true;
        self.placement=None;
        self.visible_target=None;
        self.message.clear();
        true
    }

    // The caller mounts the owning browser panel first. Keep native visibility
    // disabled until a subsequent, owner-checked frame can expose it.
    fn restore_for_chat(&mut self,cx:&App)->bool {
        if !self.retained() || self.closing {return false;}
        if !self.hidden_native(cx) || !self.settled_document(cx) {
            return self.close_unverified(cx);
        }
        self.revoke_browser_controls();
        self.hidden=false;
        self.restoring=true;
        self.restore_deadline=Some(Instant::now()+geometry::PLACEMENT_BUDGET);
        true
    }

    // The UI entity retains the view and controller during the synchronous
    // visibility checks. A failed check closes the browser and retains its
    // partition until the drain settles. No HWND is stored by this transition.
    fn finish_restore(&mut self,target:geometry::Target,cx:&App)->bool {
        if !self.active() || !self.restoring {return false;}
        if !self.hidden_native(cx) || !self.settled_document(cx) {
            return self.close_unverified(cx);
        }
        let shown=self.web.as_ref().is_some_and(|view|{
            let native=view.read(cx);
            let mut shown=windows::core::BOOL::default();
            target.matches(native) && native.set_visible(true).is_ok() && native.visible()
                && unsafe{native.raw().controller().IsVisible(&mut shown)}.is_ok() && shown.as_bool()
                && target.matches(native) && target.shown(native)
        });
        if !shown {return self.close_unverified(cx);}
        // Showing the existing controller does not request focus or replay a
        // navigation. User input requires fresh, visible controls.
        self.restoring=false;
        self.restore_deadline=None;
        self.message.clear();
        true
    }

    fn begin(&mut self, profile:Arc<OrdinaryProfile>, window:&Window)->Result<(),BrowserError> {
        let storage=self.storage.clone().ok_or("Missing chat storage")?;
        let path=std::fs::canonicalize(&storage.path)?;
        if path!=storage.path || std::env::vars_os().any(|(k,_)|k.to_string_lossy()
            .to_ascii_uppercase().starts_with("WEBVIEW2_")) {return Err("WebView storage unavailable".into());}
        profile.revalidate()?;
        let parent=Parent(HasWindowHandle::window_handle(window)?.as_raw());
        let lease=WebViewInitializationLease::new(Rc::new((profile,storage)));
        let native=lease.clone();
        let task=InitializationTask::new(async move {
            let mut context=wry::WebContext::new(Some(path));
            let web=wry::WebViewBuilder::new_with_web_context(&mut context)
                .without_host_ipc().with_initialization_lease(native).with_incognito(true)
                .with_visible(false).with_focused(false).with_devtools(false).with_clipboard(false)
                .build_as_child_async(&parent).await?;
            Ok((web,context))
        },Lease(lease));
        self.creating=Some(Starting{since:Instant::now(),task});
        self.message="Opening a private browser for this chat…".into();
        Ok(())
    }

    fn adopt(&mut self,profile:&OrdinaryProfile,raw:wry::WebView,context:wry::WebContext,w:&mut Window,cx:&mut App)
        ->Result<(),BrowserError>{
        profile.revalidate()?;
        let folder=&self.storage.as_ref().ok_or("Missing chat partition")?.path;
        security::secure(&raw,folder,self.status.clone())?;
        let view=gpui_webview::WebView::new(raw,w,cx);
        self.web=Some(cx.new(|_|view));
        self.context=Some(context);
        if let Some((_,since))=&mut self.initial {*since=Instant::now();}
        Ok(())
    }
    // The UI entity keeps the view and context alive through Close. Hiding is
    // best effort: Close is still required if hiding fails. On Close failure
    // retain both objects and retry during cleanup. On success the drain owns
    // the exit observation before the partition can be reused.
    fn close(&mut self,cx:&App)->bool {
        if self.field.is_some() { self.revoke_browser_controls(); }
        self.closing=true;
        self.restoring=false;
        self.restore_deadline=None;
        self.placement=None;
        self.visible_target=None;
        if let Some(review) = self.request.take() { review.cancel(); }
        self.status.borrow_mut().closed=true;
        self.initial=None;
        self.notes.reset();
        self.field=None;
        self.focus_scope=None;
        self.external_review=None;
        self.shown_url.clear();
        if let Some(c)=&mut self.creating {c.task.cancel();}
        if let Some(view)=self.web.as_ref() {
            if self.drain.deadline.is_none() {self.drain.bind_views(std::iter::once(view),cx);}
            let native=view.read(cx);
            let _=native.set_visible(false);
            if unsafe{native.raw().controller().Close()}.is_err() {
                self.message="Windows could not confirm browser closure.".into();
                return false;
            }
            self.web=None;
            self.context=None;
        }
        let waiting = self.drain.waiting();
        if waiting && self.drain.delayed() {
            self.message="Windows has not confirmed that the chat browser process exited. Waiting for cleanup before reusing this partition.".into();
        }
        if self.preparing || self.creating.as_ref().is_some_and(|c|c.task.close_state()!=CleanupState::Settled)
            || waiting {return false;}
        self.drain.reset_settled();
        self.creating=None;
        self.storage=None;
        self.closing=false;
        self.hidden=false;
        self.owner=None;
        true
    }
    // Run on the UI update thread. The view is borrowed only for the
    // synchronous Navigate call; its HSTRING stays alive through that call.
    // The controller remains owned by the view until close and drain.
    fn tick(&mut self, profile:&OrdinaryProfile,w:&mut Window,cx:&mut App)->bool {
        if self.closing {
            let previous = self.message.clone();
            return self.close(cx) || self.message != previous;
        }
        if self.restore_deadline.is_some_and(|until|Instant::now()>=until)
            || self.placement.as_ref().is_some_and(|(_,until)|Instant::now()>=*until) {
            self.close_unverified(cx);
            return true;
        }
        if self.hidden || self.restoring {
            if profile.revalidate().is_err() || !self.hidden_native(cx) || !self.settled_document(cx) {
                self.close_unverified(cx);
                return true;
            }
            // Do not update editor fields, expose the native child, or request
            // another GPUI frame because a retained page changed its title.
            self.status.borrow_mut().changed=false;
            return false;
        }
        if let Some(mut pending)=self.creating.take() {
            let since=pending.since;
            match pending.task.poll(||since.elapsed().as_millis() as u64,false) {
                InitializationPoll::Pending=>{self.creating=Some(pending);return false;}
                InitializationPoll::Ready((raw,context))=>{
                    if self.adopt(profile,raw,context,w,cx).is_err() {
                        pending.task.reject_ready();
                        self.message="Windows could not establish a private browser session.".into();
                        self.initial=None;
                    }
                }
                _=>{
                    self.initial=None;
                    self.message="Browser setup was interrupted. Return to the chat before trying again.".into();
                }
            }
            if self.web.is_none() && pending.task.close_state()!=CleanupState::Settled {
                self.creating=Some(pending);
            }
            return true;
        }
        let Some(view)=&self.web else {return false};
        let (ready,failed,closed,epoch,url,mut changed)={
            let mut s=self.status.borrow_mut();
            (s.ready(),s.failed,s.closed,s.epoch,s.url.clone(),std::mem::take(&mut s.changed))
        };
        if closed || failed && !ready || self.initial.as_ref().is_some_and(|(_,since)|since.elapsed()>Duration::from_secs(10)) {
            self.closing=true;
            self.message="Browser closed because its private session could not be verified.".into();
            return true;
        }
        if !ready {return changed;}
        let native=view.read(cx);
        if let Some((target,_))=self.initial.take() {
            if profile.revalidate().is_err()
                || unsafe {native.raw().webview().Navigate(&HSTRING::from(&target))}.is_err() {
                self.closing=true;
                self.message="The browser could not open that address.".into();
                return true;
            }
            self.message.clear();
            changed=true;
        }
        if self.epoch!=epoch {
            self.external_review=None;
            self.epoch=epoch;
            if self.notes.editing() {
                if self.notes.preserve_after_navigation() {
                    self.message="The page changed. These notes cannot be added to the draft. Copy their text before discarding and capturing the page again.".into();
                } else {
                    self.message="The page changed. Select the area again before adding a note.".into();
                }
            }
            changed=true;
        }
        if url!=self.shown_url && !url.is_empty() && url!="about:blank" {
            if let Some((field,_))=&self.field {
                if !field.read(cx).focus_handle(cx).is_focused(w) {
                    field.update(cx,|input,cx|input.set_value(url.clone(),w,cx));
                }
            }
            self.shown_url=url;
            changed=true;
        }
        changed
    }
}

include!("ordinary_session_browser_controls.rs");
