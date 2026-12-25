use super::*;
use crate::webview::PersonalPartition;
use raw_window_handle::{HandleError, HasWindowHandle, RawWindowHandle, WindowHandle};
use std::{cell::RefCell, rc::Rc};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use windows::core::{Interface, HSTRING};
use wry::{WebViewBuilderExtWindows, WebViewExtWindows, WebViewInitializationLease};
type BrowserError = Box<dyn std::error::Error>;
#[path = "editor_initialization.rs"]
mod initialization;
use initialization::{CleanupState, InitializationCleanup, InitializationPoll, InitializationTask};
#[path = "ordinary_personal_browser_security.rs"]
mod security;
use security::*;
#[path = "ordinary_personal_tool_navigation.rs"]
mod tool_navigation;
#[path = "ordinary_personal_tool_driver.rs"]
mod tool_driver;
use tool_driver::ServiceRequest;
#[path="ordinary_session_browser.rs"]
mod session;
pub(in crate::ordinary_startup_view) use session::SessionBrowser;
#[path="ordinary_personal_collection_document.rs"]
mod collection_document;
#[path="ordinary_personal_collections.rs"]
mod collections;
#[path="ordinary_personal_meta_document.rs"] mod meta_document;
#[path="ordinary_meta_rail.rs"] mod meta_rail;
#[path="ordinary_personal_meta.rs"] mod meta;
#[path="ordinary_personal_apps_document.rs"] mod apps_document;
#[path="ordinary_personal_muse_settings.rs"] mod muse_settings;
#[path="ordinary_personal_timeline.rs"] mod timeline;
#[path="ordinary_personal_profile.rs"] mod local_profile;
#[path="ordinary_personal_recovery.rs"] mod recovery;
#[path="ordinary_personal_accelerators.rs"] mod accelerators;
#[path="ordinary_personal_presentation.rs"] mod presentation;
#[path="ordinary_personal_tabs.rs"] mod live_tabs;
#[path="ordinary_personal_home.rs"] mod home;
#[path="ordinary_personal_geometry.rs"] mod personal_geometry;

// Hold a bounded set of query-only lifetime references before closing the
// controllers. Controller.Close() can return before the browser has exited.
// Five seconds is a presentation threshold, never evidence of process exit.
#[derive(Default)]
struct BrowserDrain {
    processes: Vec<std::os::windows::io::OwnedHandle>,
    deadline: Option<Instant>,
    unverifiable: bool,
}
// A failed wait is not a successful close. Keep the reference until the
// exact process is observed signaled, even after the presentation deadline.
fn retain_unsettled<T>(items: &mut Vec<T>, mut signaled: impl FnMut(&T) -> bool) {
    items.retain(|item| !signaled(item));
}
fn drain_pending(unverifiable: bool, remaining: usize) -> bool {
    unverifiable || remaining != 0
}

// Retain the controller on failure so the next cleanup attempt can retry it.
fn close_retained_tab<T>(tabs: &mut Vec<T>, index: usize, close: impl FnOnce(&T) -> bool) -> bool {
    if !close(&tabs[index]) { return false; }
    tabs.remove(index);
    true
}

fn cleanup_retry_allowed(unknown: bool, until: Option<Instant>, now: Instant, has_resources: bool) -> bool {
    unknown && until.is_some_and(|deadline| now < deadline) && has_resources
}

fn personal_admission_busy(creating: bool, unknown: bool, closing: bool) -> bool {
    creating || unknown || closing
}

impl BrowserDrain {
    const MAX_PROCESSES: usize = 32;

