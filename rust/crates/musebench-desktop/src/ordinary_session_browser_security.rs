//! Policy for the isolated, user-operated Code browser. No site receives a
//! message handler, host object, automation channel or access to app storage.
use std::{cell::RefCell, path::Path, rc::Rc};
use url::Url;
use webview2_com::{
    AddScriptToExecuteOnDocumentCreatedCompletedHandler, BasicAuthenticationRequestedEventHandler,
    CallDevToolsProtocolMethodCompletedHandler, ClientCertificateRequestedEventHandler,
    DocumentTitleChangedEventHandler, DownloadStartingEventHandler, HistoryChangedEventHandler,
    LaunchingExternalUriSchemeEventHandler, Microsoft::Web::WebView2::Win32::*,
    NavigationCompletedEventHandler, NavigationStartingEventHandler, NewWindowRequestedEventHandler,
    PermissionRequestedEventHandler, ProcessFailedEventHandler, SaveAsUIShowingEventHandler,
    ServerCertificateErrorDetectedEventHandler, SourceChangedEventHandler,
    WebResourceRequestedEventHandler, take_pwstr,
};
use windows::core::{BOOL, HSTRING, Interface, PWSTR, w};
use wry::WebViewExtWindows;

type Shared = Rc<RefCell<Status>>;
type Error = Box<dyn std::error::Error>;
const MAX_ADDRESS: usize = 4096;

#[derive(Default)]
pub(super) struct Status {
    pub(super) url: String,
    pub(super) title: String,
    pub(super) loading: bool,
    pub(super) failed: bool,
    pub(super) back: bool,
    pub(super) forward: bool,
    pub(super) changed: bool,
    pub(super) epoch: u64,
    pub(super) closed: bool,
    pub(super) notes_live: Option<std::sync::Weak<std::sync::atomic::AtomicBool>>,
    pub(super) elements_live: Option<std::sync::Weak<std::sync::atomic::AtomicBool>>,
    navigation: Option<u64>,
    protected: bool,
}

impl Status {
    pub(super) fn ready(&self) -> bool {
        self.protected && !self.closed
    }

    fn invalidate(&mut self) {
        // Revoke an in-flight note insertion here, before the next GPUI poll.
        if let Some(ticket) = self.notes_live.take().and_then(|token| token.upgrade()) {
            ticket.store(false, std::sync::atomic::Ordering::Release);
        }
        if let Some(ticket) = self.elements_live.take().and_then(|token| token.upgrade()) {
            ticket.store(false, std::sync::atomic::Ordering::Release);
        }
        self.epoch = self.epoch.wrapping_add(1);
        self.changed = true;
    }

    fn unavailable(&mut self) {
        if self.closed { return; }
        self.protected = false;
        self.navigation = None;
        self.failed = true;
        self.loading = false;
        self.invalidate();
    }
}

