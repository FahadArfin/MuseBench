//! One fixed, in-memory image resource in a script-disabled private WebView.
use super::*;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::sync::{Mutex, mpsc};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use webview2_com::CallDevToolsProtocolMethodCompletedHandler;
use windows::Win32::UI::Shell::SHCreateMemStream;
use windows::Win32::{
    Foundation::{HANDLE, WAIT_OBJECT_0},
    System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, WaitForSingleObject,
    },
};

// WebView2 needs a regular DOS or UNC path. Removing the extended prefix
// from a UNC path must retain its leading pair of separators.
fn avif_folder_path(path: &str) -> std::borrow::Cow<'_, str> {
    if let Some(unc) = path.strip_prefix(r"\\?\UNC\") {
        std::borrow::Cow::Owned(format!(r"\\{unc}"))
    } else {
        std::borrow::Cow::Borrowed(path.strip_prefix(r"\\?\").unwrap_or(path))
    }
}

const URL: &str = "https://musebench-avif.invalid/image";
const HTML: &str = r#"<!doctype html><meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src https://musebench-avif.invalid; style-src 'unsafe-inline'; script-src 'none'; connect-src 'none'; object-src 'none'; frame-src 'none'; base-uri 'none'"><style>html,body{margin:0;padding:0;overflow:hidden;background:transparent}img{position:absolute;top:0;left:0;display:block}</style><img id="image" alt="" decoding="sync" crossorigin="anonymous" src="https://musebench-avif.invalid/image">"#;
// The partition may still be closing after WebView2 has released the controller.
static BROWSER: Mutex<Option<OwnedHandle>> = Mutex::new(None);
#[derive(Clone)]
pub(crate) struct Request {
    bytes: Arc<[u8]>,
    pub(crate) until: Instant,
    live: Arc<AtomicBool>,
    remaining: u64,
    served: Arc<AtomicBool>,
    browser: Arc<Mutex<Option<OwnedHandle>>>,
    profile: Arc<musebench_platform::ordinary_profile::OrdinaryProfile>,
}
impl Request {
    pub(crate) fn new(
        bytes: &[u8],
        profile: Arc<musebench_platform::ordinary_profile::OrdinaryProfile>,
        remaining: u64,
        until: Instant,
        live: Arc<AtomicBool>,
    ) -> Self {
        Self {
            bytes: Arc::from(bytes),
            profile,
            remaining,
            until,
            live,
            served: Arc::new(AtomicBool::new(false)),
            browser: Arc::new(Mutex::new(None)),
        }
    }
    pub(crate) fn render(&self) -> Result<Vec<u8>, String> {
        self.current()?;
        let request = self.clone();
        let (done, reply) = mpsc::sync_channel(1);
        std::thread::Builder::new()
            .name("AVIF supervisor".into())
            .spawn(move || {
                let _ = done.send(request.render_supervised());
            })
            .map_err(|_| "AVIF worker unavailable")?;
        reply
            .recv_timeout(self.until.saturating_duration_since(Instant::now()))
            .map_err(|error| match error {
                mpsc::RecvTimeoutError::Timeout => "AVIF decode timed out".to_owned(),
                mpsc::RecvTimeoutError::Disconnected => "AVIF worker stopped".to_owned(),
            })?
    }

    fn render_supervised(&self) -> Result<Vec<u8>, String> {
        let mut previous = loop {
            if !self.live.load(Ordering::Acquire) || Instant::now() >= self.until {
                return Err("AVIF decode closed or timed out".into());
            }
            match BROWSER.try_lock() {
                Ok(slot) => break slot,
                Err(std::sync::TryLockError::WouldBlock) => {
                    std::thread::sleep(Duration::from_millis(20))
                }
                Err(std::sync::TryLockError::Poisoned(_)) => {
                    return Err("AVIF browser state unavailable".into());
                }
            }
        };
        if let Some(held) = previous.as_ref() {
            self.await_exit(held)?;
        }
        *previous = None;
        self.current()?;
        let partition =
            crate::webview::ProfilePartition::for_avif(&self.profile).map_err(|error| {
                #[cfg(test)]
                eprintln!("AVIF partition: {}", error);
                let _ = error;
                "AVIF profile storage unavailable"
            })?;
        let path = partition
            .path
            .to_str()
            .ok_or("AVIF storage identity unavailable")?;
        let folder_path = avif_folder_path(path);
        let folder = Path::new(folder_path.as_ref());
        // End the COM apartment before waiting for the browser process. Thread-local
        // WebView2 release work must finish even if the view's last callback ran.
        let pixels = std::thread::scope(|scope| {
            let worker = std::thread::Builder::new()
                .name("AVIF image".into())
                .spawn_scoped(scope, || restricted(folder, HTML, Output::Avif(self)))
                .map_err(|_| "AVIF apartment unavailable")?;
            worker.join().map_err(|_| "AVIF apartment stopped")?
        });
        #[cfg(test)]
        eprintln!("AVIF restricted renderer returned ({})", pixels.is_ok());
        *previous = self
            .browser
            .lock()
            .map_err(|_| "AVIF browser state unavailable")?
            .take();
        if let Some(held) = previous.as_ref() {
            self.await_exit(held)?;
        }
        *previous = None;
        #[cfg(test)]
        eprintln!("AVIF private browser exited");
        self.current()?;
        pixels
    }
    fn await_exit(&self, held: &OwnedHandle) -> Result<(), String> {
        let remaining = self
            .until
            .saturating_duration_since(Instant::now())
            .as_millis()
            .min(u128::from(u32::MAX - 1)) as u32;
        if unsafe { WaitForSingleObject(HANDLE(held.as_raw_handle()), remaining) } != WAIT_OBJECT_0
        {
            return Err("AVIF renderer cleanup unconfirmed".into());
        }
        Ok(())
    }
    pub(super) fn bind_process(&self, view: &ICoreWebView2) -> Result<(), String> {
        self.current()?;
        let mut pid = 0;
        unsafe { view.BrowserProcessId(&mut pid) }
            .map_err(|_| "AVIF browser identity unavailable")?;
        if pid == 0 {
            return Err("AVIF browser identity unavailable".into());
        }
        let raw = unsafe {
            OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                false,
                pid,
            )
        }
        .map_err(|_| "AVIF browser identity unavailable")?;
        let held = unsafe { OwnedHandle::from_raw_handle(raw.0) };
        let mut rebound = 0;
        unsafe { view.BrowserProcessId(&mut rebound) }
            .map_err(|_| "AVIF browser identity unavailable")?;
        if rebound != pid {
            return Err("AVIF browser identity changed".into());
        }
        // The callback runs on the WebView apartment. Never wait for a
        // supervisor holding this slot, and never discard a prior process
        // identity if WebView repeats the binding callback.
        let mut browser = self.browser.try_lock()
            .map_err(|_| "AVIF browser state unavailable")?;
        if browser.is_some() {
            return Err("AVIF browser already bound".into());
        }
        *browser = Some(held);
        Ok(())
    }
    fn current(&self) -> Result<(), String> {
        if !self.live.load(Ordering::Acquire) || Instant::now() >= self.until {
            return Err("AVIF decode closed or timed out".into());
        }
        self.profile
            .revalidate()
            .map_err(|_| "AVIF profile identity changed".into())
    }
    pub(super) fn response(
        &self,
        args: &ICoreWebView2WebResourceRequestedEventArgs,
        env: &ICoreWebView2Environment,
    ) -> windows::core::Result<Option<ICoreWebView2WebResourceResponse>> {
        if self.current().is_err() {
            return Ok(None);
        }
        unsafe {
            let request = args.Request()?;
            let mut uri = PWSTR::null();
            let mut method = PWSTR::null();
            request.Uri(&mut uri)?;
            // Convert each allocated string immediately, so a later COM failure
            // cannot leave an earlier returned PWSTR unreleased.
            let uri = webview2_com::take_pwstr(uri);
            request.Method(&mut method)?;
            let method = webview2_com::take_pwstr(method);
            let mut context = COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL;
            args.ResourceContext(&mut context)?;
            if uri != URL || method != "GET" || context != COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE {
                return Ok(None);
            }
            let Some(stream) = SHCreateMemStream(Some(&self.bytes)) else {
                return Ok(None);
            };
            let response=env.CreateWebResourceResponse(&stream,200,w!("OK"),w!("Content-Type: image/avif\r\nAccess-Control-Allow-Origin: *\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\n"))?;
            self.served.store(true, Ordering::Release);
            Ok(Some(response))
        }
    }
    // Only fixed rendering and layout operations are used. Keep the decoder
    // document script-free, including after its navigation has completed.
    fn read(
        &self, view: &ICoreWebView2, method: windows::core::PCWSTR, params: Value, max: usize,
    ) -> Result<Value, String> {
        self.current()?;
        // The COM handler owns the sender until WebView releases it. A late
        // completion after cancellation can safely fail to send; no borrowed
        // apartment-local storage survives the wait.
        let (sink, pending) = mpsc::sync_channel(1);
        unsafe {
            view.CallDevToolsProtocolMethod(method, &HSTRING::from(params.to_string()),
                &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |status, data| {
                    let _ = sink.try_send(status.is_ok().then_some(data));
                    Ok(())
                })),
            ).map_err(|_| "AVIF rendering operation unavailable")?;
        }
        let raw = wait_until(self.until, || {
            if !self.live.load(Ordering::Acquire) { return Some(None); }
            match pending.try_recv() {
                Ok(result) => Some(result),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(mpsc::TryRecvError::Disconnected) => Some(None),
            }
        })?.ok_or("AVIF decode interrupted")?;
        if raw.len() > max { return Err("AVIF rendering reply exceeds limit".into()); }
        self.current()?;
        serde_json::from_str(&raw).map_err(|_| "Incomplete AVIF rendering reply".into())
    }

    pub(super) fn configure(&self, view: &ICoreWebView2) -> Result<(), String> {
        self.read(view, w!("Emulation.setDeviceMetricsOverride"),
            json!({"width":1024,"height":768,"deviceScaleFactor":1,"mobile":false}), 8192)?;
        self.read(view, w!("Emulation.setDefaultBackgroundColorOverride"),
            json!({"color":{"r":0,"g":0,"b":0,"a":0}}), 8192)?;
        Ok(())
    }

    fn image_size(&self, view: &ICoreWebView2) -> Result<(u32, u32), String> {
        self.read(view, w!("DOM.enable"), json!({}), 8192)?;
        let document = self.read(view, w!("DOM.getDocument"), json!({"depth":0}), 65536)?;
        let root = document["root"]["nodeId"].as_u64().ok_or("AVIF document unavailable")?;
        let node = self.read(view, w!("DOM.querySelector"),
            json!({"nodeId":root, "selector":"img#image"}), 8192)?;
        let id = node["nodeId"].as_u64().filter(|id| *id != 0).ok_or("AVIF image missing")?;
        let bounds = self.read(view, w!("DOM.getBoxModel"), json!({"nodeId":id}), 8192)?;
        let model = &bounds["model"];
        let dimension = |v: &Value| v.as_u64().filter(|&n| (1..=32768).contains(&n))
            .map(|n| n as u32).ok_or("Unsupported AVIF dimensions");
        let width = dimension(&model["width"])?;
        let height = dimension(&model["height"])?;
        if u64::from(width) * u64::from(height) > self.remaining.min(16 * 1024 * 1024) {
            return Err("AVIF image exceeds the pixel limit".into());
        }
        // The empty alt text prevents a broken image from reserving space
        // for an icon. No CSS sizing, transformations or automatic scaling.
        let quad = model["content"].as_array().ok_or("Missing AVIF content box")?;
        if quad.len() != 8 || quad.iter().zip([0,0,width,0,width,height,0,height])
            .any(|(v,n)| v.as_f64() != Some(f64::from(n)))
        { return Err("AVIF image layout changed".into()); }
        Ok((width,height))
    }

    pub(super) fn capture(&self, view: &ICoreWebView2) -> Result<Vec<u8>, String> {
        if !self.served.load(Ordering::Acquire) {
            return Err("AVIF source was not served".into());
        }
        let (width, height) = self.image_size(view)?;
        let mut rgba = vec![0u8; 8 + width as usize * height as usize * 4];
        rgba[..4].copy_from_slice(&width.to_be_bytes());
        rgba[4..8].copy_from_slice(&height.to_be_bytes());
        // PNG preserves the alpha channel and avoids lossy re-encoding.
        // Bound both tile sides independently, even on very long panoramas.
        for y in (0..height).step_by(1024) {
            let h = (height - y).min(1024);
            for x in (0..width).step_by(1024) {
                let w = (width - x).min(1024);
                let result = self.read(view, w!("Page.captureScreenshot"),
                    json!({"format":"png","fromSurface":true,"captureBeyondViewport":true,
                        "clip":{"x":x,"y":y,"width":w,"height":h,"scale":1}}), 6 * 1024 * 1024)?;
                let data = STANDARD.decode(result["data"].as_str().ok_or("AVIF tile missing")?)
                    .map_err(|_| "AVIF tile data invalid")?;
                let mut reader = image::ImageReader::with_format(std::io::Cursor::new(data), image::ImageFormat::Png);
                let mut limits = image::Limits::default();
                limits.max_image_width = Some(w);
                limits.max_image_height = Some(h);
                limits.max_alloc = Some(16 * 1024 * 1024);
                reader.limits(limits);
                let tile = reader.decode().map_err(|_| "AVIF tile decode failed")?.into_rgba8();
                if tile.dimensions() != (w,h) { return Err("AVIF tile dimensions changed".into()); }
                for (row, pixels) in tile.as_raw().chunks_exact(w as usize * 4).enumerate() {
                    let offset = 8 + ((y as usize + row) * width as usize + x as usize) * 4;
                    rgba[offset..offset+pixels.len()].copy_from_slice(pixels);
                }
            }
        }
        self.current()?;
        Ok(rgba)
    }
}

#[cfg(test)]
mod path_tests {
    use super::avif_folder_path;

    #[::core::prelude::v1::test]
    fn preserves_unc_and_drive_partition_identity() {
        assert_eq!(avif_folder_path(r"\\?\UNC\server\share\partition"), r"\\server\share\partition");
        assert_eq!(avif_folder_path(r"\\?\C:\partition"), r"C:\partition");
        assert_eq!(avif_folder_path(r"C:\partition"), r"C:\partition");
    }
}
