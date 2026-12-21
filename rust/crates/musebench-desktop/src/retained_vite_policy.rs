//! Install policy on a blank InPrivate controller before its first navigation.
use super::{loopback::Kind, Document, Error};
use gpui_kit::App;
use std::{cell::Cell, path::Path, rc::Rc};
use webview2_com::{
    take_pwstr, BasicAuthenticationRequestedEventHandler,
    CallDevToolsProtocolMethodCompletedHandler, ClientCertificateRequestedEventHandler,
    DownloadStartingEventHandler, HistoryChangedEventHandler, LaunchingExternalUriSchemeEventHandler,
    Microsoft::Web::WebView2::Win32::*, NavigationCompletedEventHandler, NavigationStartingEventHandler,
    NewWindowRequestedEventHandler, PermissionRequestedEventHandler, ProcessFailedEventHandler,
    SaveAsUIShowingEventHandler, SourceChangedEventHandler, WebResourceRequestedEventHandler,
};
use windows::{
    core::{w, BOOL, HSTRING, Interface, PWSTR},
    Win32::{System::Com::{CoTaskMemFree, IStream}, UI::Shell::SHCreateMemStream},
};
use wry::WebViewExtWindows;

// WebView calls and their callbacks run on the controller's UI apartment.
// The caller owns the initialized out pointer until it is consumed here,
// including when a failing COM call nevertheless supplied an allocation.
fn consume_web_string(result: windows::core::Result<()>, raw: PWSTR) -> windows::core::Result<String> {
    if let Err(error) = result {
        if !raw.is_null() { unsafe { CoTaskMemFree(Some(raw.0.cast())); } }
        return Err(error);
    }
    Ok(if raw.is_null() { String::new() } else { take_pwstr(raw) })
}

fn source(web: &ICoreWebView2) -> windows::core::Result<String> {
    // The borrowed COM interface stays live for this synchronous call.
    let mut raw = PWSTR::null();
    let result = unsafe { web.Source(&mut raw) };
    consume_web_string(result, raw)
}

// The foreground future owns this guard. Dropping that future also completes
// the deferral and releases its pending slot on the UI apartment.
struct ResourceDeferral {
    deferral: ICoreWebView2Deferral,
    doc: Rc<Document>,
    pending: Rc<Cell<usize>>,
    finished: bool,
}
impl Drop for ResourceDeferral {
    fn drop(&mut self) {
        self.pending.set(self.pending.get().saturating_sub(1));
        if !self.finished && self.doc.gate.owned() {
            self.doc.gate.reject("The local resource request was interrupted.");
        }
        if unsafe { self.deferral.Complete() }.is_err() {
            self.doc.gate.reject("WebView2 could not finish a local resource request.");
        }
    }
}

pub(super) fn install(raw: &wry::WebView, partition: &Path, doc: &Rc<Document>, cx: &App)
    -> Result<(), Error>
{
    let web = raw.webview();
    if !doc.gate.owned() || !matches!(source(&web)?.as_str(), "" | "about:blank") {
        return Err("Preview controller was not blank.".into());
    }
    unsafe {
        let env = web.cast::<ICoreWebView2_2>()?.Environment()?;
        let mut folder = PWSTR::null();
        let result = env.cast::<ICoreWebView2Environment7>()?.UserDataFolder(&mut folder);
        let folder = consume_web_string(result, folder)?;
        let mut private = BOOL::default();
        web.cast::<ICoreWebView2_13>()?.Profile()?.IsInPrivateModeEnabled(&mut private)?;
        if !private.as_bool() || std::fs::canonicalize(folder)? != partition {
            return Err("Preview storage could not be verified.".into());
        }
        let settings = web.Settings()?;
        settings.SetIsWebMessageEnabled(false)?;
        settings.SetAreHostObjectsAllowed(false)?;
        settings.SetAreDevToolsEnabled(false)?;
        settings.SetAreDefaultScriptDialogsEnabled(false)?;
        settings.SetAreDefaultContextMenusEnabled(false)?;
        settings.SetIsBuiltInErrorPageEnabled(false)?;
        settings.cast::<ICoreWebView2Settings3>()?.SetAreBrowserAcceleratorKeysEnabled(false)?;
        let forms = settings.cast::<ICoreWebView2Settings4>()?;
        forms.SetIsGeneralAutofillEnabled(false)?;
        forms.SetIsPasswordAutosaveEnabled(false)?;
        raw.controller().cast::<ICoreWebView2Controller4>()?.SetAllowExternalDrop(false)?;
        deny_prompts(&web)?;
        navigation(&web, doc)?;
        resources(&web, env, doc, cx)?;
        guard_picker(&web, doc.clone(), true)?;
    }
    Ok(())
}

