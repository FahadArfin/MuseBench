//! An isolated, interactive view of one reviewed Vite process. This viewer
//! owns its WebView only. The launcher's job and liveness flag outlive it.
use crate::webview::PreviewStorage;
use gpui_kit::*;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::{atomic::AtomicBool, Arc},
    time::{Duration, Instant},
};
use webview2_com::{
    CoreWebView2EnvironmentOptions, CreateCoreWebView2EnvironmentCompletedHandler,
    Microsoft::Web::WebView2::Win32::*,
};
use windows::core::{BOOL, HSTRING, PCWSTR};
use wry::{WebViewBuilderExtWindows, WebViewExtWindows};

#[path = "retained_vite_loopback.rs"]
mod loopback;
#[path = "retained_vite_policy.rs"]
mod policy;
use loopback::Gate;

type Error = Box<dyn std::error::Error>;
type Environment = Rc<RefCell<Option<Option<ICoreWebView2Environment>>>>;

struct Document {
    gate: Arc<Gate>,
    navigation: Cell<Option<u64>>,
    requested: RefCell<String>,
    delivered: Cell<Option<u64>>,
    ready: Cell<bool>,
    since: Cell<Instant>,
}

impl Document {
    fn reset(&self) {
        self.gate.invalidate();
        self.navigation.set(None);
        self.delivered.set(None);
        self.ready.set(false);
        self.since.set(Instant::now());
    }

    fn navigate(&self, web: &ICoreWebView2) -> Result<(), ()> {
        self.reset();
        if !self.gate.owned() { return Err(()); }
        unsafe { web.Navigate(&HSTRING::from(self.gate.root())) }.map_err(|_| {
            self.gate.revoke();
        })
    }
}

// Controller.Close completes before the private browser process exits. Hold
// a synchronization-only process handle and the directory pins until Windows
// reports that exact browser has terminated. Never wait on the GPUI thread.
pub(crate) struct BrowserExit {
    process: std::os::windows::io::OwnedHandle,
    _storage: Arc<PreviewStorage>,
}

impl BrowserExit {
    fn bind(web: &ICoreWebView2, storage: Arc<PreviewStorage>) -> Result<Self, Error> {
        use std::os::windows::io::{FromRawHandle, OwnedHandle};
        use windows::Win32::System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE};
        let mut pid = 0;
        unsafe { web.BrowserProcessId(&mut pid)?; }
        if pid == 0 || pid == std::process::id() {
            return Err("The local viewer needs its own browser process.".into());
        }
        let raw = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid)? };
        let process = unsafe { OwnedHandle::from_raw_handle(raw.0) };
        let mut current = 0;
        unsafe { web.BrowserProcessId(&mut current)?; }
        if current != pid {
            return Err("The local viewer's browser process changed.".into());
        }
        Ok(Self { process, _storage: storage })
    }

    pub(crate) fn wait(self) -> bool {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::{
            Foundation::{HANDLE, WAIT_OBJECT_0},
            System::Threading::WaitForSingleObject,
        };
        let status = unsafe { WaitForSingleObject(HANDLE(self.process.as_raw_handle()), 10_000) };
        if status != WAIT_OBJECT_0 {
            // Unknown browser lifetime must not release the storage capability.
            std::mem::forget(self._storage);
            return false;
        }
        true
    }
}

pub(crate) struct ViteViewer {
    browser_exit: Option<BrowserExit>,
    storage: Arc<PreviewStorage>,
    document: Rc<Document>,
    environment: Environment,
    controller: Option<ICoreWebView2Controller>,
    entity: Option<Entity<gpui_webview::WebView>>,
    context: Option<wry::WebContext>,
    placed: Option<[f32; 4]>,
}