fn unsafe_character(c: char) -> bool {
    c.is_control() || matches!(c, '\u{200e}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

// Never run a navigation supplied by the page through the address-bar search
// heuristic. Only explicit HTTP(S) URLs can be navigations or redirects.
pub(super) fn web_url(raw: &str, limit: usize) -> Option<Url> {
    if raw.len() > limit * 4 || raw.contains('\\') || raw.chars().any(unsafe_character) {
        return None;
    }
    let (scheme, rest) = raw.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("https") && !scheme.eq_ignore_ascii_case("http") {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.is_empty() || authority.contains('@') || authority.chars().any(char::is_whitespace) {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    (url.has_host() && url.username().is_empty() && url.password().is_none()
        && url.port() != Some(0) && url.as_str().len() <= limit).then_some(url)
}

fn local_address(text: &str) -> bool {
    let host = text.split(['/', '?', '#']).next().unwrap_or_default().to_ascii_lowercase();
    ["localhost", "127.0.0.1", "[::1]"].into_iter().any(|name| {
        host == name || host.strip_prefix(name).and_then(|s| s.strip_prefix(':'))
            .is_some_and(|port| !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()))
    })
}

pub(super) fn explicit_search(text: &str) -> Option<String> {
    let text = text.trim();
    if text.is_empty() || text.encode_utf16().count() > 500 || text.chars().any(unsafe_character) {
        return None;
    }
    let target = search_url(text);
    web_url(&target, MAX_ADDRESS).map(String::from)
}

fn search_url(text: &str) -> String {
    // Match SessionBrowser.tsx's encodeURIComponent, including %20 for spaces.
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut url = String::from("https://www.google.com/search?q=");
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            url.push(b as char);
        } else {
            url.push('%');
            url.push(HEX[(b >> 4) as usize] as char);
            url.push(HEX[(b & 15) as usize] as char);
        }
    }
    url
}

pub(super) fn address(input: &str) -> Option<String> {
    let text = input.trim();
    if text.is_empty() || text.encode_utf16().count() > MAX_ADDRESS
        || text.chars().any(unsafe_character) || text.contains('\\') || text.starts_with('/')
    {
        return None;
    }
    let prefix = text.split_once(':').map(|(prefix, _)| prefix);
    let raw = if prefix.is_some_and(|s| s.eq_ignore_ascii_case("http") || s.eq_ignore_ascii_case("https")) {
        text.to_owned()
    } else if local_address(text) {
        format!("http://{text}")
    } else if text.split(['/', '?', '#']).next().and_then(|authority| authority.rsplit_once(':'))
        .is_some_and(|(host, port)| host.contains('.') && !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit())) {
        // An explicit port on a dotted hostname is not a URI scheme.
        // web_url still validates the host, port and user information.
        format!("https://{text}")
    } else if prefix.is_some_and(|s| {
        s.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
            && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"+.-".contains(&b))
    }) {
        return None;
    } else if text.chars().any(char::is_whitespace) || !text.contains('.') {
        if text.split(['/', '?', '#']).next()?.contains('@') { return None; }
        search_url(text)
    } else {
        format!("https://{text}")
    };
    Some(web_url(&raw, MAX_ADDRESS)?.into())
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn browser_address_accepts_hostname_with_explicit_port() {
    assert_eq!(address("example.com:8443/path").as_deref(), Some("https://example.com:8443/path"));
    assert_eq!(address("localhost:8080").as_deref(), Some("http://localhost:8080/"));
    assert!(address("example.com:99999").is_none());
    assert!(address("user@example.com:8443").is_none());
    assert!(address("javascript:alert(1)").is_none());
    assert!(address("example.com:0").is_none());
    assert!(address("example.com:8443@other.example").is_none());
    assert!(address("example.com:8443\\other.example").is_none());
    assert_eq!(address("example.com:443").as_deref(), Some("https://example.com/"));
    assert_eq!(address("127.0.0.1:8000").as_deref(), Some("http://127.0.0.1:8000/"));
}

// Additional document-side restrictions cover gesture-based clipboard writes
// which do not necessarily raise a WebView2 permission request. Constant script,
// no host data or callable bridge. Native denials are installed independently.
const DOCUMENT_BOUNDARIES: &str = r#"(() => {
  'use strict';
  const lock = (target, name, value) => {
    try { Object.defineProperty(target, name, {value, configurable:false, writable:false}); } catch {}
  };
  lock(Navigator.prototype, 'clipboard', undefined);
  lock(navigator, 'clipboard', undefined);
  if (typeof Clipboard !== 'undefined') {
    for (const method of ['read', 'readText', 'write', 'writeText']) lock(Clipboard.prototype, method, undefined);
  }
  for (const key of ['showOpenFilePicker', 'showDirectoryPicker', 'showSaveFilePicker']) {
    lock(window, key, undefined);
  }
  const apply = Reflect.apply, prevent = Event.prototype.preventDefault, stop = Event.prototype.stopImmediatePropagation;
  const deny = event => { apply(prevent, event, []); apply(stop, event, []); };
  for (const type of ['copy', 'cut', 'paste']) addEventListener(type, deny, true);
  const exec = Document.prototype.execCommand, stringify = String, lower = String.prototype.toLowerCase, trim = String.prototype.trim;
  lock(Document.prototype, 'execCommand', function(command, ...args) {
    const name = stringify(command);
    const key = apply(lower, apply(trim, name, []), []);
    if (key === 'copy' || key === 'cut' || key === 'paste') return false;
    return apply(exec, this, [name, ...args]);
  });
})();"#;

