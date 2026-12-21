//! Isolated, unprivileged Meta checkout windows. No renderer/native IPC or DOM reads.
use super::ProfilePartition;
use crate::accessibility::DirectButtonActivation;
use gpui_kit::{component::button::Button, *};
use musebench_platform::ordinary_profile::OrdinaryProfile;
use raw_window_handle::{HandleError, HasWindowHandle, RawWindowHandle, WindowHandle as RawHandle};
use std::{
    cell::RefCell,
    collections::BTreeMap,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use windows::core::{Interface, HSTRING};
use wry::{WebViewBuilderExtWindows, WebViewExtWindows, WebViewInitializationLease};
#[path = "billing_browser_policy.rs"]
mod policy;
pub(crate) use policy::Destination;
#[path = "editor_initialization.rs"]
mod initialization;
#[path = "billing_browser_security.rs"]
mod security;
#[path = "billing_reader.rs"]
mod reader;
pub(crate) use reader::BillingObservation;
use initialization::{CleanupState, InitializationCleanup, InitializationPoll, InitializationTask};
type BrowserError = Box<dyn std::error::Error>;

struct Parent(RawWindowHandle);
impl HasWindowHandle for Parent {
    fn window_handle(&self) -> Result<RawHandle<'_>, HandleError> {
        // GPUI supplies the Win32 parent on the foreground window thread. The
        // borrowed handle is tied to Parent; the initializer owns Parent while
        // using it. The close guard waits for local lease settlement before
        // removing the window. Unexpected native window destruction is outside
        // this Rust lifetime guarantee and requires native teardown verification.
        Ok(unsafe { RawHandle::borrow_raw(self.0) })
    }
}
struct Lease(WebViewInitializationLease);
impl InitializationCleanup for Lease {
    fn cancel(&self) {
        self.0.cancel();
    }
    fn cleanup_state(&self) -> CleanupState {
        let s = self.0.snapshot();
        if s.locally_settled {
            CleanupState::Settled
        } else if s.abandoned_callbacks > 0
            || s.controller_close_hresult.is_some_and(|n| n < 0)
            || s.child_destroy_hresult.is_some_and(|n| n < 0)
        {
            CleanupState::Unknown
        } else {
            CleanupState::Pending
        }
    }
}
#[derive(Default)]
struct LinkValidity(std::sync::Weak<std::sync::atomic::AtomicBool>);
impl LinkValidity {
    fn revoke(&mut self) {
        if let Some(proof) = std::mem::take(&mut self.0).upgrade() {
            proof.store(false, std::sync::atomic::Ordering::Release);
        }
    }
}
impl Drop for LinkValidity {
    fn drop(&mut self) { self.revoke(); }
}
#[derive(Default)]
struct PageState {
    link: LinkValidity,
    closed: bool,
    close_requested: bool,
    changed: bool,
    navigation: u64,
    notice: &'static str,
    host: String,
    reader_enabled: bool,
    reading: bool,
    reader_tracking_lost: bool,
    reader_frames: usize,
    reader_loading_frames: BTreeMap<u32,u64>,
    loading: bool,
    hide_requested: bool,
    reader_committed: bool,
    revision: u64,
    #[cfg(test)]
    blocked_navigations: u64,
}
fn reader_reload_failed(page: &mut PageState) {
    // A failed refresh must not leave the old page eligible for new observations.
    page.reader_committed = false;
    page.notice = "Meta billing could not refresh. Close and reopen the reader to try again.";
    page.changed = true;
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn failed_reader_reload_invalidates_previously_committed_page() {
    let mut page = PageState::default();
    page.reader_committed = true;
    reader_reload_failed(&mut page);
    assert!(!page.reader_committed);
    assert!(page.changed);
    assert!(page.notice.contains("could not refresh"));
}

#[derive(Clone)]
enum Routes {
    Official,
    #[cfg(test)]
    Fixture(String),
    #[cfg(test)] ReaderFixture { top:String, embedded:String },
}
impl Routes {
    fn allows(&self, url: &str) -> bool {
        match self {
            Self::Official => policy::allowed(url),
            #[cfg(test)]
            Self::ReaderFixture{top,embedded} => [top,embedded].iter().any(|o|url.strip_prefix(o.as_str()).is_some_and(|s|s.starts_with('/') && !s.contains('\\') && !s.chars().any(char::is_control))),
            #[cfg(test)]
            Self::Fixture(origin) => url.strip_prefix(origin).is_some_and(|tail| {
                tail.starts_with('/') && !tail.contains('\\') && !tail.chars().any(char::is_control)
            }),
        }
    }
    fn resource(&self, url: &str) -> bool {
        match self {
            Self::Official => musebench_core::personal_browser::allows_resource(url),
            #[cfg(test)]
            Self::Fixture(_) | Self::ReaderFixture{..} => self.allows(url),
        }
    }
    fn target(&self, destination: Destination) -> String {
        match self {
            Self::Official => destination.url().to_owned(),
            #[cfg(test)]
            Self::ReaderFixture{top,..} => format!("{top}/{}", if destination==Destination::Reader {"billing"} else {"checkout"}),
            #[cfg(test)]
            Self::Fixture(origin) => format!(
                "{origin}/{}",
                match destination {
                    Destination::Reader => "billing",
                    Destination::Subscriptions => "subscriptions",
                    Destination::ApiBilling => "apiBilling",
                    Destination::ApiKeys => "apiKeys",
                    Destination::PlanDetails => "planDetails",
                }
            ),
        }
    }
}
type StorageResult = Result<Arc<ProfilePartition>, String>;
struct Session {
    browsers: BTreeMap<u32,std::os::windows::io::OwnedHandle>,
    link: LinkValidity,
    profile: Arc<OrdinaryProfile>,
    storage: Option<StorageResult>,
    preparing: Option<async_channel::Receiver<StorageResult>>,
    environment: Option<ICoreWebView2Environment>,
    closing: bool,
    routes: Routes,
}
impl Session {
    // Controller closure can precede the actual browser process exit.
    fn retain_browser(&mut self, web: &ICoreWebView2) -> Result<(), BrowserError> {
        use std::os::windows::io::{FromRawHandle, OwnedHandle};
        use windows::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE};
        let mut pid = 0;
        unsafe { web.BrowserProcessId(&mut pid)?; }
        if pid == 0 { return Err("Billing browser identity unavailable".into()); }
        let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE,false,pid)? };
        let held = unsafe { OwnedHandle::from_raw_handle(handle.0) };
        let mut confirmed = 0;
        unsafe { web.BrowserProcessId(&mut confirmed)?; }
        if confirmed != pid { return Err("Billing browser changed during startup".into()); }
        self.browsers.insert(pid,held);
        Ok(())
    }
    fn browsers_exited(&mut self) -> bool {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::{Foundation::{HANDLE,WAIT_OBJECT_0},System::Threading::WaitForSingleObject};
        self.browsers.retain(|_,p| unsafe { WaitForSingleObject(HANDLE(p.as_raw_handle()),0) } != WAIT_OBJECT_0);
        self.browsers.is_empty()
    }
    fn poll_storage(&mut self) {
        if let Some(receiver) = &self.preparing {
            match receiver.try_recv() {
                Ok(result) => {
                    self.storage = Some(result);
                    self.preparing = None;
                }
                Err(async_channel::TryRecvError::Closed) => {
                    self.storage = Some(Err("Billing storage preparation ended early.".into()));
                    self.preparing = None;
                }
                Err(async_channel::TryRecvError::Empty) => (),
            }
        }
    }
}

