use super::*;
use webview2_com::{
    take_pwstr, DownloadStartingEventHandler, HistoryChangedEventHandler,
    LaunchingExternalUriSchemeEventHandler, NavigationCompletedEventHandler,
    NavigationStartingEventHandler, NewWindowRequestedEventHandler,
    PermissionRequestedEventHandler, ProcessFailedEventHandler, WebResourceRequestedEventHandler,
    WindowCloseRequestedEventHandler,
};
use windows::core::{w, BOOL, PWSTR};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MetaTool {
    NewChat,
    Search,
    Media,
    Artifacts,
    Vibes,
    General,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Destination(PersonalDestination),
    Thread(u64),
    MetaHistory,
    MetaRetained(u64),
    MetaSchedules,
    MetaApps,
    MetaTool(MetaTool),
    MuseSettings,
    Tool(tool_navigation::Tool),
    Account,
}
impl Kind {
    pub(super) fn destination(self) -> Option<PersonalDestination> {
        match self {
            Self::Destination(d) => Some(d),
            Self::Tool(_) | Self::Thread(_) | Self::MuseSettings => Some(PersonalDestination::Bot),
            Self::MetaHistory | Self::MetaRetained(_) | Self::MetaSchedules | Self::MetaApps | Self::MetaTool(_) => {
                Some(PersonalDestination::Chat)
            }
            Self::Account => None,
        }
    }
}
#[derive(Clone)]
pub(super) enum Routes {
    Official,
    #[cfg(test)]
    Fixture {
        origin: String,
    },
}
impl Routes {
    fn document(&self, url: &str, kind: Kind) -> bool {
        if url == "about:blank" {
            return kind == Kind::Account;
        }
        match self {
            Self::Official => {
                musebench_core::personal_browser::allowed_navigation(url, kind == Kind::Account)
            }
            #[cfg(test)]
            Self::Fixture { origin } => fixture_url(origin, url),
        }
    }
    fn popup(&self, target: &str, opener: &str) -> bool {
        match self {
            Self::Official => musebench_core::personal_browser::allowed_popup(target, opener),
            #[cfg(test)]
            Self::Fixture { origin } => {
                fixture_url(origin, opener)
                    && (target == "about:blank" || fixture_url(origin, target))
            }
        }
    }
    fn resource(&self, url: &str) -> bool {
        match self {
            Self::Official => musebench_core::personal_browser::allows_resource(url),
            #[cfg(test)]
            Self::Fixture { origin } => fixture_url(origin, url),
        }
    }
}
#[cfg(test)]
pub(super) fn fixture_url(origin: &str, url: &str) -> bool {
    origin
        .strip_prefix("http://127.0.0.1:")
        .and_then(|port| {
            port.parse::<u16>()
                .ok()
                .filter(|n| *n != 0 && n.to_string() == port)
        })
        .is_some()
        && url.strip_prefix(origin).is_some_and(|path| {
            path.starts_with('/') && !path.contains('\\') && !path.chars().any(char::is_control)
        })
}

#[derive(Default)]
pub(super) struct TabState {
    // A provider-side navigation can turn the main Muse document into a
    // retained side chat. Keep account callbacks attached to its current slot.
    pub(super) retained_thread: Option<u64>,
    pub(super) retained_meta: Option<u64>,
    pub(super) inspect_thread: bool,
    pub(super) service_document: Option<(u64, u64)>,
    pub(super) service_witness: Option<tool_navigation::Observation>,
    pub(super) service_verified_route: Option<[u8; 32]>,
    pub(super) visible: bool,
    pub(super) closed: bool,
    pub(super) loading: bool,
    pub(super) failed: bool,
    pub(super) auth: bool,
    pub(super) expired: bool,
    pub(super) account_boundary: bool,
    pub(super) process_failed: bool,
    pub(super) origin: String,
    pub(super) back: bool,
    pub(super) forward: bool,
    pub(super) navigation: u64,
    // History API changes do not necessarily change WebView2's NavigationId.
    pub(super) history_epoch: u64,
    pub(super) shortcut: Option<accelerators::Pending>,
    pub(super) download_blocked: bool,
    pub(super) permission_blocked: bool,
    pub(super) committed_site: bool,
}
impl TabState {
    // A download can arrive while its navigation is still pending, or after
    // cancellation has marked that navigation failed. Require a prior page.
    pub(super) fn download_notice_allowed(&self, kind: Kind, events: &BrowserSignals) -> bool {
        kind.destination().is_some() && self.visible && self.committed_site
            && !self.closed && !self.process_failed && !self.auth && !self.expired
            && !self.account_boundary && events.popup.is_none() && events.invalidate.is_none()
    }