// The bundled SDK has no file-chooser event. Use the same Chromium interception
// as Electron and do not release the blank page until both commands succeeded.
// The completion handler owns a COM clone and an Rc to status until WebView2
// releases it. Calls and callbacks belong to the controller's UI apartment.
// Closing marks status closed before controller teardown, so late completions
// cannot mark a retired controller ready. Native apartment/release behavior
// still requires a Windows lifecycle check.
fn install_picker_guard(web: &ICoreWebView2, state: Shared, enable_page: bool) -> windows::core::Result<()> {
    let (method, params) = if enable_page {
        ("Page.enable", "{}")
    } else {
        ("Page.setInterceptFileChooserDialog", r#"{"enabled":true,"cancel":true}"#)
    };
    let next = web.clone();
    unsafe {
        web.CallDevToolsProtocolMethod(
            &HSTRING::from(method), &HSTRING::from(params),
            &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |result, response| {
                if state.borrow().closed || state.borrow().failed { return Ok(()); }
                let ok = result.is_ok() && response.len() <= 1024
                    && serde_json::from_str::<serde_json::Value>(&response).ok()
                        .is_some_and(|v| v.as_object().is_some_and(|o| o.is_empty()));
                if !ok {
                    state.borrow_mut().unavailable();
                } else if enable_page {
                    if install_picker_guard(&next, state.clone(), false).is_err() {
                        state.borrow_mut().unavailable();
                    }
                } else {
                    let mut status = state.borrow_mut();
                    status.protected = true;
                    status.changed = true;
                }
                Ok(())
            })),
        )
    }
}

pub(super) fn current_source(web: &ICoreWebView2) -> windows::core::Result<String> {
    let mut raw = PWSTR::null();
    unsafe { web.Source(&mut raw)?; }
    Ok(take_pwstr(raw))
}

fn history(web: &ICoreWebView2, state: &Shared) -> windows::core::Result<()> {
    if !state.borrow().ready() { return Ok(()); }
    let mut back = BOOL::default();
    let mut forward = BOOL::default();
    unsafe {
        web.CanGoBack(&mut back)?;
        web.CanGoForward(&mut forward)?;
    }
    let source = current_source(web)?;
    let mut status = state.borrow_mut();
    if !status.ready() { return Ok(()); }
    if let Some(url) = web_url(&source, MAX_ADDRESS) {
        if status.url != url.as_str() {
            status.url = url.into();
            status.invalidate();
        }
    } else if source != "about:blank" && !source.is_empty() {
        status.failed = true;
        status.url.clear();
        status.title.clear();
        status.invalidate();
    }
    status.back = back.as_bool();
    status.forward = forward.as_bool();
    status.changed = true;
    Ok(())
}

fn title(web: &ICoreWebView2, state: &Shared) -> windows::core::Result<()> {
    if !state.borrow().ready() { return Ok(()); }
    let mut raw = PWSTR::null();
    unsafe { web.DocumentTitle(&mut raw)?; }
    let value = take_pwstr(raw);
    let mut status = state.borrow_mut();
    if status.ready() && !status.url.is_empty() {
        status.title = value.chars().take(256).map(|c| if unsafe_character(c) { ' ' } else { c }).collect();
        status.changed = true;
    }
    Ok(())
}