/// Retain in the ordinary parent. One reusable window per destination; no second
/// directory walk of an already-running Chromium partition. The parent's close
/// guard must repeat close_all until true before releasing the ordinary profile.
pub(crate) struct BillingWindows {
    session: Rc<RefCell<Session>>,
    windows: BTreeMap<Destination, (AnyWindowHandle, Entity<CheckoutWindow>)>,
}
impl BillingWindows {
    pub(crate) fn new(profile: Arc<OrdinaryProfile>) -> Self {
        Self {
            session: Rc::new(RefCell::new(Session {
                browsers: BTreeMap::new(),
                link: LinkValidity::default(),
                profile,
                storage: None,
                preparing: None,
                environment: None,
                closing: false,
                routes: Routes::Official,
            })),
            windows: BTreeMap::new(),
        }
    }
    pub(crate) fn open(&mut self, destination: Destination, cx: &mut App) -> Result<(), String> {
        if self.session.borrow().closing {
            return Err("Billing windows are closing.".into());
        }
        if let Some((handle, entity)) = self.windows.get(&destination) {
            let entity = entity.clone();
            if let Ok(result) = handle.update(cx, |_, window, cx| {
                entity.update(cx, |view, _| {
                    if view.closing {
                        return Err("This checkout is closing. Wait before reopening.".into());
                    }
                    if destination == Destination::Reader { reader::set_visible(window, true); }
                    window.activate_window();
                    Ok(())
                })
            }) {
                return result;
            }
            if !entity.update(cx, |view, cx| view.request_close(cx)) {
                return Err("The previous checkout closure is still unconfirmed.".into());
            }
            self.windows.remove(&destination);
        }
        // No environment overrides may redirect the billing-only storage or add
        // remote debugging/features. Match the existing Personal WebView fence.
        if std::env::vars_os().any(|(key, _)| {
            key.to_string_lossy()
                .to_ascii_uppercase()
                .starts_with("WEBVIEW2_")
        }) {
            return Err("A WebView2 environment override prevents isolated checkout.".into());
        }
        {
            let mut session = self.session.borrow_mut();
            if session.storage.is_none() && session.preparing.is_none() {
                let profile = session.profile.clone();
                let (tx, rx) = async_channel::bounded(1);
                session.preparing = Some(rx);
                cx.background_executor()
                    .spawn(async move {
                        let result = ProfilePartition::for_billing(&profile)
                            .map(Arc::new)
                            .map_err(|_| {
                                "The isolated billing profile could not be verified.".into()
                            });
                        let _ = tx.try_send(result);
                    })
                    .detach();
            }
        }
        let session = self.session.clone();
        let options = WindowOptions {
            titlebar: Some(TitlebarOptions {
                title: Some(destination.title().into()),
                ..Default::default()
            }),
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(1080.), px(850.)),
                cx,
            ))),
            ..Default::default()
        };
        let (handle, entity) = gpui_kit::open_window(options, cx, move |window, cx| {
            cx.new(|cx| CheckoutWindow::new(destination, session, window, cx))
        })
        .map_err(|_| "The Meta checkout window could not open.".to_owned())?;
        self.windows.insert(destination, (handle, entity));
        Ok(())
    }
    /// False means native closure/preparation is pending or unconfirmed, not success.
    pub(crate) fn close_all(&mut self, cx: &mut App) -> bool {
        {
            let mut s = self.session.borrow_mut();
            s.link.revoke();
            s.closing = true;
            s.poll_storage();
        }
        self.windows.retain(|_, (handle, entity)| {
            let entity = entity.clone();
            match handle.update(cx, |_, window, cx| {
                entity.update(cx, |view, cx| {
                    if view.request_close(cx) {
                        window.remove_window();
                        true
                    } else {
                        false
                    }
                })
            }) {
                Ok(true) => false,
                // A missing HWND alone is not a native-controller cleanup receipt.
                Err(_) => !entity.update(cx, |view, cx| view.request_close(cx)),
                Ok(false) => true,
            }
        });
        let mut session = self.session.borrow_mut();
        let done = self.windows.is_empty() && session.preparing.is_none();
        if !done { return false; }
        session.environment = None;
        if !session.browsers_exited() { return false; }
        session.storage = None;
        true
    }
}
impl Drop for BillingWindows {
    fn drop(&mut self) {
        // Child timers observe this even if the parent entity is lost unexpectedly.
        // Dropping the owner alone is deliberately not a positive cleanup receipt.
        let mut session = self.session.borrow_mut();
        session.link.revoke();
        session.closing = true;
    }
}