    fn bind(&mut self, tabs: &[Tab], cx: &App) {
        self.bind_views(tabs.iter().map(|t|&t.view),cx);
    }
    fn bind_views<'a>(&mut self, views:impl Iterator<Item=&'a Entity<gpui_webview::WebView>>, cx:&App) {
        self.bind_browsers(views.map(|view| view.read(cx).raw().webview()));
    }

    fn bind_browsers(&mut self, browsers: impl Iterator<Item = ICoreWebView2>) {
        use std::os::windows::io::{FromRawHandle, OwnedHandle};
        use windows::Win32::{Foundation::ERROR_INVALID_PARAMETER, System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE}};
        if self.deadline.is_some() { return; }
        let mut seen = std::collections::HashSet::new();
        for web in browsers {
            let mut pid = 0;
            if unsafe { web.BrowserProcessId(&mut pid) }.is_err() || pid == 0 {
                self.unverifiable = true;
                continue;
            }
            if seen.contains(&pid) { continue; }
            if seen.len() == Self::MAX_PROCESSES {
                self.unverifiable = true;
                continue;
            }
            seen.insert(pid);
            for attempt in 0..2 {
                let opened = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) }
                    .map(|handle| unsafe { OwnedHandle::from_raw_handle(handle.0) });
                let mut checked = 0;
                if unsafe { web.BrowserProcessId(&mut checked) }.is_err() || checked != pid {
                    self.unverifiable = true;
                    break;
                }
                match opened {
                    Ok(handle) => {
                        self.processes.push(handle);
                        break;
                    }
                    // Retry a potentially transient lookup once. Even when
                    // the PID remains stable, failure to retain its process
                    // handle leaves exit unconfirmed.
                    Err(error) if error.code() == windows::core::HRESULT::from_win32(ERROR_INVALID_PARAMETER.0) => {
                        if attempt == 0 { continue; }
                        // A stable PID without a retained process handle is not
                        // proof of exit. Keep the partition fenced.
                        self.unverifiable = true;
                        break;
                    }
                    Err(_) => {
                        self.unverifiable = true;
                        break;
                    }
                }
            }
        }
        self.deadline = Some(Instant::now() + Duration::from_secs(5));
    }

    fn waiting(&mut self) -> bool {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::{Foundation::{HANDLE, WAIT_OBJECT_0}, System::Threading::WaitForSingleObject};
        // Timeout and a failed wait both retain each acquired reference. Only
        // a signaled exact handle releases it, including after the UI budget.
        retain_unsettled(&mut self.processes, |process| unsafe { WaitForSingleObject(HANDLE(process.as_raw_handle()), 0) } == WAIT_OBJECT_0);
        drain_pending(self.unverifiable, self.processes.len())
    }

    fn delayed(&self) -> bool {
        self.unverifiable || self.deadline.is_some_and(|until| Instant::now() >= until)
    }

    fn pending(&self) -> bool {
        drain_pending(self.unverifiable, self.processes.len())
    }

    fn reset_settled(&mut self) {
        if !self.waiting() { *self = Self::default(); }
    }
}

