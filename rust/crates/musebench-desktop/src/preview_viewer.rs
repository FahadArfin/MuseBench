//! Retained, fixture-only Code preview. The source lease remains the authority.
use crate::{
    editor_runtime::initialization::{
        CleanupState, InitializationCleanup, InitializationPoll, InitializationTask,
    },
    webview::PreparedStorage,
};
use gpui_kit::*;
use musebench_platform::profile::PilotProfile;
use raw_window_handle::{HandleError, HasWindowHandle, RawWindowHandle, WindowHandle};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::{
        mpsc::{sync_channel, Receiver},
        Arc, atomic::{AtomicU64, Ordering},
    },
    time::Instant,
};
use webview2_com::{
    take_pwstr, DownloadStartingEventHandler, Microsoft::Web::WebView2::Win32::*,
    NavigationCompletedEventHandler, NavigationStartingEventHandler,
    PermissionRequestedEventHandler, WebResourceRequestedEventHandler, WebResourceResponseReceivedEventHandler,
};
use windows::{
    core::{w, Interface, BOOL, HSTRING, PWSTR},
    Win32::System::Com::IStream,
};
use wry::{WebViewBuilderExtWindows, WebViewExtWindows, WebViewInitializationLease};

type Error = Box<dyn std::error::Error>;
struct Parent(RawWindowHandle);
impl HasWindowHandle for Parent {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        // The shell retains the actual parent until this owner has drained.
        Ok(unsafe { WindowHandle::borrow_raw(self.0) })
    }
}
#[derive(Clone)]
enum PreviewOwner {
    Fixture(Arc<PilotProfile>),
    Ordinary(Arc<musebench_platform::process::OrdinaryEditorResources>),
}
impl PreviewOwner {
    fn revalidate(&self) -> bool {
        match self { Self::Fixture(p) => p.revalidate_owned_paths().is_ok(), Self::Ordinary(p) => p.revalidate().is_ok() }
    }
    fn storage(&self) -> Result<PreparedStorage, String> {
        match self {
            Self::Fixture(p) => { p.revalidate_owned_paths().map_err(|e|e.to_string())?; PreparedStorage::prepare(&p.data_dir, "code-preview-fixture").map_err(|e|e.to_string()) },
            Self::Ordinary(p) => { let root=p.source_data_directory().map_err(|e|e.to_string())?; PreparedStorage::prepare(&root, "code-preview-ordinary").map_err(|e|e.to_string()) },
        }
    }
}
struct Keepalive {
    _profile: PreviewOwner,
    _storage: Rc<PreparedStorage>,
}
struct Prepared {
    raw: wry::WebView,
    context: wry::WebContext,
}
struct Document {
    navigation: Option<u64>,
    success: bool,
    completed: bool,
    authenticated: bool,
}

// This path remains canonical and held by PreparedStorage for the entire WebView lifetime.
fn preview_partition_path(partition: &std::path::Path) -> Result<std::path::PathBuf, Error> {
    if std::fs::canonicalize(partition)? != partition {
        return Err("Preview partition identity changed".into());
    }
    Ok(partition.to_path_buf())
}
pub(crate) fn preview_diagnostic(stage: &'static str) {
    use std::sync::{OnceLock, atomic::{AtomicUsize, Ordering}};
    static ENABLED: OnceLock<bool> = OnceLock::new();
    static START: OnceLock<Instant> = OnceLock::new();
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    if !*ENABLED.get_or_init(|| std::env::var_os("MUSEBENCH_PREVIEW_DIAGNOSTIC").is_some_and(|v| v == "1")) { return; }
    if COUNT.fetch_add(1, Ordering::Relaxed) >= 64 { return; }
    eprintln!("preview-diagnostic: {}ms {}", START.get_or_init(Instant::now).elapsed().as_millis(), stage);
}

// The source constructs this fixed form, but validate it again before WebView use.
fn origin(url: &str) -> Option<String> {
    let port = url.strip_prefix("http://127.0.0.1:")?.strip_suffix('/')?;
    if port.is_empty() || port.len() > 5 || !port.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let n: u16 = port.parse().ok()?;
    if n == 0 || n.to_string() != port {
        return None;
    }
    Some(format!("http://127.0.0.1:{port}"))
}
fn same_origin(url: &str, origin: &str) -> bool {
    url.len() <= 8192
        && !url
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
        && url
            .strip_prefix(origin)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(['/', '?', '#']))
}