// WebView2 has no native file chooser event in the bundled SDK. Keep the
// controller blank until the same guard used by session browsing is active.
fn guard_picker(web: &ICoreWebView2, doc: Rc<Document>, enable: bool) -> windows::core::Result<()> {
    let (method, params) = if enable {
        ("Page.enable", "{}")
    } else {
        ("Page.setInterceptFileChooserDialog", r#"{"enabled":true,"cancel":true}"#)
    };
    let next = web.clone();
    unsafe {
        web.CallDevToolsProtocolMethod(
            &HSTRING::from(method), &HSTRING::from(params),
            &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |result, reply| {
                let ok = result.is_ok() && reply.len() <= 1024
                    && serde_json::from_str::<serde_json::Value>(&reply).ok()
                        .is_some_and(|v| v.as_object().is_some_and(|m| m.is_empty()));
                if !ok || !doc.gate.owned() {
                    doc.gate.reject("WebView2 did not confirm the private file dialog policy.");
                } else if enable {
                    if guard_picker(&next, doc.clone(), false).is_err() { doc.gate.reject("File dialog protection could not be enabled."); }
                } else if doc.navigate(&next).is_err() {
                    doc.gate.reject("The local viewer could not navigate.");
                }
                Ok(())
            })),
        )
    }
}

fn navigation(web: &ICoreWebView2, document: &Rc<Document>) -> windows::core::Result<()> {
    unsafe {
        let doc = document.clone();
        web.add_NavigationStarting(&NavigationStartingEventHandler::create(Box::new(move |_, args| {
            doc.reset();
            let Some(args) = args else { doc.gate.revoke(); return Ok(()); };
            let mut raw = PWSTR::null();
            let mut id = 0;
            let mut redirected = BOOL::default();
            let result = args.Uri(&mut raw);
            let path = consume_web_string(result, raw).ok().and_then(|uri|
                doc.gate.target(&uri).map(str::to_owned));
            if let Some(path) = path.filter(|_| doc.gate.owned()
                && args.IsRedirected(&mut redirected).is_ok() && !redirected.as_bool()
                && args.NavigationId(&mut id).is_ok())
            {
                *doc.requested.borrow_mut() = path;
                doc.navigation.set(Some(id));
            } else {
                doc.gate.reject("The local viewer blocked an unexpected navigation or redirect.");
                args.SetCancel(true)?;
            }
            Ok(())
        })), &mut 0)?;
        let doc = document.clone();
        web.add_NavigationCompleted(&NavigationCompletedEventHandler::create(Box::new(move |web, args| {
            let mut id = 0;
            let mut success = BOOL::default();
            let mut code = 0;
            let valid = args.is_some_and(|a| a.NavigationId(&mut id).is_ok()
                && a.IsSuccess(&mut success).is_ok() && success.as_bool()
                && a.cast::<ICoreWebView2NavigationCompletedEventArgs2>()
                    .and_then(|a| a.HttpStatusCode(&mut code)).is_ok() && code == 200)
                && doc.gate.owned() && doc.navigation.get() == Some(id)
                && doc.delivered.get() == Some(id)
                && web.and_then(|w| source(&w).ok()).is_some_and(|url| doc.gate.target(&url).is_some());
            if valid {
                doc.ready.set(true);
            } else {
                doc.gate.reject(if doc.delivered.get() != Some(id) {
                    "The local document did not match the reviewed navigation."
                } else if !success.as_bool() {
                    "The local viewer did not finish loading the supplied page."
                } else if code != 200 {
                    "WebView2 did not confirm a successful local response."
                } else {
                    "The loaded address did not match the local preview."
                });
            }
            Ok(())
        })), &mut 0)?;
        let doc = document.clone();
        web.add_SourceChanged(&SourceChangedEventHandler::create(Box::new(move |web, args| {
            doc.gate.invalidate();
            let mut new = BOOL::default();
            if !args.is_some_and(|args| args.IsNewDocument(&mut new).is_ok())
                || !doc.gate.owned() || doc.navigation.get().is_none()
                || new.as_bool() && doc.ready.get()
                || !web.and_then(|w| source(&w).ok()).is_some_and(|url| doc.gate.target(&url).is_some())
            {
                doc.gate.reject("The displayed document changed outside the selected Vite preview.");
            }
            Ok(())
        })), &mut 0)?;
        let gate = document.gate.clone();
        web.add_HistoryChanged(&HistoryChangedEventHandler::create(Box::new(move |_, _| {
            gate.invalidate();
            Ok(())
        })), &mut 0)?;
        let gate = document.gate.clone();
        web.add_ProcessFailed(&ProcessFailedEventHandler::create(Box::new(move |_, _| {
            gate.revoke();
            Ok(())
        })), &mut 0)?;
    }
    Ok(())
}