struct Parent(RawWindowHandle);
impl HasWindowHandle for Parent {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        // The real native parent cannot close while its controller initialization is pending.
        Ok(unsafe { WindowHandle::borrow_raw(self.0) })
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
struct Creating {
    kind: Kind,
    popup: Option<Popup>,
    started: Instant,
    task: InitializationTask<(wry::WebView, wry::WebContext), BrowserError, Lease>,
}
struct Tab {
    kind: Kind,
    hidden: Option<live_tabs::Hidden>,
    placement: Option<(Option<session::geometry::Target>, Instant)>,
    resume: Option<live_tabs::Hidden>,
    focus_on_reveal: Option<Option<FocusHandle>>,
    meta_chat: Option<meta::RetainedChat>,
    view: Entity<gpui_webview::WebView>,
    state: Rc<RefCell<TabState>>,
    _context: wry::WebContext,
}
impl Tab {
    fn close(&self, cx: &App) -> bool {
        {
            let mut state = self.state.borrow_mut();
            state.closed = true;
            state.visible = false;
            state.shortcut = None;
        }
        let view = self.view.read(cx);
        let _ = self.hide_verified(cx);
        unsafe { view.raw().controller().Close().is_ok() }
    }
}
#[derive(Default)]
pub(in crate::ordinary_startup_view) struct Pane {
    pub(in crate::ordinary_startup_view) default_chat_pending: bool,
    tabs: Vec<Tab>,
    drain: BrowserDrain,
    collections: collections::Collections,
    meta: meta::Meta,
    rail: meta_rail::Rail,
    next_meta_chat: u64,
    local_profile: Option<local_profile::Editor>,
    home_draft: Option<home::Draft>,
    timeline: Option<timeline::Timeline>,
    #[cfg(test)]
    fixture_routes: Option<Routes>,
    selected: Option<Kind>,
    service: Option<ServiceRequest>,
    settings_request: Option<Rc<std::cell::Cell<bool>>>,
    account_opener: Option<Kind>,
    creating: Option<Creating>,
    storage: Option<Arc<PersonalPartition>>,
    owner: Option<Arc<OrdinaryProfile>>,
    recovery: Option<Rc<recovery::Recovery>>,
    close_chat: Option<Rc<recovery::ChatClose>>,
    preparing: bool,
    visible: bool,
    closing: bool,
    unknown: bool,
    cleanup_retry_until: Option<Instant>,
    polling: bool,
    signals: Rc<RefCell<BrowserSignals>>,
    message: String,
    appearance: Option<(String, String)>,
    original_layout: bool,
    pub(in crate::ordinary_startup_view) browser_focus: bool,
}
impl Pane {
    pub(in crate::ordinary_startup_view) fn with_default_chat(default_chat_pending: bool) -> Self {
        Self { default_chat_pending, ..Self::default() }
    }

    pub(in crate::ordinary_startup_view) fn capture_surface(&self,cx:&App)->Option<(ICoreWebView2Controller,ICoreWebView2,u64)> {
        if self.profile_private() { return None; }
        if !self.visible || self.closing || self.unknown {return None;}
        let tab=self.tab(self.selected?)?;
        let state=tab.state.borrow();
        if !state.visible || state.closed || state.loading || state.auth || state.failed || !state.committed_site {return None;}
        let raw=tab.view.read(cx).raw();
        Some((raw.controller(),raw.webview(),state.navigation))
    }
    pub(in crate::ordinary_startup_view) fn control_status(&self) -> serde_json::Value {
        let selected = self.selected.and_then(|kind| self.tab(kind));
        let state = selected.map(|tab| tab.state.borrow());
        let destination = self.selected
            .and_then(|kind| match kind {
                Kind::Account => self.account_opener?.destination(),
                _ => kind.destination(),
            })
            .map(|destination| destination.id());
        serde_json::json!({
            "available": !self.closing && !self.unknown,
            "visible": state.as_ref().is_some_and(|s| s.visible && !s.closed) && !self.unknown,
            "loading": self.preparing || self.creating.is_some() || state.as_ref().is_some_and(|s| s.loading),
            "authenticating": self.tab(Kind::Account).is_some() || self.creating.as_ref().is_some_and(|c| c.kind == Kind::Account) || state.as_ref().is_some_and(|s| s.auth),
            "hasError": self.unknown || state.as_ref().is_some_and(|s| s.failed),
            "documentReady": state.as_ref().is_some_and(|s|s.committed_site && s.visible && !s.closed && !s.loading && !s.failed && !s.auth),
            "destination": destination,
        })
    }