// The webview owns registered handlers for its lifetime. Each handler owns its
// status clone; callback arguments and supplied webview references are used
// only during the callback. Navigation IDs reject superseded completions.
// Registration release is delegated to controller teardown and needs native proof.
fn watch_pages(web: &ICoreWebView2, state: &Shared) -> windows::core::Result<()> {
    unsafe {
        let status = state.clone();
        web.add_NavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut raw = PWSTR::null();
                let mut id = 0;
                let valid = args.Uri(&mut raw).is_ok()
                    && web_url(&take_pwstr(raw), MAX_ADDRESS).is_some()
                    && args.NavigationId(&mut id).is_ok();
                if !status.borrow().ready() || !valid {
                    args.SetCancel(true)?;
                    let mut s = status.borrow_mut();
                    if s.ready() {
                        s.navigation = None;
                        s.loading = false;
                        s.failed = true;
                        s.invalidate();
                    }
                    return Ok(());
                }
                let mut s = status.borrow_mut();
                s.navigation = Some(id);
                s.title.clear();
                s.loading = true;
                s.failed = false;
                s.invalidate();
                Ok(())
            })),
            &mut 0,
        )?;
        let status = state.clone();
        web.add_FrameNavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                // The still image includes child-frame pixels. A navigation
                // there can replace the annotated area without changing the
                // top-level URL, including while a save is being fenced.
                if status.borrow().notes_live.is_some() || status.borrow().elements_live.is_some() { status.borrow_mut().invalidate(); }
                if let Some(args) = args {
                    let mut raw = PWSTR::null();
                    let valid = args.Uri(&mut raw).is_ok() && {
                        let url = take_pwstr(raw);
                        url == "about:blank" || web_url(&url, MAX_ADDRESS).is_some()
                    };
                    if !status.borrow().ready() || !valid { args.SetCancel(true)?; }
                }
                Ok(())
            })),
            &mut 0,
        )?;
        let status = state.clone();
        web.add_FrameNavigationCompleted(
            &NavigationCompletedEventHandler::create(Box::new(move |_, _| {
                // A capture can also begin after a subframe started loading.
                if status.borrow().notes_live.is_some() || status.borrow().elements_live.is_some() { status.borrow_mut().invalidate(); }
                Ok(())
            })),
            &mut 0,
        )?;
        let status = state.clone();
        web.add_SourceChanged(
            &SourceChangedEventHandler::create(Box::new(move |web, _| {
                if status.borrow().ready() { status.borrow_mut().invalidate(); }
                if let Some(web) = web { history(&web, &status)?; }
                Ok(())
            })),
            &mut 0,
        )?;
        let status = state.clone();
        web.add_HistoryChanged(
            &HistoryChangedEventHandler::create(Box::new(move |web, _| {
                // A same-URL pushState or replaceState may still change the
                // target document for a reviewed note.
                if status.borrow().ready() { status.borrow_mut().invalidate(); }
                if let Some(web) = web { history(&web, &status)?; }
                Ok(())
            })),
            &mut 0,
        )?;
        let status = state.clone();
        web.add_DocumentTitleChanged(
            &DocumentTitleChangedEventHandler::create(Box::new(move |web, _| {
                if let Some(web) = web { title(&web, &status)?; }
                Ok(())
            })),
            &mut 0,
        )?;
        let status = state.clone();
        web.add_NavigationCompleted(
            &NavigationCompletedEventHandler::create(Box::new(move |web, args| {
                let (Some(web), Some(args)) = (web, args) else { return Ok(()) };
                let mut id = 0;
                args.NavigationId(&mut id)?;
                if status.borrow().navigation != Some(id) { return Ok(()); }
                let mut success = BOOL::default();
                let mut code = 0;
                let mut error = COREWEBVIEW2_WEB_ERROR_STATUS::default();
                let stopped = args.WebErrorStatus(&mut error).is_ok()
                    && error == COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED;
                let valid = args.IsSuccess(&mut success).is_ok() && success.as_bool()
                    && args.cast::<ICoreWebView2NavigationCompletedEventArgs2>()
                        .and_then(|a| a.HttpStatusCode(&mut code)).is_ok() && code < 400
                    && current_source(&web).ok().and_then(|url| web_url(&url, MAX_ADDRESS)).is_some();
                {
                    let mut s = status.borrow_mut();
                    if !s.ready() || s.navigation != Some(id) { return Ok(()); }
                    s.navigation = None;
                    s.failed = !valid && !stopped;
                    s.loading = false;
                    s.changed = true;
                }
                history(&web, &status)?;
                title(&web, &status)
            })),
            &mut 0,
        )?;
        let status = state.clone();
        web.add_ProcessFailed(
            &ProcessFailedEventHandler::create(Box::new(move |_, _| {
                // A replacement renderer may have lost the interception policy.
                // Require a new isolated controller instead of auto-reloading.
                status.borrow_mut().unavailable();
                Ok(())
            })),
            &mut 0,
        )?;
    }
    Ok(())
}