fn resources(
    web: &ICoreWebView2, env: ICoreWebView2Environment, document: &Rc<Document>, cx: &App,
) -> windows::core::Result<()> {
    let worker = cx.background_executor().clone();
    let ui = cx.foreground_executor().clone();
    let pending = Rc::new(Cell::new(0usize));
    let doc = document.clone();
    unsafe {
        web.cast::<ICoreWebView2_22>()?.AddWebResourceRequestedFilterWithRequestSourceKinds(
            w!("*"), COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL, COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
        )?;
        web.add_WebResourceRequested(&WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
            let Some(args) = args else { doc.gate.revoke(); return Ok(()); };
            // Default to a native denial before decoding any untrusted fields.
            let blocked = env.CreateWebResourceResponse(
                None::<&IStream>, 403, w!("Denied"), w!("Content-Type: text/plain\r\nCache-Control: no-store\r\n"),
            ).and_then(|r| args.SetResponse(&r));
            if blocked.is_err() { doc.gate.revoke(); return blocked; }
            let Some(id) = doc.navigation.get() else { return Ok(()); };
            if !doc.gate.owned() { return Ok(()); }
            let mut kind = COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL;
            args.ResourceContext(&mut kind)?;
            let kind = match kind {
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT => Kind::Document,
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT => Kind::Script,
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_STYLESHEET => Kind::Stylesheet,
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT
                | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH
                | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST => Kind::Asset,
                _ => return Ok(()),
            };
            let main = kind == Kind::Document;
            let code = matches!(kind, Kind::Script | Kind::Stylesheet);
            let request = args.Request()?;
            let mut raw = PWSTR::null();
            let result = request.Uri(&mut raw);
            let url = consume_web_string(result, raw)?;
            let mut raw = PWSTR::null();
            let result = request.Method(&mut raw);
            let method = consume_web_string(result, raw)?;
            let path = doc.gate.target(&url);
            if method != "GET" || path.is_none() || pending.get() >= 64
                || main && (doc.delivered.get().is_some() || path != Some(doc.requested.borrow().as_str()))
            {
                if main || code { doc.gate.reject(if main {
                    "The local page requested a different document."
                } else {
                    "A script or stylesheet requested a blocked address."
                }); }
                return Ok(());
            }
            let deferral = args.GetDeferral()?;
            let gate = doc.gate.clone();
            let work = worker.spawn(async move { gate.fetch(&url, kind) });
            let doc = doc.clone();
            let pending = pending.clone();
            let env = env.clone();
            let args = args.clone();
            pending.set(pending.get() + 1);
            let mut completion = ResourceDeferral { deferral, doc: doc.clone(), pending, finished: false };
            ui.spawn(async move {
                let resource = work.await;
                if doc.navigation.get() == Some(id) && doc.gate.owned() {
                    let supplied = resource.is_some_and(|resource| {
                        let Some(stream) = SHCreateMemStream(Some(&resource.bytes)) else { return false; };
                        env.CreateWebResourceResponse(&stream, 200, w!("OK"), &HSTRING::from(resource.headers))
                            .and_then(|r| args.SetResponse(&r)).is_ok()
                    });
                    if !supplied && (main || code) {
                        doc.gate.reject(match kind {
                            Kind::Document => "Vite did not return a usable HTML document.",
                            Kind::Script => "Vite did not return a usable JavaScript module.",
                            Kind::Stylesheet => "Vite did not return a usable stylesheet.",
                            Kind::Asset => unreachable!(),
                        });
                    }
                    if supplied && main { doc.delivered.set(Some(id)); }
                }
                completion.finished = true;
                drop(completion);
            }).detach();
            Ok(())
        })), &mut 0)?;
    }
    Ok(())
}

