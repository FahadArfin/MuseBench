//! Print a reviewed Work document in a hidden WebView with background-network access disabled.
use raw_window_handle::{
    HandleError, HasWindowHandle, RawWindowHandle, Win32WindowHandle, WindowHandle,
};
use serde::Deserialize;
use std::{
    cell::Cell,
    num::NonZeroIsize,
    path::Path,
    rc::Rc,
    time::{Duration, Instant},
};
use webview2_com::{
    DownloadStartingEventHandler, Microsoft::Web::WebView2::Win32::*,
    NavigationCompletedEventHandler, NavigationStartingEventHandler,
    PermissionRequestedEventHandler, WebResourceRequestedEventHandler,
};
use windows::{
    Win32::{
        Foundation::HWND,
        System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize, IStream},
        UI::WindowsAndMessaging::*,
    },
    core::{BOOL, HSTRING, Interface, PWSTR, w},
};
use wry::{WebViewBuilder, WebViewBuilderExtWindows, WebViewExtWindows};

// A closed WebView controller can leave its private browser running briefly.
static ARTBOARD_BROWSERS: std::sync::Mutex<Vec<std::os::windows::io::OwnedHandle>> =
    std::sync::Mutex::new(Vec::new());

fn browser_is_running(process: &std::os::windows::io::OwnedHandle) -> bool {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::{Foundation::{HANDLE,WAIT_OBJECT_0},System::Threading::WaitForSingleObject};
    unsafe { WaitForSingleObject(HANDLE(process.as_raw_handle()), 0) != WAIT_OBJECT_0 }
}

pub(crate) fn artboard_browsers_running() -> bool {
    let mut browsers = ARTBOARD_BROWSERS.lock().unwrap_or_else(|err| err.into_inner());
    browsers.retain(browser_is_running);
    !browsers.is_empty()
}