// Registered handlers capture no borrowed Rust state. Event arguments are
// consumed synchronously on the webview UI apartment and never retained.
// A registration failure aborts installation before navigation is admitted.
fn block_prompts(web: &ICoreWebView2) -> windows::core::Result<()> {
    unsafe {
        web.add_NewWindowRequested(
            &NewWindowRequestedEventHandler::create(Box::new(|_, args| {
                if let Some(args) = args { args.SetHandled(true)?; }
                Ok(())
            })),
            &mut 0,
        )?;
        web.add_PermissionRequested(
            &PermissionRequestedEventHandler::create(Box::new(|_, args| {
                if let Some(args) = args {
                    args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)?;
                    let request = args.cast::<ICoreWebView2PermissionRequestedEventArgs3>()?;
                    request.SetSavesInProfile(false)?;
                    request.SetHandled(true)?;
                }
                Ok(())
            })),
            &mut 0,
        )?;
        web.cast::<ICoreWebView2_4>()?.add_DownloadStarting(
            &DownloadStartingEventHandler::create(Box::new(|_, args| {
                if let Some(args) = args { args.SetCancel(true)?; args.SetHandled(true)?; }
                Ok(())
            })),
            &mut 0,
        )?;
        web.cast::<ICoreWebView2_25>()?.add_SaveAsUIShowing(
            &SaveAsUIShowingEventHandler::create(Box::new(|_, args| {
                if let Some(args) = args {
                    args.SetCancel(true)?;
                    args.SetSuppressDefaultDialog(true)?;
                }
                Ok(())
            })),
            &mut 0,
        )?;
        web.cast::<ICoreWebView2_18>()?.add_LaunchingExternalUriScheme(
            &LaunchingExternalUriSchemeEventHandler::create(Box::new(|_, args| {
                if let Some(args) = args { args.SetCancel(true)?; }
                Ok(())
            })),
            &mut 0,
        )?;
        web.cast::<ICoreWebView2_5>()?.add_ClientCertificateRequested(
            &ClientCertificateRequestedEventHandler::create(Box::new(|_, args| {
                if let Some(args) = args { args.SetCancel(true)?; args.SetHandled(true)?; }
                Ok(())
            })),
            &mut 0,
        )?;
        web.cast::<ICoreWebView2_10>()?.add_BasicAuthenticationRequested(
            &BasicAuthenticationRequestedEventHandler::create(Box::new(|_, args| {
                if let Some(args) = args { args.SetCancel(true)?; }
                Ok(())
            })),
            &mut 0,
        )?;
        web.cast::<ICoreWebView2_14>()?.add_ServerCertificateErrorDetected(
            &ServerCertificateErrorDetectedEventHandler::create(Box::new(|_, args| {
                if let Some(args) = args {
                    args.SetAction(COREWEBVIEW2_SERVER_CERTIFICATE_ERROR_ACTION_CANCEL)?;
                }
                Ok(())
            })),
            &mut 0,
        )?;
    }
    Ok(())
}