fn deny_prompts(web: &ICoreWebView2) -> windows::core::Result<()> {
    unsafe {
        web.add_FrameNavigationStarting(&NavigationStartingEventHandler::create(Box::new(|_, args| {
            if let Some(a) = args { a.SetCancel(true)?; }
            Ok(())
        })), &mut 0)?;
        web.add_NewWindowRequested(&NewWindowRequestedEventHandler::create(Box::new(|_, args| {
            if let Some(a) = args { a.SetHandled(true)?; }
            Ok(())
        })), &mut 0)?;
        web.add_PermissionRequested(&PermissionRequestedEventHandler::create(Box::new(|_, args| {
            if let Some(a) = args {
                a.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)?;
                let request = a.cast::<ICoreWebView2PermissionRequestedEventArgs3>()?;
                request.SetSavesInProfile(false)?;
                request.SetHandled(true)?;
            }
            Ok(())
        })), &mut 0)?;
        web.cast::<ICoreWebView2_4>()?.add_DownloadStarting(
            &DownloadStartingEventHandler::create(Box::new(|_, args| {
                if let Some(a) = args { a.SetCancel(true)?; a.SetHandled(true)?; }
                Ok(())
            })), &mut 0,
        )?;
        web.cast::<ICoreWebView2_25>()?.add_SaveAsUIShowing(
            &SaveAsUIShowingEventHandler::create(Box::new(|_, args| {
                if let Some(a) = args { a.SetCancel(true)?; a.SetSuppressDefaultDialog(true)?; }
                Ok(())
            })), &mut 0,
        )?;
        web.cast::<ICoreWebView2_18>()?.add_LaunchingExternalUriScheme(
            &LaunchingExternalUriSchemeEventHandler::create(Box::new(|_, args| {
                if let Some(a) = args { a.SetCancel(true)?; }
                Ok(())
            })), &mut 0,
        )?;
        web.cast::<ICoreWebView2_5>()?.add_ClientCertificateRequested(
            &ClientCertificateRequestedEventHandler::create(Box::new(|_, args| {
                if let Some(a) = args { a.SetCancel(true)?; a.SetHandled(true)?; }
                Ok(())
            })), &mut 0,
        )?;
        web.cast::<ICoreWebView2_10>()?.add_BasicAuthenticationRequested(
            &BasicAuthenticationRequestedEventHandler::create(Box::new(|_, args| {
                if let Some(a) = args { a.SetCancel(true)?; }
                Ok(())
            })), &mut 0,
        )?;
    }
    Ok(())
}