impl ViteViewer {
    pub(crate) fn begin(
        storage: Arc<PreviewStorage>, process: musebench_platform::process::ViteProcess, port: u16, live: Arc<AtomicBool>,
    ) -> Result<Self, String> {
        let gate = Arc::new(Gate::new(process, port, live));
        if !gate.owned() || std::env::vars_os().any(|(k, _)| k.to_string_lossy()
            .to_ascii_uppercase().starts_with("WEBVIEW2_"))
            || std::fs::canonicalize(&storage.partition).ok().as_ref() != Some(&storage.partition)
            || !std::fs::read_dir(&storage.partition).is_ok_and(|mut dir| dir.next().is_none())
        {
            return Err("The preview needs an owned listener and a fresh private partition.".into());
        }
        let raw = storage.partition.to_str().ok_or("Invalid preview directory")?;
        let path = raw.strip_prefix(r"\\?\").unwrap_or(raw);
        if !path.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
            || path.as_bytes().get(1..3) != Some(b":\\")
        {
            return Err("The preview needs a local directory.".into());
        }
        let environment: Environment = Rc::default();
        let completed = environment.clone();
        let hold = storage.clone();
        let options = CoreWebView2EnvironmentOptions::default();
        unsafe {
            // All allowed content is supplied by the native GET reader.
            // Avoid direct browser connections, including implicit proxy
            // bypass for loopback, speculative DNS and non-proxied WebRTC.
            options.set_additional_browser_arguments(
                "--disable-background-networking --disable-quic --dns-prefetch-disable \
                 --proxy-server=http://vite-preview.invalid:9 --proxy-bypass-list=<-loopback> \
                 --host-resolver-rules=\"MAP * ~NOTFOUND\" \
                 --force-webrtc-ip-handling-policy=disable_non_proxied_udp".into(),
            );
            CreateCoreWebView2EnvironmentWithOptions(
                PCWSTR::null(), &HSTRING::from(path), &ICoreWebView2EnvironmentOptions::from(options),
                &CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |result, env| {
                    let _pin = &hold;
                    *completed.borrow_mut() = Some(result.ok().and(env));
                    Ok(())
                })),
            ).map_err(|_| "The private preview environment could not start.")?;
        }
        Ok(Self {
            storage, environment, controller: None, entity: None, context: None, placed: None,
            browser_exit: None,
            document: Rc::new(Document {
                gate, navigation: Cell::new(None), requested: RefCell::default(),
                delivered: Cell::new(None), ready: Cell::new(false), since: Cell::new(Instant::now()),
            }),
        })
    }

    fn build(&mut self, env: ICoreWebView2Environment, window: &mut Window, cx: &mut App)
        -> Result<(), Error>
    {
        let mut context = wry::WebContext::new(None);
        let builder = wry::WebViewBuilder::new_with_web_context(&mut context)
            .without_host_ipc()
            .with_environment(env)
            .with_incognito(true)
            .with_visible(false)
            .with_focused(false)
            .with_devtools(false)
            .with_clipboard(false)
            .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
            .with_download_started_handler(|_, _| false);
        let view = gpui_webview::WebView::build(builder, window, cx)?;
        self.controller = Some(view.raw().controller());
        self.browser_exit = Some(BrowserExit::bind(&view.raw().webview(), self.storage.clone())?);
        view.set_visible(false)?;
        policy::install(view.raw(), &self.storage.partition, &self.document, cx)?;
        self.entity = Some(cx.new(|_| view));
        self.context = Some(context);
        Ok(())
    }

    pub(crate) fn failure_reason(&self) -> &'static str {
        self.document.gate.reason()
    }

    pub(crate) fn poll_document(&mut self, window: &mut Window, cx: &mut App) -> Result<bool, ()> {
        if !self.document.gate.owned() || !self.document.ready.get()
            && self.document.since.get().elapsed() > Duration::from_secs(30)
        {
            self.close();
            return Err(());
        }
        if self.entity.is_none() {
            let ready = self.environment.borrow_mut().take();
            let Some(environment) = ready else { return Ok(false); };
            if !environment.is_some_and(|env| self.build(env, window, cx).is_ok()) {
                self.document.gate.reject("WebView2 could not create a verified private controller.");
                self.close();
                return Err(());
            }
        }
        if !self.document.gate.enabled() {
            self.close();
            return Err(());
        }
        if !self.document.ready.get() && self.placed.is_some() { self.hide_document(cx)?; }
        Ok(self.document.ready.get())
    }

    pub(crate) fn hide_document(&mut self, cx: &App) -> Result<(), ()> {
        self.document.gate.invalidate();
        self.placed = None;
        if self.entity.as_ref().is_some_and(|v| v.read(cx).set_visible(false).is_err()) {
            self.close();
            return Err(());
        }
        Ok(())
    }

    pub(crate) fn reload(&mut self, cx: &App) -> Result<(), ()> {
        if !self.document.ready.get() { return Err(()); }
        self.hide_document(cx)?;
        let web = self.entity.as_ref().ok_or(())?.read(cx).raw().webview();
        self.document.navigate(&web)
    }

    pub(crate) fn witness(&self, cx: &App) -> Option<Arc<AtomicBool>> {
        let controller = self.controller.as_ref()?;
        let view = self.entity.as_ref()?.read(cx);
        let mut visible = BOOL::default();
        let shown = self.placed.is_some() && view.visible() && !view.bounds().is_empty()
            && unsafe { controller.IsVisible(&mut visible) }.is_ok() && visible.as_bool();
        if !shown || !self.document.ready.get()
            || self.document.delivered.get().is_none()
            || self.document.navigation.get() != self.document.delivered.get()
        {
            self.document.gate.invalidate();
            return None;
        }
        self.document.gate.witness()
    }

    pub(crate) fn keyboard_surface(&self, cx: &App) -> Option<(Entity<gpui_webview::WebView>, ICoreWebView2Controller, u64)> {
        let controller = self.controller.as_ref()?;
        let view = self.entity.as_ref()?.read(cx);
        let navigation = self.document.navigation.get()?;
        let mut visible = BOOL::default();
        if self.placed.is_none() || !view.visible() || view.bounds().is_empty()
            || !self.document.gate.owned() || !self.document.gate.enabled()
            || !self.document.ready.get() || self.document.delivered.get() != Some(navigation)
            || unsafe { controller.IsVisible(&mut visible) }.is_err() || !visible.as_bool() {
            return None;
        }
        Some((self.entity.as_ref()?.clone(), controller.clone(), navigation))
    }

    pub(crate) fn document_element<T: 'static>(
        &self, cx: &mut Context<T>, locate: fn(&mut T) -> Option<&mut ViteViewer>,
    ) -> Option<AnyElement> {
        if !self.document.gate.enabled() || !self.document.ready.get() { return None; }
        Some(div().w_full().h_full().min_h_0().child(Placement {
            inner: self.entity.clone()?.into_any_element(), owner: cx.entity().downgrade(),
            gate: self.document.gate.clone(), locate,
        }).into_any_element())
    }

    fn place(&mut self, bounds: Bounds<Pixels>, clip: Bounds<Pixels>, viewport: [f32; 2], cx: &App) {
        let rect = [
            f32::from(bounds.origin.x), f32::from(bounds.origin.y),
            f32::from(bounds.size.width), f32::from(bounds.size.height),
        ];
        if !self.document.ready.get() || !self.document.gate.owned()
            || !rect.iter().all(|v| v.is_finite()) || rect[2] <= 0. || rect[3] <= 0.
            || bounds.intersect(&clip) != bounds || !viewport.iter().all(|v| v.is_finite())
            || rect[0] < 0. || rect[1] < 0.
            || rect[0] + rect[2] > viewport[0] || rect[1] + rect[3] > viewport[1]
        {
            let _ = self.hide_document(cx);
            return;
        }
        let Some(entity) = &self.entity else { return; };
        let view = entity.read(cx);
        if self.placed == Some(rect) && view.visible() { return; }
        // Status controls can reflow while recording an inspection. Moving the
        // visible controller preserves the document. Hide, navigation, failed
        // placement and close each revoke the witness separately.
        let positioned = view.set_bounds(wry::Rect {
            position: wry::dpi::LogicalPosition::new(f64::from(rect[0]), f64::from(rect[1])).into(),
            size: wry::dpi::LogicalSize::new(f64::from(rect[2]), f64::from(rect[3])).into(),
        }).is_ok() && view.set_visible(true).is_ok();
        if positioned {
            self.placed = Some(rect);
        } else {
            self.close();
        }
    }

    pub(crate) fn shutdown(mut self) -> Option<BrowserExit> {
        self.close();
        self.browser_exit.take()
    }

    fn close(&mut self) {
        self.document.gate.revoke();
        self.placed = None;
        if let Some(controller) = self.controller.take() {
            unsafe {
                let _ = controller.SetIsVisible(false);
                if controller.Close().is_err() {
                    self.controller = Some(controller);
                    return;
                }
            }
        }
        self.entity = None;
        self.context = None;
    }
}