struct Creating {
    started: Instant,
    task: InitializationTask<(wry::WebView, wry::WebContext), BrowserError, Lease>,
}
pub(crate) struct CheckoutWindow {
    destination: Destination,
    next_reader_reload: Instant,
    session: Rc<RefCell<Session>>,
    creating: Option<Creating>,
    view: Option<Entity<gpui_webview::WebView>>,
    context: Option<wry::WebContext>,
    native_lease: Option<WebViewInitializationLease>,
    page: Rc<RefCell<PageState>>,
    started: bool,
    closing: bool,
    message: &'static str,
}
impl CheckoutWindow {
    fn new(
        destination: Destination,
        session: Rc<RefCell<Session>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |window, cx| {
            weak.update(cx, |view, cx| {
                if view.destination == Destination::Reader && !view.session.borrow().closing && reader::set_visible(window,false) { return false; }
                view.request_close(cx)
            })
                .unwrap_or(false)
        });
        cx.spawn_in(window, async move |view, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(16))
                .await;
            if view
                .update_in(cx, |this, window, cx| {
                    this.tick(window, cx);
                    if this.closing && this.request_close(cx) {
                        window.remove_window();
                        return false;
                    }
                    true
                })
                .unwrap_or(false)
                == false
            {
                break;
            }
        })
        .detach();
        Self {
            next_reader_reload: Instant::now() + Duration::from_secs(300),
            destination,
            session,
            creating: None,
            view: None,
            context: None,
            native_lease: None,
            page: Rc::new(RefCell::new(PageState::default())),
            started: false,
            closing: false,
            message: "Preparing isolated Meta checkout…",
        }
    }
    fn begin(
        &mut self,
        storage: Arc<ProfilePartition>,
        window: &Window,
    ) -> Result<(), BrowserError> {
        let session = self.session.borrow();
        session.profile.revalidate()?;
        let runtime = runtime_path(&storage.path)?;
        if std::fs::canonicalize(&runtime)? != storage.path {
            return Err("Billing storage changed".into());
        }
        let parent = Parent(HasWindowHandle::window_handle(window)?.as_raw());
        let lease = WebViewInitializationLease::new(Rc::new((session.profile.clone(), storage)));
        let native = lease.clone();
        self.native_lease = Some(lease.clone());
        let environment = session.environment.clone();
        self.creating = Some(Creating {
            started: Instant::now(),
            task: InitializationTask::new(
                async move {
                    let mut context = wry::WebContext::new(Some(runtime));
                    let mut builder = wry::WebViewBuilder::new_with_web_context(&mut context)
                        .without_host_ipc()
                        .with_initialization_lease(native)
                        .with_visible(false)
                        .with_focused(false)
                        .with_devtools(false)
                        .with_clipboard(false);
                    if let Some(environment) = environment {
                        builder = builder.with_environment(environment);
                    }
                    let raw = builder.build_as_child_async(&parent).await?;
                    Ok((raw, context))
                },
                Lease(lease),
            ),
        });
        Ok(())
    }
    fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.session.borrow_mut().poll_storage();
        if self.session.borrow().closing || self.page.borrow().close_requested {
            self.closing = true;
        }
        if !self.started && !self.closing {
            let result = self.session.borrow().storage.clone();
            if let Some(result) = result {
                self.started = true;
                match result {
                    Ok(storage) => if self.begin(storage, window).is_err() { self.message = "Isolated Meta checkout could not initialize. Use Open in browser to continue."; },
                    Err(_) => self.message = "The isolated billing profile could not be verified. Use Open in browser to continue.",
                }
                cx.notify();
            }
        }
        if let Some(mut creating) = self.creating.take() {
            match creating.task.poll(
                || creating.started.elapsed().as_millis() as u64,
                self.closing,
            ) {
                InitializationPoll::Pending => self.creating = Some(creating),
                InitializationPoll::Ready((raw, context)) => {
                    // Foreground GPUI task: raw and context move into the view
                    // together only after profile and security checks. On error
                    // cancel the lease before releasing either native owner.
                    let result: Result<(), BrowserError> = (|| {
                        let s = self.session.borrow();
                        s.profile.revalidate()?;
                        let storage = s
                            .storage
                            .as_ref()
                            .ok_or("Billing storage missing")?
                            .as_ref()
                            .map_err(|_| "Billing storage unavailable")?;
                        security::secure(&raw, &storage.path, self.page.clone(), s.routes.clone(), self.destination)?;
                        if self.destination == Destination::Reader {
                            reader::install(&raw.webview(), self.page.clone())?;
                        }
                        let target = s.routes.target(self.destination);
                        let environment =
                            unsafe { raw.webview().cast::<ICoreWebView2_2>()?.Environment()? };
                        drop(s);
                        self.session.borrow_mut().retain_browser(&raw.webview())?;
                        self.session.borrow_mut().environment = Some(environment);
                        unsafe {
                            raw.webview().Navigate(&HSTRING::from(target))?;
                        }
                        Ok(())
                    })();
                    if result.is_ok() {
                        self.view = Some(cx.new(|cx| gpui_webview::WebView::new(raw, window, cx)));
                        self.context = Some(context);
                        self.message = "Loading Meta checkout…";
                    } else {
                        // Cancel before dropping raw; callback-owned leases retain profile/storage.
                        creating.task.reject_ready();
                        drop(raw);
                        drop(context);
                        self.message = "Isolated Meta checkout could not initialize. Use Open in browser to continue.";
                        if creating.task.close_state() != CleanupState::Settled {
                            self.creating = Some(creating);
                        }
                    }
                    cx.notify();
                }
                _ => {
                    self.message = "Meta checkout did not finish opening. Close this window and use Open in browser to continue.";
                    if creating.task.close_state() != CleanupState::Settled {
                        self.creating = Some(creating);
                    }
                    cx.notify();
                }
            }
        }
        if self.destination==Destination::Reader && self.page.borrow().hide_requested {
            self.page.borrow_mut().hide_requested=false;
            reader::set_visible(window,false);
        }
        if self.destination == Destination::Reader && !self.closing && Instant::now() >= self.next_reader_reload {
            self.next_reader_reload = Instant::now() + Duration::from_secs(300);
            if !self.page.borrow().loading {
                if let Some(view) = &self.view {
                    if unsafe { view.read(cx).raw().webview().Reload() }.is_err() {
                        reader_reload_failed(&mut self.page.borrow_mut());
                    }
                }
            }
        }
        let mut page = self.page.borrow_mut();
        if page.changed {
            page.changed = false;
            if !page.host.is_empty() {
                window.set_window_title(&format!("{} · {}", self.destination.title(), page.host));
            }
            cx.notify();
        }
    }
    fn request_close(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.closing {
            self.message = "Closing Meta checkout…";
        }
        self.closing = true;
        self.page.borrow_mut().link.revoke();
        self.page.borrow_mut().closed = true;
        // Retained GPUI frames own Entity clones of the native child. Invalidate
        // the frame so actual raw/controller ownership can retire before the
        // close guard accepts the initialization lease's cleanup receipt.
        cx.notify();
        if let Some(lease) = &self.native_lease {
            lease.cancel();
        }
        if let Some(creating) = self.creating.as_mut() {
            creating.task.cancel();
        }
        if let Some(view) = &self.view {
            let view = view.read(cx);
            // Visibility is best effort during close. Controller Close below
            // supplies the actionable result and the lease gates destruction.
            let _ = view.set_visible(false);
            if unsafe { view.raw().controller().Close() }.is_err() {
                self.message = "Checkout closure could not be confirmed. Keep this window open.";
                return false;
            }
        }
        // Drop Chromium child/context before releasing the shared session/profile.
        self.view = None;
        self.context = None;
        self.creating
            .as_ref()
            .is_none_or(|creating| creating.task.close_state() == CleanupState::Settled)
            && self
                .native_lease
                .as_ref()
                .is_none_or(|lease| lease.snapshot().locally_settled)
            && self.session.borrow().preparing.is_none()
    }
}