// raw and partition are borrowed only for installation on the controller
// apartment. COM methods return owned interface references; UserDataFolder's
// allocated string is consumed by take_pwstr. Registered closures own their
// status and COM clones until WebView2 releases the handlers. No borrowed
// path or raw pointer escapes installation.
fn install(raw: &wry::WebView, partition: &Path, state: Shared) -> Result<(), Error> {
    let web = raw.webview();
    let source = current_source(&web)?;
    if !source.is_empty() && source != "about:blank" {
        return Err("The session browser must start blank.".into());
    }
    unsafe {
        let env = web.cast::<ICoreWebView2_2>()?.Environment()?;
        let mut folder = PWSTR::null();
        env.cast::<ICoreWebView2Environment7>()?.UserDataFolder(&mut folder)?;
        if std::fs::canonicalize(take_pwstr(folder))? != std::fs::canonicalize(partition)? {
            return Err("The session browser does not own its expected storage.".into());
        }
        let mut private = BOOL::default();
        web.cast::<ICoreWebView2_13>()?.Profile()?.IsInPrivateModeEnabled(&mut private)?;
        if !private.as_bool() {
            return Err("The session browser requires an isolated InPrivate profile.".into());
        }
        let settings = web.Settings()?;
        settings.SetIsWebMessageEnabled(false)?;
        settings.SetAreHostObjectsAllowed(false)?;
        settings.SetAreDevToolsEnabled(false)?;
        settings.SetAreDefaultContextMenusEnabled(false)?;
        settings.SetAreDefaultScriptDialogsEnabled(false)?;
        settings.SetIsBuiltInErrorPageEnabled(false)?;
        settings.cast::<ICoreWebView2Settings3>()?.SetAreBrowserAcceleratorKeysEnabled(false)?;
        let forms = settings.cast::<ICoreWebView2Settings4>()?;
        forms.SetIsGeneralAutofillEnabled(false)?;
        forms.SetIsPasswordAutosaveEnabled(false)?;
        raw.controller().cast::<ICoreWebView2Controller4>()?.SetAllowExternalDrop(false)?;
        block_prompts(&web)?;
        watch_pages(&web, &state)?;
        web.cast::<ICoreWebView2_22>()?.AddWebResourceRequestedFilterWithRequestSourceKinds(
            w!("*"), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL, COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
        )?;
        let status = state.clone();
        web.add_WebResourceRequested(
            &WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut uri = PWSTR::null();
                let allowed = status.borrow().ready()
                    && args.Request().and_then(|request| request.Uri(&mut uri)).is_ok() && {
                        let url = take_pwstr(uri);
                        url == "about:blank" || web_url(&url, 64 * 1024).is_some()
                    };
                if !allowed {
                    let response = env.CreateWebResourceResponse(
                        None::<&windows::Win32::System::Com::IStream>,
                        403, w!("Denied"), w!("Content-Type: text/plain\r\nCache-Control: no-store\r\n"),
                    )?;
                    args.SetResponse(&response)?;
                }
                Ok(())
            })),
            &mut 0,
        )?;
        let next = web.clone();
        web.AddScriptToExecuteOnDocumentCreated(
            &HSTRING::from(DOCUMENT_BOUNDARIES),
            &AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(move |result, id| {
                if state.borrow().closed || state.borrow().failed { return Ok(()); }
                if result.is_err() || id.is_empty() || install_picker_guard(&next, state.clone(), true).is_err() {
                    state.borrow_mut().unavailable();
                }
                Ok(())
            })),
        )?;
    }
    Ok(())
}

/// Install on a fresh, hidden controller. The host waits for ready() with its
/// own timeout before navigating. A failed setup never admits web content.
pub(super) fn secure(raw: &wry::WebView, partition: &Path, state: Shared) -> Result<(), Error> {
    let result = install(raw, partition, state.clone());
    if result.is_err() { state.borrow_mut().unavailable(); }
    result
}