    // A notice belongs to the document that triggered it. History API changes
    // also retire it, even when WebView2 keeps the same navigation ID.
    fn retire_capability_notices(&mut self, events: &mut BrowserSignals) {
        self.download_blocked = false;
        self.permission_blocked = false;
        if self.visible {
            events.notice = "";
        }
    }

    fn slot(&self, original: Kind) -> Kind {
        if let (Kind::MetaHistory, Some(id)) = (original, self.retained_meta) {
            return Kind::MetaRetained(id);
        }
        match (original, self.retained_thread) {
            (Kind::Destination(PersonalDestination::Bot), Some(id)) => Kind::Thread(id),
            _ => original,
        }
    }
}
#[derive(Default)]
pub(super) struct BrowserSignals {
    pub(super) popup: Option<Popup>,
    pub(super) invalidate: Option<Kind>,
    pub(super) notice: &'static str,
    pub(super) changed: bool,
}
#[cfg(test)]
#[::core::prelude::v1::test]
fn personal_blocked_capability_notice_requires_a_visible_provider_outside_sign_in() {
    let mut events = BrowserSignals::default();
    let mut tab = TabState { visible: true, committed_site: true, ..Default::default() };
    let kind = Kind::Destination(PersonalDestination::Chat);
    assert!(tab.download_notice_allowed(kind, &events));
    assert!(!tab.download_notice_allowed(Kind::Account, &events));
    tab.visible = false;
    assert!(!tab.download_notice_allowed(kind, &events));
    tab.visible = true;
    tab.auth = true;
    assert!(!tab.download_notice_allowed(kind, &events));
    tab.auth = false;
    tab.expired = true;
    assert!(!tab.download_notice_allowed(kind, &events));
    tab.expired = false;
    events.invalidate = Some(kind);
    assert!(!tab.download_notice_allowed(kind, &events));
}

// WebView2 supplies these COM references on the owning UI apartment. Popup
// retains the event args and deferral while the UI creates the child controller.
// The containing browser stores it in Rc/RefCell UI state, so it cannot be
// transferred to a worker. Dropping an unclaimed popup completes its deferral.
pub(super) struct Popup {
    args: ICoreWebView2NewWindowRequestedEventArgs,
    deferral: Option<ICoreWebView2Deferral>,
    pub(super) opener: Kind,
    pub(super) epoch: u64,
    history: u64,
    pub(super) authenticating: bool,
}
impl Popup {
    pub(super) fn attach(mut self, webview: &ICoreWebView2) -> Result<(), BrowserError> {
        // Called on the UI apartment with the child controller still owned by
        // the caller. SetNewWindow takes its own reference. On failure before
        // taking the deferral, Drop completes it. After taking it, completion
        // is attempted once, including when Complete itself reports failure.
        unsafe {
            self.args.SetNewWindow(webview)?;
            self.deferral
                .take()
                .ok_or("The account window request expired")?
                .Complete()?;
        }
        Ok(())
    }
}
impl Drop for Popup {
    fn drop(&mut self) {
        // The last owning UI-state reference releases the COM objects after
        // this cleanup. A failed Complete cannot safely be retried here.
        unsafe {
            if let Some(deferral) = self.deferral.take() {
                let _ = deferral.Complete();
            }
        }
    }
}
pub(super) fn can_answer(p: &Popup, state: &TabState) -> bool {
    popup_current(state, p.epoch, p.history)
}
fn popup_current(state: &TabState, epoch: u64, history: u64) -> bool {
    !state.closed && state.visible && !state.loading && !state.failed && !state.expired
        && state.committed_site && state.navigation == epoch && state.history_epoch == history
}

// Redirects and subframes must pass the same policy as initial documents.
// An embedded about:blank is allowed without granting it a navigation origin.
fn frame_navigation_allowed(policy: &Routes, url: &str, kind: Kind) -> bool {
    url == "about:blank" || policy.document(url, kind)
}

pub(super) const BLOCKED_FRAME: &str = "An embedded address was blocked in Personal.";
fn blocked_frame_notice(tab: &TabState, kind: Kind, events: &BrowserSignals) -> &'static str {
    if tab.download_notice_allowed(kind, events) {
        BLOCKED_FRAME
    } else {
        ""
    }
}