#[cfg(all(test, debug_assertions))]
#[path = "billing_browser_private_test.rs"]
mod private_window_fixture;

fn runtime_path(path: &std::path::Path) -> Result<std::path::PathBuf, BrowserError> {
    let text = path
        .to_str()
        .ok_or("Billing storage is not a Unicode path")?;
    let normal = text.strip_prefix(r"\\?\").unwrap_or(text);
    let bytes = normal.as_bytes();
    if bytes.len() < 3 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' || bytes[2] != b'\\' {
        return Err("Billing storage requires a local absolute drive path".into());
    }
    Ok(normal.into())
}
impl Render for CheckoutWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = self.page.borrow();
        let message = if self.closing {
            self.message
        } else if page.notice.is_empty() {
            self.message
        } else {
            page.notice
        };
        let mut layout = div()
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .id("billing.checkout.status")
                    .role(Role::Status)
                    .aria_label(message)
                    .child(message),
            )
            .child(
                Button::new("billing.checkout.close")
                    .label(if self.destination==Destination::Reader {"Hide billing reader"} else {"Close checkout"})
                    .on_activate(false, cx.listener(|this, _, window, cx| {
                        if this.destination==Destination::Reader && reader::set_visible(window,false) {return;}
                        if this.request_close(cx) {
                            window.remove_window();
                        } else {
                            cx.notify();
                        }
                    })),
            );
        if let Some(view) = &self.view {
            layout = layout.child(div().flex_1().min_h_0().child(view.clone()));
        }
        layout
    }
}