fn retain_artboard_browser(web: &ICoreWebView2) -> Result<(), String> {
    use std::os::windows::io::{FromRawHandle,OwnedHandle};
    use windows::Win32::System::Threading::{OpenProcess,PROCESS_SYNCHRONIZE};
    let mut pid=0;
    unsafe {web.BrowserProcessId(&mut pid)}.map_err(|_| "Artboard browser identity unavailable")?;
    if pid == 0 {return Err("Artboard browser identity unavailable".into());}
    let process=unsafe {OpenProcess(PROCESS_SYNCHRONIZE,false,pid)}.map_err(|_| "Artboard browser handle unavailable")?;
    let process=unsafe {OwnedHandle::from_raw_handle(process.0)};
    let mut confirmed=0;
    unsafe {web.BrowserProcessId(&mut confirmed)}.map_err(|_| "Artboard browser changed")?;
    if confirmed != pid {return Err("Artboard browser changed".into());}
    let mut browsers=ARTBOARD_BROWSERS.lock().unwrap_or_else(|err| err.into_inner());
    browsers.retain(browser_is_running);
    browsers.push(process);
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct Input {
    html: String,
    page_width_points: f64,
    page_height_points: f64,
    #[serde(default)]
    page_ranges: String,
    #[serde(default)]
    expected_images: u32,
    #[serde(default)]
    expected_charts: u32,
}
struct Owner(HWND);
impl HasWindowHandle for Owner {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let handle = Win32WindowHandle::new(
            NonZeroIsize::new(self.0.0 as isize).ok_or(HandleError::Unavailable)?,
        );
        Ok(unsafe { WindowHandle::borrow_raw(RawWindowHandle::Win32(handle)) })
    }
}
fn pump() {
    let mut msg = MSG::default();
    for _ in 0..128 {
        if !unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
            break;
        }
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}
pub(crate) fn wait_until<T>(
    deadline: Instant,
    mut f: impl FnMut() -> Option<T>,
) -> Result<T, String> {
    loop {
        pump();
        if let Some(value) = f() {
            return Ok(value);
        }
        if Instant::now() >= deadline {
            return Err("native PDF helper deadline".into());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}
pub(crate) fn print_document(
    dir: &Path,
    html: musebench_core::work::document_print::PrintHtml,
    page_ranges: String,
) -> Result<Vec<u8>, String> {
    let input = Input {
        html: html.html,
        page_width_points: html.width,
        page_height_points: html.height,
        page_ranges,
        expected_images: html.images,
        expected_charts: html.charts,
    };
    render(dir, input)
}
pub(crate) fn render(dir: &Path, input: Input) -> Result<Vec<u8>, String> {
    if !input.html.starts_with("<!doctype html>")
        || !input.html.contains("default-src 'none'")
        || input.html.len() > 2 * 1024 * 1024
        || input.expected_images > 32
    {
        return Err("PDF input policy rejected".into());
    }
    restricted(dir, &input.html, Output::Pdf(&input))
}
#[path = "ordinary_avif_chromium.rs"]
pub(crate) mod avif;

pub(crate) fn render_legacy(dir:&Path,job:&musebench_core::work::legacy_output::Render,deadline:Instant,current:&dyn Fn()->bool,send:&dyn Fn(image::RgbaImage)->Result<(),String>)->Result<Vec<u8>,String>{
    let capture=crate::work_artboard_capture::legacy::Legacy{job,deadline,current,send};
    restricted(dir,&job.html,Output::Legacy(&capture))
}
enum Output<'a> {
    Legacy(&'a crate::work_artboard_capture::legacy::Legacy<'a>),
    Avif(&'a avif::Request),
    Pdf(&'a Input),
    Artboard(&'a crate::work_artboard_capture::Job),
}
pub(crate) fn render_artboard(
    dir: &Path,
    job: &crate::work_artboard_capture::Job,
) -> Result<Vec<u8>, String> {
    restricted(dir, &job.html, Output::Artboard(job))
}
fn complete_window_cleanup<T>(result: Result<T, String>, destroyed: bool) -> Result<T, String> {
    match result {
        Err(error) => Err(error),
        Ok(value) if destroyed => Ok(value),
        Ok(_) => Err("PDF owner window cleanup failed".into()),
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn window_cleanup_failure_is_reported_without_masking_render_error() {
    assert_eq!(complete_window_cleanup(Ok::<_, String>(7), true), Ok(7));
    assert_eq!(complete_window_cleanup(Ok::<_, String>(7), false), Err("PDF owner window cleanup failed".into()));
    assert_eq!(complete_window_cleanup::<()>(Err("render failed".into()), false), Err("render failed".into()));
}
fn restricted(dir: &Path, html: &str, output: Output<'_>) -> Result<Vec<u8>, String> {
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED)
            .ok()
            .map_err(|_| "COM unavailable")?;
    }
    let result = (|| {
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                w!("MuseBench private PDF"),
                WS_OVERLAPPED,
                0,
                0,
                900,
                900,
                None,
                None,
                None,
                None,
            )
        }
        .map_err(|_| "PDF owner unavailable")?;
        let owner = Owner(hwnd);
        let inner = (|| {
            let storage = if matches!(output, Output::Avif(_)) { dir.to_owned() } else { dir.join("webview-profile") };
            let mut context = wry::WebContext::new(Some(storage));
            let builder = WebViewBuilder::new_with_web_context(&mut context);
            let builder = if matches!(output, Output::Avif(_)) {
                builder.with_additional_browser_args(r#"--force-color-profile=srgb --disable-background-networking --disable-component-update --disable-sync --no-first-run --host-resolver-rules="MAP * ~NOTFOUND""#)
            } else { builder };
            let view = builder
                .without_host_ipc()
                // The top-level owner is never shown. An active child compositor is
                // needed to produce a color/alpha raster frame on that hidden owner.
                .with_visible(matches!(output, Output::Artboard(_) | Output::Avif(_) | Output::Legacy(_)))
                .with_focused(false)
                .with_devtools(false)
                .with_clipboard(false)
                .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
                .with_download_started_handler(|_, _| false)
                .build_as_child(&owner)
                .map_err(|_| "PDF WebView unavailable")?;
            let native = view.webview();
            if matches!(output, Output::Artboard(_)) {retain_artboard_browser(&native)?;}
            if let Output::Avif(job)=output {job.bind_process(&native)?;}
            let environment = view.environment();
            let complete = Rc::new(Cell::new(None::<bool>));
            let navigation_count = Rc::new(Cell::new(0u8));
            unsafe {
                let settings = native.Settings().map_err(|_| "PDF settings unavailable")?;
                // The printer reads layout through WebView2; scripts stay disabled.
                settings
                    .SetIsScriptEnabled(false)
                    .map_err(|_| "PDF script policy unavailable")?;
                settings
                    .SetIsWebMessageEnabled(false)
                    .map_err(|_| "PDF messages unavailable")?;
                settings
                    .SetAreHostObjectsAllowed(false)
                    .map_err(|_| "PDF host objects unavailable")?;
                settings
                    .SetAreDefaultScriptDialogsEnabled(false)
                    .map_err(|_| "PDF dialogs unavailable")?;
                native
                    .cast::<ICoreWebView2_22>()
                    .map_err(|_| "PDF resource filter unavailable")?
                    .AddWebResourceRequestedFilterWithRequestSourceKinds(
                        w!("*"),
                        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                        COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
                    )
                    .map_err(|_| "PDF resource filter failed")?;
                let mut token = 0;
                let env = environment.clone();
                let image = match output {Output::Avif(job)=>Some(job.clone()),_=>None};
                native
                    .add_WebResourceRequested(
                        &WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                            if let Some(args) = args {
                                if let Some(image) = &image {
                                    if let Some(reply) = image.response(&args, &env)? {
                                        args.SetResponse(&reply)?;
                                        return Ok(());
                                    }
                                }
                                let response = env.CreateWebResourceResponse(
                                    None::<&IStream>,
                                    403,
                                    w!("Denied"),
                                    w!("Content-Type: text/plain\r\nCache-Control: no-store\r\n"),
                                )?;
                                args.SetResponse(&response)?;
                            }
                            Ok(())
                        })),
                        &mut token,
                    )
                    .map_err(|_| "PDF resource handler failed")?;
                let count = navigation_count.clone();
                native
                    .add_NavigationStarting(
                        &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                            if let Some(args) = args {
                                let mut raw = PWSTR::null();
                                args.Uri(&mut raw)?;
                                let uri = webview2_com::take_pwstr(raw);
                                let n = count.get();
                                count.set(n.saturating_add(1));
                                let initial =
                                    uri == "about:blank" || uri.starts_with("data:text/html");
                                eprintln!(
                                    "native-pdf-navigation: start count={n} initial={initial}"
                                );
                                if n != 0 || !initial {
                                    args.SetCancel(true)?;
                                }
                            }
                            Ok(())
                        })),
                        &mut token,
                    )
                    .map_err(|_| "PDF navigation handler failed")?;
                native
                    .add_FrameNavigationStarting(
                        &NavigationStartingEventHandler::create(Box::new(|_, args| {
                            if let Some(args) = args {
                                args.SetCancel(true)?;
                            }
                            Ok(())
                        })),
                        &mut token,
                    )
                    .map_err(|_| "PDF frame policy failed")?;
                native
                    .add_PermissionRequested(
                        &PermissionRequestedEventHandler::create(Box::new(|_, args| {
                            if let Some(args) = args {
                                args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)?;
                                args.cast::<ICoreWebView2PermissionRequestedEventArgs3>()?
                                    .SetSavesInProfile(false)?;
                            }
                            Ok(())
                        })),
                        &mut token,
                    )
                    .map_err(|_| "PDF permission policy failed")?;
                native
                    .cast::<ICoreWebView2_4>()
                    .map_err(|_| "PDF download policy unavailable")?
                    .add_DownloadStarting(
                        &DownloadStartingEventHandler::create(Box::new(|_, args| {
                            if let Some(args) = args {
                                args.SetCancel(true)?;
                                args.SetHandled(true)?;
                            }
                            Ok(())
                        })),
                        &mut token,
                    )
                    .map_err(|_| "PDF download policy failed")?;
                let done = complete.clone();
                native
                    .add_NavigationCompleted(
                        &NavigationCompletedEventHandler::create(Box::new(move |_, args| {
                            if let Some(args) = args {
                                let mut ok = BOOL::default();
                                args.IsSuccess(&mut ok)?;
                                let mut status = COREWEBVIEW2_WEB_ERROR_STATUS::default();
                                args.WebErrorStatus(&mut status)?;
                                eprintln!(
                                    "native-pdf-navigation: completed success={} status={}",
                                    ok.as_bool(),
                                    status.0
                                );
                                done.set(Some(ok.as_bool()));
                            }
                            Ok(())
                        })),
                        &mut token,
                    )
                    .map_err(|_| "PDF completion handler failed")?;
                match output {
                    Output::Avif(job)=>job.configure(&native)?,
                    Output::Artboard(job)=>job.configure(&native,Instant::now()+Duration::from_secs(10))?,
                    Output::Legacy(job)=>job.prepare(&native)?, _=>(),
                }
                native
                    .NavigateToString(&HSTRING::from(html))
                    .map_err(|_| "PDF navigation failed")?;
            }
            let deadline = match output {Output::Avif(job)=>job.until,Output::Legacy(job)=>job.deadline,_=>Instant::now()+Duration::from_secs(45)};
            if !wait_until(deadline, || complete.get())? {
                return Err("PDF document load failed".into());
            }
            let bytes = match output {
                Output::Legacy(job)=>job.capture(&native)?,
                Output::Avif(job) => job.capture(&native)?,
                Output::Artboard(job) => job.capture(&native, deadline)?,
                Output::Pdf(input) => {
                    let page_count = crate::work_pdf_layout::inspect(
                        &native,
                        input.expected_images,
                        input.expected_charts,
                        deadline,
                    )?;
                    // Parent supplies canonical, sorted, unique 1-based page numbers.
                    // Recheck against the actual loaded document before printing.
                    if input.page_ranges.len() > 20_000 {
                        return Err("PDF page range exceeds bound".into());
                    }
                    let mut last = 0u64;
                    if !input.page_ranges.is_empty() {
                        for part in input.page_ranges.split(',') {
                            let n = part.parse::<u64>().map_err(|_| "PDF page range invalid")?;
                            if n == 0 || n > page_count || n <= last || n.to_string() != part {
                                return Err("PDF page range invalid".into());
                            }
                            last = n;
                        }
                    }
                    if let Some(tagged) = crate::work_pdf_stream::tagged_print(
                        &native, input.page_width_points, input.page_height_points, &input.page_ranges, deadline,
                    )? {
                        tagged
                    } else {
                        let pending = crate::work_pdf_stream::print_loaded_restricted_view(
                            &environment,
                            &native,
                            input.page_width_points,
                            input.page_height_points,
                            &input.page_ranges,
                        )
                        .map_err(str::to_owned)?;
                        wait_until(deadline, || pending.borrow_mut().take())?.map_err(str::to_owned)?
                    }
                }
            };
            unsafe {
                view.controller()
                    .Close()
                    .map_err(|_| "PDF view close failed")?;
            }
            drop(view);
            Ok(bytes)
        })();
        let destroyed = unsafe { DestroyWindow(hwnd) }.is_ok();
        complete_window_cleanup(inner, destroyed)
    })();
    unsafe {
        CoUninitialize();
    }
    result
}