    pub(in crate::ordinary_startup_view) fn show_section(&mut self, show: bool, cx: &App) {
        if self.visible != show {
            self.visible = show;
            if !show {
                self.browser_focus = false;
                self.collections.hide();self.meta.reset();
                let pending = self.signals.borrow_mut().popup.take();
                drop(pending);
                if let Some(c) = &mut self.creating {
                    if c.kind == Kind::Account {
                        c.popup.take();
                        c.task.cancel();
                    }
                }
            }
            self.place(cx);
        }
    }
    fn place(&mut self, cx: &App) {
        self.discard_stale_profile();
        self.discard_stale_chat_close();
        self.discard_stale_timeline(cx);
        if !self.visible || self.closing || self.unknown || self.selected != Some(Kind::MuseSettings) {
            self.cancel_muse_settings();
        }
        if self.service.as_ref().is_some_and(|service| {
            !self.visible || self.selected != Some(Kind::Tool(service.tool))
        }) {
            if let Some(service) = self.service.take() { service.cancel(); }
            self.message.clear();
        }
        self.place_live_tabs(cx);
    }
    fn tab(&self, kind: Kind) -> Option<&Tab> {
        self.tabs.iter().find(|t| t.kind == kind)
    }
    fn close_kind(&mut self, kind: Kind, cx: &App) -> bool {
        if let Some(index) = self.tabs.iter().position(|t| t.kind == kind) {
            // The final controller owns the drain even when an unrelated GPUI
            // window is open. Other tabs sharing this environment may continue.
            if self.tabs.len() == 1 && self.drain.deadline.is_none() {
                self.drain.bind(&self.tabs, cx);
            }
            if !close_retained_tab(&mut self.tabs, index, |tab| tab.close(cx)) {
                self.mark_cleanup_unknown();
                self.message = "Personal browser closure could not be confirmed. Close and reopen the application when possible before using Personal again.".into();
                return false;
            }
        }
        true
    }
    pub(in crate::ordinary_startup_view) fn close(&mut self, cx: &App) -> bool {
        if !self.closing && !self.tabs.is_empty() {
            self.drain.bind(&self.tabs, cx);
        }
        self.closing = true;
        self.visible = false;
        self.local_profile = None;
        self.clear_personal_state();
        self.recovery = None;
        let pending = self.signals.borrow_mut().popup.take();
        drop(pending);
        if let Some(c) = &mut self.creating {
            c.popup.take();
            c.task.cancel();
        }
        self.place(cx);
        while let Some(k) = self.tabs.last().map(|t| t.kind) {
            if !self.close_kind(k, cx) {
                return false;
            }
        }
        let waiting = self.drain.waiting();
        if waiting && self.drain.delayed() {
            self.message = "Windows has not confirmed that the Personal browser process exited. Waiting for cleanup before reusing this partition.".into();
        }
        let settled = !waiting && !self.preparing
            && self
                .creating
                .as_ref()
                .is_none_or(|c| c.task.close_state() == CleanupState::Settled);
        if settled {
            self.drain.reset_settled();
            self.creating = None;
            self.storage = None;
            self.owner = None;
            self.selected = None;
            self.closing = false;
            self.unknown = false;
            self.cleanup_retry_until = None;
            self.account_opener = None;
        }
        settled
    }
    fn begin(
        &mut self,
        kind: Kind,
        popup: Option<Popup>,
        profile: Arc<OrdinaryProfile>,
        window: &Window,
        cx: &App,
    ) -> Result<(), BrowserError> {
        if self.drain.waiting() {
            return Err("The previous Personal browser process has not been confirmed closed".into());
        }
        self.drain.reset_settled();
        // The four destinations, three service tabs and account window are separate
        // from side chats explicitly opened by the user.
        if personal_admission_busy(self.creating.is_some(), self.unknown, self.closing) || self.tab(kind).is_some() || !self.may_open_service(kind) {
            return Err("Personal browser is busy".into());
        }
        let storage = self
            .storage
            .as_ref()
            .ok_or("Personal storage is missing")?
            .clone();
        profile.revalidate()?;
        if !self.same_personal_profile(&profile) {
            return Err("Personal profile owner changed".into());
        }
        let parent = Parent(HasWindowHandle::window_handle(window)?.as_raw());
        let runtime = std::fs::canonicalize(&storage.path)?;
        if runtime != storage.path || runtime != std::fs::canonicalize(profile.data_dir())?
            .join("webview-partitions").join("personal-official-v1")
        {
            return Err("Personal storage changed".into());
        }
        if self.owner.is_none() { self.original_layout = false; }
        self.owner = Some(profile.clone());
        if std::env::vars_os().any(|(k, _)| {
            k.to_string_lossy()
                .to_ascii_uppercase()
                .starts_with("WEBVIEW2_")
        }) {
            return Err(
                "A WebView2 environment override prevents an isolated Personal session".into(),
            );
        }
        let environment = self
            .tabs
            .first()
            .map(|t| unsafe {
                t.view
                    .read(cx)
                    .raw()
                    .webview()
                    .cast::<ICoreWebView2_2>()?
                    .Environment()
            })
            .transpose()?;
        let lease = WebViewInitializationLease::new(Rc::new((profile, storage)));
        let native = lease.clone();
        let backdrop = if cx.theme().is_dark() { (25, 25, 25, 255) } else { (255, 255, 255, 255) };
        let task = InitializationTask::new(
            async move {
                let mut context = wry::WebContext::new(Some(runtime));
                let mut builder = wry::WebViewBuilder::new_with_web_context(&mut context)
                    .without_host_ipc()
                    .with_initialization_lease(native)
                    .with_background_color(backdrop)
                    .with_visible(false)
                    .with_focused(false)
                    .with_devtools(false)
                    .with_clipboard(false);
                if let Some(env) = environment {
                    builder = builder.with_environment(env);
                }
                let raw = builder.build_as_child_async(&parent).await?;
                Ok((raw, context))
            },
            Lease(lease),
        );
        self.creating = Some(Creating {
            kind,
            popup,
            started: Instant::now(),
            task,
        });
        self.message = "Opening Personal browser…".into();
        Ok(())
    }
    fn update_appearance(&mut self, theme: &str, size: &str, cx: &App) {
        if self
            .appearance
            .as_ref()
            .is_some_and(|(t, s)| t == theme && s == size)
        {
            return;
        }
        for tab in &self.tabs {
            let raw = tab.view.read(cx).raw();
            let color = match theme {
                "light" => COREWEBVIEW2_PREFERRED_COLOR_SCHEME_LIGHT,
                "dark" => COREWEBVIEW2_PREFERRED_COLOR_SCHEME_DARK,
                _ => COREWEBVIEW2_PREFERRED_COLOR_SCHEME_AUTO,
            };
            let zoom = match size {
                "small" => 13.0 / 14.0,
                "large" => 16.0 / 14.0,
                _ => 1.0,
            };
            let result = unsafe {
                raw.webview()
                    .cast::<ICoreWebView2_13>()
                    .and_then(|w| w.Profile())
                    .and_then(|p| p.SetPreferredColorScheme(color))
                    .and_then(|_| raw.controller().SetZoomFactor(zoom))
            };
            if result.is_err() {
                return;
            }
        }
        self.appearance = Some((theme.into(), size.into()));
    }
    fn adopt(
        &mut self,
        raw: wry::WebView,
        context: wry::WebContext,
        kind: Kind,
        popup: Option<Popup>,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<(), BrowserError> {
        if !self.may_open_service(kind) { return Err("The Personal shortcut request expired".into()); }
        if kind == Kind::MuseSettings && !self.settings_request.as_ref().is_some_and(|t| self.owns_settings(t)) {
            return Err("The Muse settings shortcut was canceled".into());
        }
        let state = Rc::new(RefCell::new(TabState::default()));
        let partition = &self
            .storage
            .as_ref()
            .ok_or("Personal storage is missing")?
            .path;
        let routes = &Routes::Official;
        #[cfg(test)]
        let routes = self.fixture_routes.as_ref().unwrap_or(routes);
        secure_tab(
            &raw,
            partition,
            kind,
            state.clone(),
            self.signals.clone(),
            routes,
        )?;
        match kind {
            Kind::MetaRetained(_) => return Err("A retained chat requires its original document".into()),
            Kind::Account => {
                let pending = popup.ok_or("No reviewed popup")?;
                let opener = self.tab(pending.opener).ok_or("Popup opener closed")?;
                if !can_answer(&pending, &opener.state.borrow())
                    || !self.visible
                    || self.selected != Some(pending.opener)
                {
                    return Err("Popup opener changed".into());
                }
                let opener_kind = pending.opener;
                let auth = pending.authenticating;
                state.borrow_mut().account_boundary = auth;
                pending.attach(&raw.webview())?;
                self.account_opener = Some(opener_kind);
                self.selected = Some(Kind::Account);
                if auth { self.signals.borrow_mut().invalidate = Some(Kind::Account); }
            }
            Kind::MetaHistory | Kind::MetaSchedules | Kind::MetaApps | Kind::MetaTool(_) => unsafe {
                let origin=match routes {Routes::Official=>"https://www.meta.ai", #[cfg(test)] Routes::Fixture{origin}=>origin.as_str()};
                let path=if kind==Kind::MetaSchedules {"/scheduled"} else {"/"};
                raw.webview().Navigate(&HSTRING::from(format!("{origin}{path}")))?;
            },
            Kind::Thread(_) => unsafe {
                let path=self.collections.opening_thread(kind).ok_or("No reviewed side chat")?;
                let target=format!("{}{path}",collection_document::route_origin(routes));
                raw.webview().Navigate(&HSTRING::from(target))?;
            },
            Kind::Destination(_) | Kind::Tool(_) | Kind::MuseSettings => unsafe {
                let destination = kind.destination().ok_or("Missing Personal destination")?;
                let target = destination.target();
                #[cfg(test)]
                let target = match routes {
                    Routes::Official => target.to_owned(),
                    Routes::Fixture { origin } => format!("{origin}/{}", destination.id()),
                };
                raw.webview().Navigate(&HSTRING::from(target))?;
            },
        }
        let view = gpui_webview::WebView::new(raw, window, cx);
        // Wry creates this child hidden, but gpui-webview initializes its
        // visibility flag to true. Align both before tick checks retained
        // children, which runs before the selected tab's first prepaint.
        // set_visible can report a focus error even after hiding the child.
        // Check the actual wrapper, HWND, controller and focus below.
        let _ = view.set_visible(false);
        let hidden = personal_geometry::verified_hidden(&view);
        self.tabs.push(Tab {
            kind,
            hidden: None,
            placement: None,
            resume: None,
            focus_on_reveal: None,
            meta_chat: None,
            view: cx.new(|_| view),
            state,
            _context: context,
        });
        if !hidden {
            // Keep the admitted controller under the normal close/drain guard.
            self.fail_visibility(cx);
            return Ok(());
        }
        self.appearance = None;
        if kind == Kind::MuseSettings {
            self.message = "Opening Muse settings…".into();
        } else {
            self.message.clear();
        }
        self.place(cx);
        Ok(())
    }
    fn tick(&mut self, profile: Arc<OrdinaryProfile>, window: &mut Window, cx: &mut App) -> bool {
        let mut changed = std::mem::take(&mut self.signals.borrow_mut().changed);
        if self.drain.pending() {
            if self.drain.waiting() {
                if self.drain.delayed() {
                    let notice = "Windows has not confirmed that the Personal browser process exited. Waiting for cleanup before reusing this partition.";
                    if self.message != notice {
                        self.message = notice.into();
                        changed = true;
                    }
                }
            } else {
                self.drain.reset_settled();
                changed = true;
            }
        }
        changed |= self.discard_stale_chat_close();
        changed |= self.discard_stale_profile();
        let wrong_profile = !self.same_personal_profile(&profile);
        let invalidated = self.signals.borrow().invalidate.is_some();
        if wrong_profile || invalidated {
            self.original_layout = false;
            if let Some(c) = &mut self.creating {
                c.popup.take();
                c.task.cancel();
            }
        }
        if let Some(mut c) = self.creating.take() {
            let kind = c.kind;
            match c
                .task
                .poll(|| c.started.elapsed().as_millis() as u64, self.closing)
            {
                InitializationPoll::Pending => self.creating = Some(c),
                InitializationPoll::Ready((raw, context)) => {
                    let result = if wrong_profile || invalidated || profile.revalidate().is_err() {
                        Err("Personal profile or account changed".into())
                    } else {
                        self.adopt(raw, context, kind, c.popup.take(), window, cx)
                    };
                    if result.is_err() {
                        c.task.reject_ready();
                        self.message =
                            "The Personal browser could not confirm its isolated session.".into();
                    }
                    if result.is_err() && c.task.close_state() != CleanupState::Settled {
                        self.creating = Some(c);
                    }
                    changed = true;
                }
                _ => {
                    self.message = "The Personal browser did not finish opening.".into();
                    match c.task.close_state() {
                        CleanupState::Settled => (),
                        CleanupState::Pending => self.creating = Some(c),
                        CleanupState::Unknown => {
                            self.mark_cleanup_unknown();
                            self.creating = Some(c);
                        }
                    }
                    changed = true;
                }
            }
        }
        if self.closing || self.unknown {
            return changed;
        }
        if wrong_profile {
            self.retire_personal_session(cx);
            self.message = "The Personal profile changed. Reopen Personal to continue.".into();
            return true;
        }
        changed |= self.retire_failed_personal_tabs(cx);
        if self.unknown {
            return true;
        }
        if !self.retained_children_hidden(cx) {
            self.fail_visibility(cx);
            return true;
        }
        let invalidate = self.signals.borrow_mut().invalidate.take();
        if let Some(keep) = invalidate {
            let keep = if matches!(keep, Kind::MetaRetained(_)) && self.tab(Kind::Account).is_some() {
                // A hidden chat may expire while a sign-in popup is active.
                // Let the owned popup finish and retire its opener on close.
                Kind::Account
            } else {
                keep
            };
            if matches!(keep, Kind::MetaRetained(_)) {
                self.retire_personal_session(cx);
                self.recovery = Some(Rc::new(recovery::Recovery::Home(PersonalDestination::Chat)));
                self.message = "The Meta AI session changed. Reopen Meta AI to continue.".into();
                return true;
            }
            self.clear_personal_state();
            self.recovery = None;
            if let Some(account) = self.tab(Kind::Account) {
                account.state.borrow_mut().account_boundary = true;
            }
            // An expired page or fresh sign-in can make other account documents stale.
            let retire: Vec<_> = self
                .tabs
                .iter()
                .filter(|t| {
                    t.kind != keep
                        && Some(t.kind) != self.account_opener
                        && !(self.account_opener.is_some() && t.kind == Kind::Account)
                })
                .map(|t| t.kind)
                .collect();
            for kind in retire {
                self.close_kind(kind, cx);
            }
            if self.selected.is_none_or(|k| self.tab(k).is_none()) {
                self.selected = self.tab(keep).map(|t| t.kind);
                self.place(cx);
            }
            changed = true;
        }
        if self
            .tab(Kind::Account)
            .is_some_and(|t| t.state.borrow().closed)
        {
            self.close_account(cx);
            changed = true;
        }
        let popup = self.signals.borrow_mut().popup.take();
        if let Some(popup) = popup {
            self.cancel_muse_settings();
            self.timeline = None;
            let opener = popup.opener;
            if self.visible
                && self.creating.is_none()
                && self.tab(Kind::Account).is_none()
                && self.selected == Some(opener)
                && self
                    .tab(opener)
                    .is_some_and(|t| can_answer(&popup, &t.state.borrow()))
            {
                if self
                    .begin(Kind::Account, Some(popup), profile.clone(), window, cx)
                    .is_err()
                {
                    self.message = "The account window could not open.".into();
                }
            }
            changed = true;
        }
        // Starting another DOM.getDocument can invalidate this page's node IDs.
        if self.timeline_working() || self.profile_working() { return changed; }
        changed | self.poll_service(cx) | self.poll_collection(profile.clone(),window,cx) | self.poll_meta(profile,cx)
    }
}
include!("ordinary_personal_browser_controls.rs");
include!("ordinary_muse_spaces.rs");
#[cfg(test)]
include!("ordinary_personal_browser_test.rs");
#[cfg(test)]
mod private_window_fixture { include!("ordinary_personal_private_test.rs"); }

#[cfg(test)]
mod browser_drain_tests {
    use super::{drain_pending, retain_unsettled};

    #[::core::prelude::v1::test]
    fn delayed_or_failed_wait_keeps_partition_fenced_until_exact_signal() {
        // false covers both timeout and WAIT_FAILED, neither is a receipt.
        let mut held = vec![1_u8, 2];
        retain_unsettled(&mut held, |_| false);
        assert_eq!(held, [1, 2]);
        assert!(drain_pending(false, held.len()));
        retain_unsettled(&mut held, |id| *id == 1);
        assert_eq!(held, [2]);
        assert!(drain_pending(false, held.len()));
        retain_unsettled(&mut held, |_| true);
        assert!(!drain_pending(false, held.len()));
    }

    #[::core::prelude::v1::test]
    fn unverifiable_process_keeps_partition_fenced_without_handles() {
        assert!(drain_pending(true, 0));
        assert!(!drain_pending(false, 0));
    }
}

#[cfg(test)]
mod browser_cleanup_fixture {
    use super::*;

    #[::core::prelude::v1::test]
    fn failed_close_retains_controller_until_retry_and_process_signal() {
        let mut controllers = vec![17_u32];
        let mut process_refs = vec![42_u32];
        let mut unknown = false;
        let now = Instant::now();
        let until = Some(now + Duration::from_secs(5));
        if !close_retained_tab(&mut controllers, 0, |_| false) { unknown = true; }
        assert_eq!(controllers, [17]);
        assert!(cleanup_retry_allowed(unknown, until, now, !controllers.is_empty()));
        retain_unsettled(&mut process_refs, |_| false);
        assert!(drain_pending(false, process_refs.len()));
        assert!(close_retained_tab(&mut controllers, 0, |id| *id == 17));
        assert!(controllers.is_empty());
        // A successful controller close does not prove browser process exit.
        retain_unsettled(&mut process_refs, |_| false);
        assert!(drain_pending(false, process_refs.len()));
        retain_unsettled(&mut process_refs, |id| *id == 42);
        assert!(!drain_pending(false, process_refs.len()));
    }

    #[::core::prelude::v1::test]
    fn retry_cutoff_preserves_unknown_and_unconfirmed_resources() {
        let now = Instant::now();
        let until = Some(now + Duration::from_secs(5));
        let mut controllers = vec![17_u32];
        assert!(!close_retained_tab(&mut controllers, 0, |_| false));
        assert!(cleanup_retry_allowed(true, until, now, true));
        assert!(!cleanup_retry_allowed(true, until, now + Duration::from_secs(5), true));
        assert_eq!(controllers, [17]);
        assert!(drain_pending(true, 0));
        // Even after the retry window expires, an unresolved close fences reuse.
        assert!(personal_admission_busy(false, true, false));
        assert!(personal_admission_busy(false, false, true));
        assert!(!personal_admission_busy(false, false, false));
        assert!(!cleanup_retry_allowed(false, until, now, true));
        assert!(!cleanup_retry_allowed(true, until, now, false));
    }
}
