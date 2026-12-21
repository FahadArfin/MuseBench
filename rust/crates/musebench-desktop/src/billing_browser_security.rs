use super::*;
use webview2_com::{
    take_pwstr, DownloadStartingEventHandler, LaunchingExternalUriSchemeEventHandler,
    NavigationCompletedEventHandler, NavigationStartingEventHandler,
    NewWindowRequestedEventHandler, PermissionRequestedEventHandler,
    WebResourceRequestedEventHandler, WindowCloseRequestedEventHandler,
};
use windows::core::{w, BOOL, PWSTR};

/// Installed on the blank, hidden controller before its first remote navigation.
pub(super) fn secure(
    raw: &wry::WebView,
    partition: &std::path::Path,
    state: Rc<RefCell<PageState>>,
    routes: Routes,
    destination: Destination,
) -> Result<(), BrowserError> {
    // Called on the UI thread before navigation. The caller owns the Wry
    // controller; these COM references live through this synchronous setup.
    // Registered handlers are retained by WebView2 until controller closure.
    let web = raw.webview();
    unsafe {
        let env = web.cast::<ICoreWebView2_2>()?.Environment()?;
        let mut folder = PWSTR::null();
        env.cast::<ICoreWebView2Environment7>()?
            .UserDataFolder(&mut folder)?;
        // The successful COM call transfers its task-allocated string here.
        // A null result cannot establish profile isolation.
        if folder.is_null() {
            return Err("The billing browser did not return its isolated profile".into());
        }
        if std::fs::canonicalize(take_pwstr(folder))? != partition {
            return Err("The billing browser did not use its isolated profile".into());
        }
        let settings = web.Settings()?;
        settings.SetIsWebMessageEnabled(false)?;
        settings.SetAreHostObjectsAllowed(false)?;
        settings.SetAreDevToolsEnabled(false)?;
        settings.SetAreDefaultScriptDialogsEnabled(false)?;
        settings.SetAreDefaultContextMenusEnabled(false)?;
        let form_settings = settings.cast::<ICoreWebView2Settings4>()?;
        form_settings.SetIsPasswordAutosaveEnabled(false)?;
        form_settings.SetIsGeneralAutofillEnabled(false)?;
        settings
            .cast::<ICoreWebView2Settings3>()?
            .SetAreBrowserAcceleratorKeysEnabled(false)?;
        raw.controller()
            .cast::<ICoreWebView2Controller4>()?
            .SetAllowExternalDrop(false)?;
        let s = state.clone();
        let policy = routes.clone();
        web.add_NavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    let mut uri = PWSTR::null();
                    args.Uri(&mut uri)?;
                    let mut s = s.borrow_mut();
                    let url=take_pwstr(uri);
                    s.link.revoke();
                    s.revision = s.revision.wrapping_add(1);
                    s.loading=false;
                s.reader_committed=false;
                    if s.closed || !reader::allows(&policy,destination,&url) {
                        args.SetCancel(true)?;
                        #[cfg(test)]
                        {
                            s.blocked_navigations += 1;
                        }
                        if !s.closed {
                            s.notice = "This address cannot open inside Meta checkout.";
                        }
                    } else {
                        s.loading=true;
                        args.NavigationId(&mut s.navigation)?;
                        s.notice = if destination==Destination::Reader {"Loading Meta billing…"} else {"Loading Meta checkout…"};
                    }
                    s.changed = true;
                }
                Ok(())
            })),
            &mut 0,
        )?;
        let s = state.clone();
        let policy = routes.clone();
        web.add_FrameNavigationStarting(
            &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    let mut uri = PWSTR::null();
                    args.Uri(&mut uri)?;
                    let uri = take_pwstr(uri);
                    s.borrow_mut().link.revoke();
                    // Empty frames have no host authority; every actual remote frame
                    // receives exactly the same checkout document allowlist.
                    if s.borrow().closed || (uri != "about:blank" && !reader::allows(&policy,destination,&uri)) {
                        args.SetCancel(true)?;
                    }
                }
                Ok(())
            })),
            &mut 0,
        )?;
        let s = state.clone();
        let policy = routes.clone();
        web.add_NewWindowRequested(
            &NewWindowRequestedEventHandler::create(Box::new(move |web, args| {
                if let Some(args) = args {
                    args.SetHandled(true)?; // No unowned native browser or OS launch.
                    if destination==Destination::Reader {return Ok(());}
                    if let Some(web) = web {
                        let mut uri = PWSTR::null();
                        args.Uri(&mut uri)?;
                        let target = take_pwstr(uri);
                        let mut current = PWSTR::null();
                        web.Source(&mut current)?;
                        if !s.borrow().closed
                            && policy.allows(&take_pwstr(current))
                            && policy.allows(&target)
                        {
                            web.Navigate(&HSTRING::from(target))?;
                        } else if !s.borrow().closed {
                            let mut s = s.borrow_mut();
                            s.notice = "The checkout pop-up was blocked.";
                            s.changed = true;
                        }
                    }
                }
                Ok(())
            })),
            &mut 0,
        )?;
        let s = state.clone();
        let policy = routes.clone();
        web.add_NavigationCompleted(&NavigationCompletedEventHandler::create(Box::new(move |web, args| {
            if let (Some(web), Some(args)) = (web, args) {
                let mut navigation = 0; args.NavigationId(&mut navigation)?;
                let mut s = s.borrow_mut();
                if s.closed || navigation != s.navigation { return Ok(()) }
                let mut ok = BOOL::default(); args.IsSuccess(&mut ok)?;
                let mut uri = PWSTR::null(); web.Source(&mut uri)?;
                let url = take_pwstr(uri);
                let mut status = 0;
                args.cast::<ICoreWebView2NavigationCompletedEventArgs2>()?.HttpStatusCode(&mut status)?;
                s.loading=false;
                s.reader_committed=ok.as_bool() && status<400 && reader::allows(&policy,destination,&url);
                s.notice = if destination==Destination::Reader {
                    if s.reader_committed {"Meta billing reader. Return to Overview to refresh billing amounts."} else {"Meta billing could not load."}
                } else if ok.as_bool() && status < 400 && policy.allows(&url) {
                    "Meta owns this checkout. Closing it does not confirm a purchase."
                } else { "Meta checkout could not load. Close this window and use Open in browser to continue." };
                s.host = url::Url::parse(&url).ok().filter(|_| policy.allows(&url))
                    .and_then(|u| u.host_str().map(str::to_owned)).unwrap_or_default();
                s.changed = true;
            }
            Ok(())
        })), &mut 0)?;
        web.add_PermissionRequested(
            &PermissionRequestedEventHandler::create(Box::new(|_, args| {
                if let Some(args) = args {
                    args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)?;
                    args.cast::<ICoreWebView2PermissionRequestedEventArgs3>()?
                        .SetSavesInProfile(false)?;
                }
                Ok(())
            })),
            &mut 0,
        )?;
        web.cast::<ICoreWebView2_4>()?.add_DownloadStarting(
            &DownloadStartingEventHandler::create(Box::new(|_, args| {
                if let Some(args) = args {
                    args.SetCancel(true)?;
                    args.SetHandled(true)?;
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
        // Reuse the existing native browser's public HTTPS resource boundary for
        // checkout CDNs. This is not document navigation authority; localhost,
        // private literal addresses, file/custom schemes are never host IO.
        web.cast::<ICoreWebView2_22>()?
            .AddWebResourceRequestedFilterWithRequestSourceKinds(
                w!("*"),
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
            )?;
        web.add_WebResourceRequested(
            &WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    let mut uri = PWSTR::null();
                    args.Request()?.Uri(&mut uri)?;
                    let uri = take_pwstr(uri);
                    if uri != "about:blank" && !routes.resource(&uri) {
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
        web.add_WindowCloseRequested(
            &WindowCloseRequestedEventHandler::create(Box::new(move |_, _| {
                let mut s = state.borrow_mut();
                if destination==Destination::Reader {s.hide_requested=true;} else {s.close_requested=true;}
                s.changed = true;
                Ok(())
            })),
            &mut 0,
        )?;
    }
    Ok(())
}