impl Drop for ViteViewer {
    fn drop(&mut self) {
        self.close();
        if self.controller.is_some() {
            // Do not release pinned storage if Windows cannot confirm close.
            std::mem::forget(self.storage.clone());
        }
    }
}

struct Placement<T: 'static> {
    locate: fn(&mut T) -> Option<&mut ViteViewer>,
    inner: AnyElement,
    owner: WeakEntity<T>,
    gate: Arc<Gate>,
}

impl<T: 'static> IntoElement for Placement<T> {
    type Element = Self;
    fn into_element(self) -> Self { self }
}

impl<T: 'static> Element for Placement<T> {
    type RequestLayoutState = ();
    type PrepaintState = ();
    fn id(&self) -> Option<ElementId> { None }
    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> { None }
    fn request_layout(
        &mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>,
        window: &mut Window, cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.inner.request_layout(window, cx), ())
    }
    fn prepaint(
        &mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>,
        _: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App,
    ) {
        self.inner.prepaint(window, cx);
    }
    fn paint(
        &mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App,
    ) {
        self.inner.paint(window, cx);
        let clip = window.content_mask().bounds;
        let size = window.viewport_size();
        let viewport = [f32::from(size.width), f32::from(size.height)];
        let _ = self.owner.update(cx, |this, cx| {
            if let Some(ui) = (self.locate)(this) {
                if Arc::ptr_eq(&self.gate, &ui.document.gate) {
                    ui.place(bounds, clip, viewport, cx);
                }
            }
        });
    }
}