// Check both the requesting frame and the controller's current document.
// A redirect can change the latter before WebView2 delivers the request.
fn popup_allowed(
    policy: &Routes,
    url: &str,
    frame: &str,
    current: &str,
    kind: Kind,
    tab: &TabState,
    events: &BrowserSignals,
) -> bool {
    policy.popup(url, frame)
        && !tab.closed
        && tab.visible
        && tab.committed_site && !tab.loading && !tab.failed && !tab.expired
        && kind != Kind::Account
        && events.popup.is_none()
        && events.invalidate.is_none()
        && policy.popup(url, current)
}

// Install every native boundary while the fresh controller is still blank.
// The browser has zero native message handlers or script bridges.
pub(super) fn secure_tab(
    raw: &wry::WebView,
    partition: &std::path::Path,
    kind: Kind,
    state: Rc<RefCell<TabState>>,
    signals: Rc<RefCell<BrowserSignals>>,
    routes: &Routes,
) -> Result<(), BrowserError> {
    // The caller owns the fresh controller on the UI apartment. Event
    // closures own their policy and Rc state references until WebView2 releases
    // the handlers. Install all boundaries before the caller navigates.
    let web = raw.webview();
    unsafe {
        let env = web.cast::<ICoreWebView2_2>()?.Environment()?;
        let mut folder = PWSTR::null();
        env.cast::<ICoreWebView2Environment7>()?
            .UserDataFolder(&mut folder)?;
        let actual = std::fs::canonicalize(take_pwstr(folder))?;
        if actual != std::fs::canonicalize(partition)? {
            return Err("WebView2 profile does not match selected Personal storage".into());
        }
        let settings = web.Settings()?;
        settings.SetIsWebMessageEnabled(false)?;
        settings.SetAreHostObjectsAllowed(false)?;
        settings.SetAreDevToolsEnabled(false)?;
        settings.SetAreDefaultScriptDialogsEnabled(false)?;
        settings.SetAreDefaultContextMenusEnabled(false)?;
        settings
            .cast::<ICoreWebView2Settings3>()?
            .SetAreBrowserAcceleratorKeysEnabled(false)?;
        raw.controller()
            .cast::<ICoreWebView2Controller4>()?
            .SetAllowExternalDrop(false)?;
        if kind != Kind::Account {
            accelerators::install(&raw.controller(), kind, &state, &signals)?;
        }
        let failed = state.clone();
        let failed_events = signals.clone();
        web.add_ProcessFailed(
            &ProcessFailedEventHandler::create(Box::new(move |_, _| {
                // A new renderer needs an entirely new secured controller.
                // Do not resume a document or an outstanding DOM operation.
                let mut tab = failed.borrow_mut();
                if !tab.closed {
                    tab.process_failed = true;
                    tab.closed = true;
                    tab.failed = true;
                    tab.loading = false;
                    tab.committed_site = false;
                    tab.service_document = None;
                    tab.service_verified_route = None;
                    tab.service_witness = None;
                    failed_events.borrow_mut().changed = true;
                }
                Ok(())
            })),
            &mut 0,
        )?;
        let policy = routes.clone();
        let tab = state.clone();
        let events = signals.clone();
        web.add_NavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    let mut uri = PWSTR::null();
                    args.Uri(&mut uri)?;
                    let url = take_pwstr(uri);
                    let mut tab = tab.borrow_mut();
                    if tab.closed
                        || (kind == Kind::Account && tab.committed_site && url == "about:blank")
                        || !policy.document(&url, kind)
                    {
                        args.SetCancel(true)?;
                        if tab.visible {
                            let mut e = events.borrow_mut();
                            e.notice = "This address cannot open inside Personal.";
                            e.changed = true;
                        }
                    } else {
                        args.NavigationId(&mut tab.navigation)?;
                        tab.shortcut = None;
                        tab.retire_capability_notices(&mut events.borrow_mut());
                        tab.loading = true;
                        tab.failed = false;
                        let mut events = events.borrow_mut();
                        if !tab.auth && musebench_core::personal_browser::is_authentication(&url) {
                            // Redirects can cross a sign-in host without a
                            // committed document on that host.
                            tab.auth = true;
                            if kind == Kind::Account { tab.account_boundary = true; }
                            events.invalidate = Some(tab.slot(kind));
                        }
                        events.changed = true;
                    }
                }
                Ok(())
            })),
            &mut 0,
        )?;
        let policy = routes.clone();
        let frame_tab = state.clone();
        let frame_events = signals.clone();
        web.add_FrameNavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    let mut uri = PWSTR::null();
                    args.Uri(&mut uri)?;
                    let url = take_pwstr(uri);
                    if !frame_navigation_allowed(&policy, &url, kind) {
                        args.SetCancel(true)?;
                        // The notice is static: never expose a blocked callback URL.
                        if let (Ok(tab), Ok(mut events)) =
                            (frame_tab.try_borrow(), frame_events.try_borrow_mut())
                        {
                            let notice = blocked_frame_notice(&tab, kind, &events);
                            if !notice.is_empty() {
                                events.notice = notice;
                                events.changed = true;
                            }
                        }
                    }
                }
                Ok(())
            })),
            &mut 0,
        )?;
        let policy = routes.clone();
        let tab = state.clone();
        let events = signals.clone();
        // Client-side history changes can occur without a document navigation.
        let history = state.clone();
        let history_events = signals.clone();
        web.add_HistoryChanged(
            &HistoryChangedEventHandler::create(Box::new(move |web, _| {
                if let Some(web) = web {
                    let mut tab = history.borrow_mut();
                    if !tab.closed {
                        tab.history_epoch = tab.history_epoch.wrapping_add(1);
                        tab.shortcut = None;
                        tab.retire_capability_notices(&mut history_events.borrow_mut());
                        let mut value = BOOL::default();
                        web.CanGoBack(&mut value)?;
                        tab.back = value.as_bool();
                        web.CanGoForward(&mut value)?;
                        tab.forward = value.as_bool();
                        tab.inspect_thread = kind == Kind::Destination(PersonalDestination::Bot);
                        history_events.borrow_mut().changed = true;
                    }
                }
                Ok(())
            })),
            &mut 0,
        )?;
        web.add_NavigationCompleted(
            &NavigationCompletedEventHandler::create(Box::new(move |web, args| {
                if let (Some(web), Some(args)) = (web, args) {
                    let mut navigation = 0;
                    args.NavigationId(&mut navigation)?;
                    let mut tab = tab.borrow_mut();
                    if tab.closed || navigation != tab.navigation {
                        return Ok(());
                    }
                    let mut uri = PWSTR::null();
                    web.Source(&mut uri)?;
                    let url = take_pwstr(uri);
                    let mut ok = BOOL::default();
                    args.IsSuccess(&mut ok)?;
                    let mut status = 0;
                    args.cast::<ICoreWebView2NavigationCompletedEventArgs2>()?
                        .HttpStatusCode(&mut status)?;
                    let auth = musebench_core::personal_browser::is_authentication(&url);
                    let expired = status == 401;
                    if auth || expired || !ok.as_bool() || status >= 400 {
                        tab.service_verified_route = None;
                        tab.service_witness = None;
                    }
                    if url != "about:blank" && policy.document(&url, kind) && ok.as_bool() {
                        tab.committed_site = true;
                    }
                    let mut events = events.borrow_mut();
                    let returned = (tab.auth || tab.expired) && !auth && ok.as_bool()
                        && url != "about:blank" && status < 400 && policy.document(&url, kind);
                    if (!tab.auth && auth)
                        || (!tab.expired && expired)
                        || returned
                    {
                        events.invalidate = Some(tab.slot(kind));
                    }
                    if kind == Kind::Account && (auth || expired) { tab.account_boundary = true; }
                    tab.failed = !ok.as_bool() || !policy.document(&url, kind) || status >= 400;
                    tab.auth = auth || (tab.auth && !returned);
                    tab.expired = expired || (tab.expired && !returned && !auth);
                    tab.loading = false;
                    tab.inspect_thread = kind == Kind::Destination(PersonalDestination::Bot);
                    tab.origin =
                        musebench_core::personal_browser::display_origin(&url).unwrap_or_default();
                    web.CanGoBack(&mut ok)?;
                    tab.back = ok.as_bool();
                    web.CanGoForward(&mut ok)?;
                    tab.forward = ok.as_bool();
                    events.changed = true;
                }
                Ok(())
            })),
            &mut 0,
        )?;
        let policy = routes.clone();
        let tab = state.clone();
        let events = signals.clone();
        web.add_NewWindowRequested(
            &NewWindowRequestedEventHandler::create(Box::new(move |web, args| {
                if let (Some(web), Some(args)) = (web, args) {
                    args.SetHandled(true)?;
                    let mut target = PWSTR::null();
                    args.Uri(&mut target)?;
                    let url = take_pwstr(target);
                    let mut current = PWSTR::null();
                    web.Source(&mut current)?;
                    let current = take_pwstr(current);
                    let mut origin = PWSTR::null();
                    args.cast::<ICoreWebView2NewWindowRequestedEventArgs3>()?
                        .OriginalSourceFrameInfo()?
                        .Source(&mut origin)?;
                    let origin = take_pwstr(origin);
                    let tab = tab.borrow();
                    let mut events = events.borrow_mut();
                    if popup_allowed(&policy, &url, &origin, &current, kind, &tab, &events) {
                        let deferral = args.GetDeferral()?;
                        events.popup = Some(Popup {
                            args,
                            deferral: Some(deferral),
                            opener: tab.slot(kind),
                            epoch: tab.navigation,
                            history: tab.history_epoch,
                            authenticating: musebench_core::personal_browser::is_authentication(&url),
                        });
                    } else if tab.visible {
                        events.notice = "The requested pop-up was blocked.";
                    }
                    events.changed = true;
                }
                Ok(())
            })),
            &mut 0,
        )?;
        let tab = state.clone();
        let events = signals.clone();
        web.add_WindowCloseRequested(
            &WindowCloseRequestedEventHandler::create(Box::new(move |_, _| {
                if kind == Kind::Account {
                    tab.borrow_mut().closed = true;
                    events.borrow_mut().changed = true;
                }
                Ok(())
            })),
            &mut 0,
        )?;
        let permission_tab = state.clone();
        let permission_events = signals.clone();
        web.add_PermissionRequested(
            &PermissionRequestedEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)?;
                    args.cast::<ICoreWebView2PermissionRequestedEventArgs3>()?
                        .SetSavesInProfile(false)?;
                    if let (Ok(mut tab), Ok(mut events)) =
                        (permission_tab.try_borrow_mut(), permission_events.try_borrow_mut())
                    {
                        if tab.download_notice_allowed(kind, &events) {
                            tab.permission_blocked = true;
                            events.changed = true;
                        }
                    }
                }
                Ok(())
            })),
            &mut 0,
        )?;
        let download_tab = state.clone();
        let download_events = signals.clone();
        web.cast::<ICoreWebView2_4>()?.add_DownloadStarting(
            &DownloadStartingEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    args.SetCancel(true)?;
                    args.SetHandled(true)?;
                    // Never inspect the download URL, name or path. Only the
                    // initiating controller may display the static guidance.
                    if let (Ok(mut tab), Ok(mut events)) =
                        (download_tab.try_borrow_mut(), download_events.try_borrow_mut())
                    {
                        if tab.download_notice_allowed(kind, &events) {
                            tab.download_blocked = true;
                            events.changed = true;
                        }
                    }
                }
                Ok(())
            })),
            &mut 0,
        )?;
        web.cast::<ICoreWebView2_18>()?
            .add_LaunchingExternalUriScheme(
                &LaunchingExternalUriSchemeEventHandler::create(Box::new(|_, args| {
                    if let Some(args) = args {
                        args.SetCancel(true)?;
                    }
                    Ok(())
                })),
                &mut 0,
            )?;
        web.cast::<ICoreWebView2_22>()?
            .AddWebResourceRequestedFilterWithRequestSourceKinds(
                w!("*"),
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
            )?;
        let policy = routes.clone();
        web.add_WebResourceRequested(
            &WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    let mut uri = PWSTR::null();
                    args.Request()?.Uri(&mut uri)?;
                    let url = take_pwstr(uri);
                    if url != "about:blank" && !policy.resource(&url) {
                        let response = env.CreateWebResourceResponse(
                            None::<&windows::Win32::System::Com::IStream>,
                            403,
                            w!("Denied"),
                            w!("Content-Type: text/plain\r\nCache-Control: no-store\r\n"),
                        )?;
                        args.SetResponse(&response)?;
                    }
                }
                Ok(())
            })),
            &mut 0,
        )?;
    }
    Ok(())
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn personal_popup_rejects_stale_navigation_and_history() {
    let mut tab = TabState { visible: true, committed_site: true, navigation: 7, history_epoch: 3, ..Default::default() };
    assert!(popup_current(&tab, 7, 3));
    tab.navigation = 8;
    assert!(!popup_current(&tab, 7, 3));
    tab.navigation = 7;
    tab.history_epoch = 4;
    assert!(!popup_current(&tab, 7, 3));
    tab.history_epoch = 3;
    tab.loading = true;
    assert!(!popup_current(&tab, 7, 3));
    tab.loading = false;
    tab.closed = true;
    assert!(!popup_current(&tab, 7, 3));
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn personal_fixture_redirect_and_popup_routes_reject_other_origins() {
    let routes = Routes::Fixture { origin: "http://127.0.0.1:1234".into() };
    let kind = Kind::Destination(PersonalDestination::Chat);
    assert!(routes.document("http://127.0.0.1:1234/start", kind));
    assert!(!routes.document("http://127.0.0.1:1235/callback?secret=1", kind));
    assert!(routes.popup("about:blank", "http://127.0.0.1:1234/start"));
    assert!(!routes.popup("http://127.0.0.1:1234/popup", "http://127.0.0.1:1235/"));
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn personal_notice_retirement_preserves_other_visible_tab_and_blocks_account() {
    let kind = Kind::Destination(PersonalDestination::Chat);
    let mut events = BrowserSignals::default();
    let mut tab = TabState {
        visible: true, committed_site: true, download_blocked: true,
        permission_blocked: true, navigation: 5, history_epoch: 2, ..Default::default()
    };
    events.notice = "Blocked";
    tab.retire_capability_notices(&mut events);
    assert!(!tab.download_blocked && !tab.permission_blocked && events.notice.is_empty());
    tab.visible = false;
    events.notice = "Other tab";
    tab.retire_capability_notices(&mut events);
    assert_eq!(events.notice, "Other tab");
    assert!(!tab.download_notice_allowed(kind, &events));
    tab.visible = true;
    tab.account_boundary = true;
    assert!(!tab.download_notice_allowed(kind, &events));
    tab.account_boundary = false;
    events.invalidate = Some(Kind::Account);
    assert!(!tab.download_notice_allowed(kind, &events));
    events.invalidate = None;
    assert!(tab.download_notice_allowed(kind, &events));
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn personal_redirected_popup_checks_frame_and_current_document() {
    let routes = Routes::Fixture { origin: "http://127.0.0.1:1234".into() };
    let kind = Kind::Destination(PersonalDestination::Chat);
    let tab = TabState { visible: true, committed_site: true, ..Default::default() };
    let events = BrowserSignals::default();
    let good = "http://127.0.0.1:1234/start";
    let redirected = "http://127.0.0.1:1235/callback?secret=private";
    assert!(popup_allowed(&routes, "about:blank", good, good, kind, &tab, &events));
    assert!(!popup_allowed(&routes, "about:blank", good, redirected, kind, &tab, &events));
    assert!(!popup_allowed(&routes, good, redirected, good, kind, &tab, &events));
    assert!(!popup_allowed(&routes, redirected, good, good, kind, &tab, &events));
    assert!(!popup_allowed(&routes, good, good, good, Kind::Account, &tab, &events));
    let mut navigating = tab;
    navigating.loading = true;
    assert!(!popup_allowed(&routes, good, good, good, kind, &navigating, &events));
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn personal_blocked_frame_redirect_notice_omits_callback_details() {
    let routes = Routes::Fixture { origin: "http://127.0.0.1:1234".into() };
    let kind = Kind::Destination(PersonalDestination::Chat);
    let mut tab = TabState { visible: true, committed_site: true, ..Default::default() };
    let mut events = BrowserSignals::default();
    assert!(frame_navigation_allowed(&routes, "about:blank", kind));
    assert!(frame_navigation_allowed(&routes, "http://127.0.0.1:1234/frame", kind));
    assert!(!frame_navigation_allowed(&routes, "http://127.0.0.1:1235/callback?secret=private", kind));
    assert_eq!(blocked_frame_notice(&tab, kind, &events), "An embedded address was blocked in Personal.");
    tab.auth = true;
    assert!(blocked_frame_notice(&tab, kind, &events).is_empty());
    tab.auth = false;
    events.invalidate = Some(kind);
    assert!(blocked_frame_notice(&tab, kind, &events).is_empty());
}