pub(crate) struct PreviewWitness { lease_id:String, epoch:Arc<AtomicU64>, observed:u64, created:Instant }
impl PreviewWitness {
    pub(crate) fn valid_for(&self, lease_id:&str)->bool {
        self.lease_id==lease_id && self.epoch.load(Ordering::Acquire)==self.observed && self.created.elapsed().as_secs()<5
    }
}
pub struct PreviewViewer {
    profile: PreviewOwner,
    pub lease_id: String,
    pub url: String,
    storage_rx: Option<Receiver<Result<PreparedStorage, String>>>,
    task: Option<InitializationTask<Prepared, Error, WebViewInitializationLease>>,
    lease: Option<WebViewInitializationLease>,
    parent: Option<RawWindowHandle>,
    started: Instant,
    entity: Option<Entity<gpui_webview::WebView>>,
    controller: Option<ICoreWebView2Controller>,
    context: Option<wry::WebContext>,
    live: Rc<Cell<bool>>,
    proof_epoch: Arc<AtomicU64>,
    document: Rc<RefCell<Document>>,
    closing: bool,
    failed: bool,
    unknown: bool,
}
impl PreviewViewer {
    pub fn begin(profile: Arc<PilotProfile>, lease_id: String, url: String) -> Result<Self, &'static str> {
        Self::begin_owned(PreviewOwner::Fixture(profile), lease_id, url)
    }
    pub fn begin_ordinary(profile: Arc<musebench_platform::process::OrdinaryEditorResources>, lease_id: String, url: String) -> Result<Self, &'static str> {
        Self::begin_owned(PreviewOwner::Ordinary(profile), lease_id, url)
    }
    fn begin_owned(profile: PreviewOwner, lease_id: String, url: String) -> Result<Self, &'static str> {
        if lease_id.is_empty() || lease_id.len() > 128 || origin(&url).is_none() {
            return Err("Invalid source preview lease");
        }
        let (tx, rx) = sync_channel(1);
        let owned = profile.clone();
        std::thread::spawn(move || { let _ = tx.send(owned.storage()); });
        Ok(Self {
            profile,
            lease_id,
            url,
            storage_rx: Some(rx),
            task: None,
            lease: None,
            parent: None,
            started: Instant::now(),
            entity: None,
            controller: None,
            context: None,
            live: Rc::new(Cell::new(true)),
            proof_epoch: Arc::new(AtomicU64::new(0)),
            document: Rc::new(RefCell::new(Document {
                navigation: None,
                success: false,
                completed: false,
                authenticated: false,
            })),
            closing: false,
            failed: false,
            unknown: false,
        })
    }
    pub fn poll(&mut self, current: bool, window: &mut Window, cx: &mut App) {
        if !current {
            self.revoke();
        }
        if self.closing {
            if let Some(task) = self.task.as_mut() {
                task.cancel();
            }
            if self.storage_rx.as_ref().is_some_and(|rx| {
                !matches!(rx.try_recv(), Err(std::sync::mpsc::TryRecvError::Empty))
            }) {
                self.storage_rx = None;
            }
            return;
        }
        if let Some(rx) = &self.storage_rx {
            match rx.try_recv() {
                Ok(Ok(storage)) => {
                    self.storage_rx = None;
                    let storage = Rc::new(storage);
                    preview_diagnostic("storage-ready");
                    let Ok(runtime) = preview_partition_path(&storage.partition) else {
                        preview_diagnostic("partition-identity-failed");
                        self.failed = true;
                        return;
                    };
                    if !self.profile.revalidate() {
                        preview_diagnostic("profile-identity-failed");
                        self.failed = true;
                        return;
                    }
                    let Ok(handle) = HasWindowHandle::window_handle(window) else {
                        self.failed = true;
                        return;
                    };
                    let raw = handle.as_raw();
                    if !matches!(raw, RawWindowHandle::Win32(_)) {
                        self.failed = true;
                        return;
                    }
                    self.parent = Some(raw);
                    let lease = WebViewInitializationLease::new(Rc::new(Keepalive {
                        _profile: self.profile.clone(),
                        _storage: storage,
                    }));
                    let retained = lease.clone();
                    let future = async move {
                        let mut context = wry::WebContext::new(Some(runtime));
                        let builder = wry::WebViewBuilder::new_with_web_context(&mut context)
                            .without_host_ipc()
                            .with_initialization_lease(retained)
                            .with_visible(false)
                            .with_focused(false)
                            .with_devtools(false)
                            .with_clipboard(false)
                            .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
                            .with_download_started_handler(|_, _| false);
                        let raw = builder.build_as_child_async(&Parent(raw)).await?;
                        Ok(Prepared { raw, context })
                    };
                    preview_diagnostic("webview-initialization-started");
                    self.task = Some(InitializationTask::new(future, lease.clone()));
                    self.lease = Some(lease);
                }
                Ok(Err(_)) | Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.storage_rx = None;
                    preview_diagnostic("storage-failed");
                    self.failed = true;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        if self.entity.is_some() || self.failed {
            return;
        }
        if let Some(task) = self.task.as_mut() {
            let parent = HasWindowHandle::window_handle(window)
                .ok()
                .map(|h| h.as_raw());
            let cancel = parent != self.parent || !self.profile.revalidate();
            match task.poll(
                || u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX),
                cancel,
            ) {
                InitializationPoll::Ready(prepared) => {
                    preview_diagnostic("webview-initialization-ready");
                    let snapshot = self.lease.as_ref().unwrap().snapshot();
                    if cancel
                        || snapshot.pending_callbacks != 0
                        || snapshot.abandoned_callbacks != 0
                    {
                        drop(prepared);
                        task.reject_ready();
                        self.failed = true;
                        return;
                    }
                    if self.adopt(prepared, window, cx).is_err() {
                        preview_diagnostic("webview-adoption-failed");
                        self.failed = true;
                        self.revoke();
                    }
                }
                InitializationPoll::Pending => {}
                InitializationPoll::Failed(_) => { preview_diagnostic("webview-initialization-failed"); self.failed = true; }
                InitializationPoll::TimedOut => { preview_diagnostic("webview-initialization-timeout"); self.failed = true; }
                InitializationPoll::Cancelled => { preview_diagnostic("webview-initialization-cancelled"); self.failed = true; }
                InitializationPoll::Finished => { preview_diagnostic("webview-initialization-finished"); self.failed = true; }
            }
        }
    }
    fn adopt(
        &mut self,
        prepared: Prepared,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<(), Error> {
        let allowed = origin(&self.url).ok_or("invalid origin")?;
        let view = gpui_webview::WebView::new(prepared.raw, window, cx);
        view.set_visible(false)?;
        let native = view.raw().webview();
        self.controller = Some(view.raw().controller());
        unsafe {
            let settings = native.Settings()?;
            settings.SetIsWebMessageEnabled(false)?;
            settings.SetAreHostObjectsAllowed(false)?;
            settings.SetAreDevToolsEnabled(false)?;
            settings.SetAreDefaultScriptDialogsEnabled(false)?;
            let live = self.live.clone();
            let origin = allowed.clone();
            let doc = self.document.clone();
            let epoch = self.proof_epoch.clone();
            native.add_NavigationStarting(
                &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                    if let Some(args) = args {
                        let mut uri = PWSTR::null();
                        args.Uri(&mut uri)?;
                        let uri = take_pwstr(uri);
                        epoch.fetch_add(1,Ordering::AcqRel);
                        let allowed = live.get() && same_origin(&uri, &origin);
                        args.SetCancel(!allowed)?;
                        let mut d = doc.borrow_mut();
                        d.success = false;
                        d.completed = false;
                        d.authenticated = false;
                        d.navigation = None;
                        if allowed {
                            let mut id = 0;
                            args.NavigationId(&mut id)?;
                            d.navigation = Some(id);
                        }
                    }
                    Ok(())
                })),
                &mut 0,
            )?;
            let live = self.live.clone();
            let doc = self.document.clone();
            native.add_NavigationCompleted(
                &NavigationCompletedEventHandler::create(Box::new(move |_, args| {
                    if let Some(args) = args {
                        let mut id = 0;
                        let mut ok = BOOL::default();
                        args.NavigationId(&mut id)?;
                        args.IsSuccess(&mut ok)?;
                        let mut d = doc.borrow_mut();
                        if live.get() && d.navigation == Some(id) {
                            d.success = ok.as_bool();
                            d.completed = true;
                            preview_diagnostic(if d.success { "navigation-succeeded" } else { "navigation-failed" });
                        }
                    }
                    Ok(())
                })),
                &mut 0,
            )?;
            if matches!(&self.profile, PreviewOwner::Ordinary(_)) {
                let live = self.live.clone();
                let doc = self.document.clone();
                let exact_url = self.url.clone();
                let expected = self.lease_id.clone();
                native.cast::<ICoreWebView2_2>()?.add_WebResourceResponseReceived(
                    &WebResourceResponseReceivedEventHandler::create(Box::new(move |_, args| {
                        if let Some(args) = args {
                            let mut uri = PWSTR::null();
                            args.Request()?.Uri(&mut uri)?;
                            let uri = take_pwstr(uri);
                            if live.get() && uri == exact_url {
                                let response = args.Response()?;
                                let mut status = 0;
                                response.StatusCode(&mut status)?;
                                let mut value = PWSTR::null();
                                let matched = response.Headers()?.GetHeader(w!("X-MuseBench-Preview-Run"), &mut value).is_ok()
                                    && take_pwstr(value) == expected;
                                if let Ok(mut current) = doc.try_borrow_mut() {
                                    if current.navigation.is_some() { current.authenticated = status == 200 && matched; }
                                }
                            }
                        }
                        Ok(())
                    })),
                    &mut 0,
                )?;
            }
            native.add_PermissionRequested(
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
            native.cast::<ICoreWebView2_4>()?.add_DownloadStarting(
                &DownloadStartingEventHandler::create(Box::new(|_, args| {
                    if let Some(args) = args {
                        args.SetCancel(true)?;
                        args.SetHandled(true)?;
                    }
                    Ok(())
                })),
                &mut 0,
            )?;
            native
                .cast::<ICoreWebView2_22>()?
                .AddWebResourceRequestedFilterWithRequestSourceKinds(
                    w!("*"),
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                    COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
                )?;
            let environment = view.raw().environment();
            let live = self.live.clone();
            native.add_WebResourceRequested(
                &WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                    if let Some(args) = args {
                        let mut uri = PWSTR::null();
                        args.Request()?.Uri(&mut uri)?;
                        let uri = take_pwstr(uri);
                        if !live.get() || !same_origin(&uri, &allowed) {
                            let response = environment.CreateWebResourceResponse(
                                None::<&IStream>,
                                403,
                                w!("Preview resource denied"),
                                w!("Content-Type: text/plain\r\nCache-Control: no-store\r\n"),
                            )?;
                            args.SetResponse(&response)?;
                        }
                    }
                    Ok(())
                })),
                &mut 0,
            )?;
            native.Navigate(&HSTRING::from(&self.url))?;
        }
        self.entity = Some(cx.new(|_| view));
        self.context = Some(prepared.context);
        Ok(())
    }
    pub fn entity(&self) -> Option<Entity<gpui_webview::WebView>> {
        if self.live.get() {
            self.entity.clone()
        } else {
            None
        }
    }
    pub fn witnessed(&self) -> bool {
        self.live.get() && self.entity.is_some() && {let d=self.document.borrow();d.success && (matches!(&self.profile, PreviewOwner::Fixture(_)) || d.authenticated)}
    }
    pub fn navigation_failed(&self) -> bool {
        let document = self.document.borrow();
        self.live.get() && document.completed && !document.success
    }
    pub fn set_visible(&self, visible: bool, cx: &App) -> bool {
        let Some(view) = self.entity.as_ref() else {
            return !visible;
        };
        view.read(cx)
            .set_visible(visible && self.live.get())
            .is_ok()
    }
    pub fn presented(&self, cx: &App) -> bool {
        self.witnessed()
            && self.entity.as_ref().is_some_and(|view| {
                let view = view.read(cx);
                view.visible() && !view.bounds().is_empty()
            })
    }
    pub(crate) fn witness(&self, cx:&App)->Option<PreviewWitness> {
        if !matches!(&self.profile, PreviewOwner::Ordinary(_)) || !self.presented(cx) {return None;}
        Some(PreviewWitness{lease_id:self.lease_id.clone(),epoch:self.proof_epoch.clone(),observed:self.proof_epoch.load(Ordering::Acquire),created:Instant::now()})
    }
    pub fn revoke(&mut self) {
        self.proof_epoch.fetch_add(1,Ordering::AcqRel);
        if !self.closing { preview_diagnostic("viewer-revoked"); }
        self.live.set(false);
        self.closing = true;
        if let Some(task) = self.task.as_mut() {
            task.cancel();
        }
        if let Some(controller) = self.controller.take() {
            if unsafe { controller.Close() }.is_err() {
                self.controller = Some(controller);
                self.unknown = true;
                return;
            }
        }
        self.entity = None;
        self.context = None;
    }
    pub fn settled(&self) -> bool {
        !self.unknown
            && self.storage_rx.is_none()
            && self
                .lease
                .as_ref()
                .is_none_or(|lease| lease.cleanup_state() == CleanupState::Settled)
    }
    pub fn closing(&self) -> bool {
        self.closing
    }
    pub fn unknown(&self) -> bool {
        self.unknown
            || self
                .lease
                .as_ref()
                .is_some_and(|lease| lease.cleanup_state() == CleanupState::Unknown)
    }
    pub fn failed(&self) -> bool {
        self.failed
    }
}

impl Drop for PreviewViewer {
    fn drop(&mut self) {
        self.revoke();
        if !self.settled() {
            // Do not release the parent/profile dependencies on unknown native cleanup.
            if let Some(controller) = self.controller.take() {
                std::mem::forget(controller);
            }
            if let Some(entity) = self.entity.take() {
                std::mem::forget(entity);
            }
            if let Some(lease) = self.lease.take() {
                std::mem::forget(lease);
            }
        }
    }
}

#[cfg(test)]
mod partition_tests {
    #[test]
    fn preview_preserves_held_canonical_partition() {
        let path = std::env::temp_dir().join(format!("musebench-preview-path-{}", std::process::id()));
        std::fs::create_dir_all(&path).unwrap();
        let canonical = std::fs::canonicalize(&path).unwrap();
        assert_eq!(super::preview_partition_path(&canonical).unwrap(), canonical);
        std::fs::remove_dir(&path).unwrap();
    }
}
