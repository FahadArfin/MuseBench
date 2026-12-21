//! Owned browser surfaces. Native entities and controllers never leave the UI thread.

mod storage {
    include!("browser_storage.rs");
}
pub(crate) use storage::{PreparedStorage, PreviewStorage, ProfilePartition};

#[derive(Clone)]
pub struct FixturePolicy {
    origins: Vec<String>,
}
impl FixturePolicy {
    pub fn new(origins: Vec<String>) -> Result<Self, String> {
        if origins.is_empty() || origins.len() > 8 {
            return Err("one to eight owned loopback origins required".into());
        }
        for origin in &origins {
            let port = origin
                .strip_prefix("http://127.0.0.1:")
                .ok_or("only literal loopback HTTP authorities allowed")?;
            let parsed: u16 = port
                .parse()
                .map_err(|_| "canonical nonzero loopback port required")?;
            if parsed == 0 || parsed.to_string() != port {
                return Err("canonical nonzero loopback port required".into());
            }
        }
        Ok(Self { origins })
    }
    pub fn allows(&self, url: &str) -> bool {
        if url.len() > 8192
            || url
                .chars()
                .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
        {
            return false;
        }
        let Some(rest) = url.strip_prefix("http://") else {
            return false;
        };
        let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
        self.origins
            .iter()
            .any(|origin| origin.strip_prefix("http://") == Some(authority))
    }
}
fn valid_partition(value: &str) -> bool {
    if value.is_empty()
        || value.len() > 64
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return false;
    }
    let upper = value.to_ascii_uppercase();
    !matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        && !(upper.len() == 4
            && (upper.starts_with("COM") || upper.starts_with("LPT"))
            && matches!(upper.as_bytes()[3], b'1'..=b'9'))
}

fn seeded_native_ready(ids: &[&str]) -> bool {
    ids.contains(&"cookie-A") && ids.contains(&"cookie-B")
}

fn runtime_user_data_path(path: &std::path::Path) -> Result<std::path::PathBuf, String> {
    let text = path
        .to_str()
        .ok_or("WebView2 user-data path must be valid Unicode")?;
    let normal = text.strip_prefix(r"\\?\").unwrap_or(text);
    let bytes = normal.as_bytes();
    if bytes.len() < 3 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' || bytes[2] != b'\\' {
        return Err("WebView2 fixture user data requires a local absolute drive path".into());
    }
    Ok(normal.into())
}
#[cfg(test)]
pub struct MessagePolicy {
    editor: Option<(String, String, String)>,
}
#[cfg(test)]
impl MessagePolicy {
    pub fn remote() -> Self {
        Self { editor: None }
    }
    /// Policy model only: no P1 webview installs an editor IPC bridge or issues this capability.
    pub fn editor(origin: &str, document: &str, token: &str) -> Self {
        Self {
            editor: (!document.is_empty() && !token.is_empty())
                .then(|| (origin.into(), document.into(), token.into())),
        }
    }
    pub fn navigation_started(&mut self) {
        self.editor = None;
    }
    pub fn authorize(
        &self,
        origin: &str,
        main_frame: bool,
        document: &str,
        token: &str,
        method: &str,
        bytes: usize,
    ) -> bool {
        let Some((expected_origin, expected_document, expected_token)) = &self.editor else {
            return false;
        };
        main_frame
            && bytes <= 65536
            && method == "document.save"
            && origin == expected_origin
            && document == expected_document
            && token == expected_token
    }
}

// The standalone policy tests above need no UI runtime. Cargo builds the actual native adapter.
mod native {
    use super::storage::{DownloadTarget, PreparedStorage};
    use super::{runtime_user_data_path, seeded_native_ready, valid_partition, FixturePolicy};
    use gpui_kit::prelude::FluentBuilder;
    use gpui_kit::{
        component::{button::Button, Disableable},
        *,
    };
    use musebench_platform::profile::PilotProfile;
    use serde::Serialize;
    use std::{
        collections::{HashMap, HashSet, VecDeque},
        path::PathBuf,
        sync::{
            atomic::{AtomicBool, AtomicU64, Ordering},
            mpsc::{self, Receiver, SyncSender},
            Arc, Mutex,
        },
        time::Duration,
    };
    use webview2_com::{
        take_pwstr, DownloadStartingEventHandler, Microsoft::Web::WebView2::Win32::*,
        NavigationCompletedEventHandler, NavigationStartingEventHandler,
        PermissionRequestedEventHandler, StateChangedEventHandler, WebMessageReceivedEventHandler,
        WebResourceRequestedEventHandler,
    };
    use windows::{
        core::{w, Interface, BOOL, PWSTR},
        Win32::System::Com::IStream,
    };
    use wry::WebViewExtWindows;

    pub type BrowserError = Box<dyn std::error::Error>;

    #[derive(Clone, Copy, Debug)]
    pub enum PolicyClass {
        RemoteUnprivileged,
        #[cfg_attr(
            not(test),
            expect(
                dead_code,
                reason = "P1 explicitly refuses the future trusted editor bridge before native construction"
            )
        )]
        #[cfg_attr(
            test,
            allow(
                dead_code,
                reason = "Refusal-only policy variant remains unconstructed; integration roots already allow dead code"
            )
        )]
        TrustedLocalEditor,
    }

    pub struct BrowserSpec {
        pub view_id: String,
        user_data_partition: PathBuf,
        pub initial_url: String,
        pub policy_class: PolicyClass,
        policy: FixturePolicy,
        runtime_path: PathBuf,
        storage: PreparedStorage,
        fixed_hidden: bool,
    }

    impl BrowserSpec {
        pub fn fixture(
            profile: &PilotProfile,
            id: &str,
            initial_url: &str,
            policy: FixturePolicy,
        ) -> Result<Self, BrowserError> {
            if !valid_partition(id) || !policy.allows(initial_url) {
                return Err("invalid fixture tab identity or URL".into());
            }
            profile.revalidate_owned_paths()?;
            let storage = PreparedStorage::prepare(&profile.data_dir, id)?;
            let user_data_partition = storage.partition.clone();
            let runtime_path = runtime_user_data_path(&user_data_partition)?;
            if std::fs::canonicalize(&runtime_path)? != user_data_partition {
                return Err("runtime WebView2 user-data path changed directory identity".into());
            }
            Ok(Self {
                view_id: id.into(),
                user_data_partition,
                initial_url: initial_url.into(),
                policy_class: PolicyClass::RemoteUnprivileged,
                policy,
                runtime_path,
                storage,
                fixed_hidden: false,
            })
        }
    }

    #[derive(Debug, Clone, Serialize)]
    pub struct BrowserEvent {
        pub view: String,
        pub kind: &'static str,
        pub detail: String,
        pub success: bool,
    }

    #[derive(Clone, Default)]
    pub struct BrowserEvidence {
        events: Arc<Mutex<VecDeque<BrowserEvent>>>,
        revision: Arc<AtomicU64>,
    }
    impl BrowserEvidence {
        pub fn record(&self, id: &str, kind: &'static str, detail: &str, success: bool) {
            // Native callbacks and UI snapshots must never wait on each other.
            // Dropped telemetry leaves the corresponding evidence unconfirmed.
            if let Ok(mut events) = self.events.try_lock() {
                if events.len() == 256 {
                    events.pop_front();
                }
                events.push_back(BrowserEvent {
                    view: id.chars().take(64).collect(),
                    kind,
                    detail: detail.chars().take(512).collect(),
                    success,
                });
                self.revision.fetch_add(1, Ordering::Relaxed);
            }
        }
        pub fn snapshot(&self) -> Vec<BrowserEvent> {
            self.events
                .try_lock()
                .map(|events| events.iter().cloned().collect())
                .unwrap_or_default()
        }
    }

    pub struct PopupRequest {
        pub url: String,
    }

    enum BrowserIoJob {
        Prepare {
            id: String,
            url: String,
            policy: FixturePolicy,
            fixed_hidden: bool,
        },
        VerifyDownload {
            target: Arc<DownloadTarget>,
            reported: Option<PathBuf>,
            native_success: bool,
            id: String,
            evidence: BrowserEvidence,
        },
    }
    struct PreparedOpen {
        id: String,
        result: Result<BrowserSpec, String>,
    }

    fn storage_worker(
        profile: Arc<PilotProfile>,
        evidence: BrowserEvidence,
        delayed_fixture: bool,
    ) -> (SyncSender<BrowserIoJob>, Receiver<PreparedOpen>) {
        let (tx, rx) = mpsc::sync_channel(8);
        let (ready_tx, ready_rx) = mpsc::sync_channel(8);
        std::thread::spawn(move || {
            while let Ok(job) = rx.recv() {
                match job {
                    BrowserIoJob::Prepare {
                        id,
                        url,
                        policy,
                        fixed_hidden,
                    } => {
                        if delayed_fixture && matches!(id.as_str(), "cookie-A" | "cookie-B") {
                            evidence.record(
                                &id,
                                "io-fixture-delay-started",
                                "seed preparation;5000ms;background-worker",
                                true,
                            );
                            std::thread::sleep(Duration::from_secs(5));
                            evidence.record(
                                &id,
                                "io-fixture-delay-ended",
                                "seed preparation;background-worker",
                                true,
                            );
                        }
                        let result = BrowserSpec::fixture(&profile, &id, &url, policy)
                            .map(|mut spec| {
                                spec.fixed_hidden = fixed_hidden;
                                spec
                            })
                            .map_err(|error| error.to_string());
                        if ready_tx.send(PreparedOpen { id, result }).is_err() {
                            break;
                        }
                    }
                    BrowserIoJob::VerifyDownload {
                        target,
                        reported,
                        native_success,
                        id,
                        evidence,
                    } => {
                        if delayed_fixture {
                            evidence.record(
                                &id,
                                "io-fixture-delay-started",
                                "download verification;5000ms;background-worker",
                                true,
                            );
                            std::thread::sleep(Duration::from_secs(5));
                            evidence.record(
                                &id,
                                "io-fixture-delay-ended",
                                "download verification;background-worker",
                                true,
                            );
                        }
                        let result = target.verify(reported.as_deref(), native_success);
                        let detail = match &result { Ok(identity) => format!("nativeSuccess=true;canonicalTargetMatch=true;bytesMatch=true;fileIdentity={identity:?};target={}", target.path.display()), Err(error) => error.to_string() };
                        evidence.record(&id, "download-completed", &detail, result.is_ok());
                    }
                }
            }
        });
        (tx, ready_rx)
    }

    /// Exactly one retained entity per live tab. No WebViewHandle clones escape this owner.
    pub struct BrowserSurface {
        entity: Option<Entity<gpui_webview::WebView>>,
        _context: wry::WebContext,
        pub id: String,
        evidence: BrowserEvidence,
        controller: Option<ICoreWebView2Controller>,
        received_messages: Arc<AtomicU64>,
        _storage: PreparedStorage,
    }

    // The controller is created on the GPUI window thread. Close it on
    // that same stack if any policy setup or initial navigation fails.
    struct OpeningController(Option<ICoreWebView2Controller>);
    impl Drop for OpeningController {
        fn drop(&mut self) {
            if let Some(controller) = self.0.take() {
                if let Err(error) = unsafe { controller.Close() } {
                    eprintln!("Browser setup cleanup failed: {error}");
                }
            }
        }
    }

    impl BrowserSurface {
        fn open(
            spec: BrowserSpec,
            popups: SyncSender<PopupRequest>,
            io: SyncSender<BrowserIoJob>,
            evidence: BrowserEvidence,
            window: &mut Window,
            cx: &mut App,
        ) -> Result<Self, BrowserError> {
            if !spec.policy.allows(&spec.initial_url) {
                return Err("fixture URL is outside explicit origin allowlist".into());
            }
            // Editor bridge deliberately remains unavailable until a main-frame capability channel exists.
            if matches!(spec.policy_class, PolicyClass::TrustedLocalEditor) {
                return Err("trusted editor IPC is unavailable in this P1 probe".into());
            }
            let mut context = wry::WebContext::new(Some(spec.runtime_path.clone()));
            let nav_policy = spec.policy.clone();
            let nav_evidence = evidence.clone();
            let nav_id = spec.view_id.clone();
            let popup_policy = spec.policy.clone();
            let popup_evidence = evidence.clone();
            let popup_id = spec.view_id.clone();
            let download_evidence = evidence.clone();
            let download_id = spec.view_id.clone();
            let download_policy = spec.policy.clone();
            let download_target = spec.storage.download.path.clone();
            let download_unused = AtomicBool::new(true);
            let complete_evidence = evidence.clone();
            let complete_id = spec.view_id.clone();
            let completed_target = spec.storage.download.clone();
            let builder = wry::WebViewBuilder::new_with_web_context(&mut context)
                .with_visible(false)
                .with_focused(false)
                .with_devtools(false)
                .with_clipboard(false)
                .with_navigation_handler(move |url| {
                    let allow = nav_policy.allows(&url);
                    nav_evidence.record(&nav_id, "navigation-policy", &url, allow);
                    allow
                })
                .with_new_window_req_handler(move |url, _| {
                    let queued = popup_policy.allows(&url)
                        && popups.try_send(PopupRequest { url: url.clone() }).is_ok();
                    popup_evidence.record(&popup_id, "popup-isolated-tab-request", &url, queued);
                    // Never use Allow: a fresh UI-owned surface gets a distinct partition and no opener bridge.
                    wry::NewWindowResponse::Deny
                })
                .with_download_started_handler(move |url, path| {
                    let allowed = download_policy.allows(&url)
                        && url
                            .split_once("://")
                            .and_then(|(_, rest)| rest.split_once('/'))
                            .map(|(_, route)| route == "download")
                            .unwrap_or(false)
                        && download_unused.swap(false, Ordering::Relaxed);
                    if allowed {
                        *path = download_target.clone();
                    }
                    download_evidence.record(
                        &download_id,
                        if allowed {
                            "download-started"
                        } else {
                            "download-denied"
                        },
                        &url,
                        true,
                    );
                    allowed
                })
                .with_download_completed_handler(move |_, path, success| {
                    if io
                        .try_send(BrowserIoJob::VerifyDownload {
                            target: completed_target.clone(),
                            reported: path,
                            native_success: success,
                            id: complete_id.clone(),
                            evidence: complete_evidence.clone(),
                        })
                        .is_err()
                    {
                        complete_evidence.record(
                            &complete_id,
                            "download-completed",
                            "bounded download verification queue unavailable",
                            false,
                        );
                    }
                });
            // Build blank and hidden, install fail-closed controls, then initiate the first navigation.
            let view = gpui_webview::WebView::build(builder, window, cx)?;
            let mut opening = OpeningController(Some(view.raw().controller()));
            // The wrapper resets builder bounds in WebView::new; apply finite offscreen geometry after build and before navigation.
            if spec.fixed_hidden {
                view.set_bounds(wry::Rect {
                    position: wry::dpi::LogicalPosition::new(0., 0.).into(),
                    size: wry::dpi::LogicalSize::new(800., 500.).into(),
                })?;
            }
            let native = view.raw().webview();
            let received_messages = Arc::new(AtomicU64::new(0));
            unsafe {
                let settings = native.Settings()?;
                settings.SetIsWebMessageEnabled(false)?;
                settings.SetAreHostObjectsAllowed(false)?;
                settings.SetAreDevToolsEnabled(false)?;
                settings.SetAreDefaultScriptDialogsEnabled(false)?;
                settings.SetAreDefaultContextMenusEnabled(false)?;
                let mut web_messages = BOOL::default();
                let mut host_objects = BOOL::default();
                settings.IsWebMessageEnabled(&mut web_messages)?;
                settings.AreHostObjectsAllowed(&mut host_objects)?;
                if web_messages.as_bool() || host_objects.as_bool() {
                    return Err("failed to disable privileged browser surfaces".into());
                }
                let permission_evidence = evidence.clone();
                let permission_id = spec.view_id.clone();
                let mut token = 0;
                let message_count = received_messages.clone();
                let message_evidence = evidence.clone();
                let message_id = spec.view_id.clone();
                // Telemetry only: discard all data. No command parser, host proxy or core reference exists.
                native.add_WebMessageReceived(
                    &WebMessageReceivedEventHandler::create(Box::new(move |_, _| {
                        message_count.fetch_add(1, Ordering::Relaxed);
                        message_evidence.record(
                            &message_id,
                            "unexpected-web-message",
                            "disabled web messaging unexpectedly delivered a message; discarded",
                            false,
                        );
                        Ok(())
                    })),
                    &mut token,
                )?;
                let state_evidence = evidence.clone();
                let state_id = spec.view_id.clone();
                native.cast::<ICoreWebView2_4>()?.add_DownloadStarting(
                    &DownloadStartingEventHandler::create(Box::new(move |_, args| {
                        if let Some(args) = args {
                            let state_evidence = state_evidence.clone();
                            let state_id = state_id.clone();
                            args.DownloadOperation()?.add_StateChanged(
                                &StateChangedEventHandler::create(Box::new(move |operation, _| {
                                    if let Some(operation) = operation {
                                        let mut state = COREWEBVIEW2_DOWNLOAD_STATE::default();
                                        operation.State(&mut state)?;
                                        let mut reason =
                                            COREWEBVIEW2_DOWNLOAD_INTERRUPT_REASON::default();
                                        operation.InterruptReason(&mut reason)?;
                                        state_evidence.record(
                                            &state_id,
                                            "download-native-state",
                                            &format!("state={state:?};interruptReason={reason:?}"),
                                            state != COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED,
                                        );
                                    }
                                    Ok(())
                                })),
                                &mut 0,
                            )?;
                        }
                        Ok(())
                    })),
                    &mut token,
                )?;
                // Include subframes and worker requests; older runtimes fail this probe closed.
                native
                    .cast::<ICoreWebView2_22>()?
                    .AddWebResourceRequestedFilterWithRequestSourceKinds(
                        w!("*"),
                        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                        COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
                    )?;
                let resource_policy = spec.policy.clone();
                let resource_evidence = evidence.clone();
                let resource_id = spec.view_id.clone();
                let environment = view.raw().environment();
                native.add_WebResourceRequested(
                    &WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                        if let Some(args) = args {
                            let request = args.Request()?;
                            let mut uri = PWSTR::null();
                            request.Uri(&mut uri)?;
                            let url = take_pwstr(uri);
                            if !resource_policy.allows(&url) {
                                let blocked = environment.CreateWebResourceResponse(
                                    None::<&IStream>,
                                    403,
                                    w!("Fixture origin policy"),
                                    w!("Content-Type: text/plain\r\n"),
                                )?;
                                args.SetResponse(&blocked)?;
                                resource_evidence.record(
                                    &resource_id,
                                    "resource-denied",
                                    &url,
                                    true,
                                );
                            }
                        }
                        Ok(())
                    })),
                    &mut token,
                )?;
                native.add_PermissionRequested(
                    &PermissionRequestedEventHandler::create(Box::new(move |_, args| {
                        if let Some(args) = args {
                            args.SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)?;
                            args.cast::<ICoreWebView2PermissionRequestedEventArgs3>()?
                                .SetSavesInProfile(false)?;
                            let mut kind = COREWEBVIEW2_PERMISSION_KIND::default();
                            args.PermissionKind(&mut kind)?;
                            permission_evidence.record(
                                &permission_id,
                                "permission-denied",
                                &format!("explicit native deny;kind={kind:?}"),
                                true,
                            );
                        }
                        Ok(())
                    })),
                    &mut token,
                )?;
                let frame_policy = spec.policy.clone();
                let frame_evidence = evidence.clone();
                let frame_id = spec.view_id.clone();
                native.add_FrameNavigationStarting(
                    &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                        if let Some(args) = args {
                            let mut uri = PWSTR::null();
                            args.Uri(&mut uri)?;
                            let url = take_pwstr(uri);
                            let allowed = frame_policy.allows(&url);
                            args.SetCancel(!allowed)?;
                            frame_evidence.record(
                                &frame_id,
                                "frame-navigation-policy",
                                &url,
                                allowed,
                            );
                        }
                        Ok(())
                    })),
                    &mut token,
                )?;
                let loaded_evidence = evidence.clone();
                let loaded_id = spec.view_id.clone();
                native.add_NavigationCompleted(
                    &NavigationCompletedEventHandler::create(Box::new(move |_, args| {
                        if let Some(args) = args {
                            let mut success = BOOL::default();
                            args.IsSuccess(&mut success)?;
                            loaded_evidence.record(
                                &loaded_id,
                                "navigation-completed",
                                "WebView2 IsSuccess",
                                success.as_bool(),
                            );
                        }
                        Ok(())
                    })),
                    &mut token,
                )?;
                let mut pid = 0;
                native.BrowserProcessId(&mut pid)?;
                evidence.record(
                    &spec.view_id,
                    "native-policy-configured",
                    &format!(
                        "webMessages=false;hostObjects=false;permissions=deny;browserPid={pid}"
                    ),
                    true,
                );
            }
            view.raw().load_url(&spec.initial_url)?;
            let entity = cx.new(|_| view);
            evidence.record(
                &spec.view_id,
                "created",
                &spec.user_data_partition.to_string_lossy(),
                true,
            );
            Ok(Self {
                entity: Some(entity),
                _context: context,
                id: spec.view_id,
                evidence,
                controller: opening.0.take(),
                received_messages,
                _storage: spec.storage,
            })
        }

        pub fn entity(&self) -> Option<Entity<gpui_webview::WebView>> {
            self.entity.clone()
        }
        pub fn set_visible(&self, visible: bool, cx: &App) -> Result<(), BrowserError> {
            self.entity
                .as_ref()
                .ok_or("browser closed")?
                .read(cx)
                .set_visible(visible)?;
            let mut native_visible = BOOL::default();
            unsafe {
                self.controller
                    .as_ref()
                    .ok_or("browser closed")?
                    .IsVisible(&mut native_visible)?;
            }
            if native_visible.as_bool() != visible {
                return Err("native visibility readback mismatch".into());
            }
            self.evidence.record(
                &self.id,
                "visibility",
                if visible {
                    "shown;native-readback=true"
                } else {
                    "hidden;native-readback=false"
                },
                true,
            );
            Ok(())
        }
        pub fn focus(&self, cx: &App) -> Result<(), BrowserError> {
            self.entity
                .as_ref()
                .ok_or("browser closed")?
                .read(cx)
                .raw()
                .focus()?;
            self.evidence
                .record(&self.id, "focus", "native MoveFocus requested", true);
            Ok(())
        }
        pub fn back(&self, cx: &App) -> Result<(), BrowserError> {
            unsafe {
                self.entity
                    .as_ref()
                    .ok_or("browser closed")?
                    .read(cx)
                    .raw()
                    .webview()
                    .GoBack()?;
            }
            Ok(())
        }
        pub fn close(mut self, cx: &App) -> Result<(), BrowserError> {
            let hidden = self.set_visible(false, cx);
            // Controller Close deterministically releases the native child even if the last GPUI frame retained its entity.
            if let Some(controller) = self.controller.as_ref() {
                unsafe {
                    controller.Close()?;
                }
                // Retain ownership until Close succeeds so Drop can retry on failure.
                self.controller.take();
            }
            drop(self.entity.take());
            self.evidence
                .record(&self.id, "closed", "native controller closed", true);
            hidden
        }
    }

    impl Drop for BrowserSurface {
        fn drop(&mut self) {
            if let Some(controller) = self.controller.take() {
                // The owning Shell and its surfaces are UI-thread local, including window teardown.
                let result = unsafe { controller.Close() };
                self.evidence.record(
                    &self.id,
                    "owner-drop-close",
                    "native controller close on owner teardown",
                    result.is_ok(),
                );
                if let Err(error) = result {
                    eprintln!("Owned browser controller close failed: {error}");
                }
            }
        }
    }

    #[derive(Clone)]
    pub struct BrowserConfig {
        policy: FixturePolicy,
        pub initial_url: String,
        pub start: bool,
        sequence: bool,
        retain_in_code: bool,
        delayed_io_fixture: bool,
        exit_after_sequence: Option<Duration>,
    }
    impl BrowserConfig {
        pub fn from_args(args: &[String]) -> Result<Option<Self>, BrowserError> {
            for (index, arg) in args.iter().enumerate() {
                if matches!(
                    arg.as_str(),
                    "--browser-origin" | "--browser-url" | "--browser-exit-after-sequence-ms"
                ) && !args
                    .get(index + 1)
                    .is_some_and(|value| !value.is_empty() && !value.starts_with("--"))
                {
                    return Err("browser origin/URL flag requires an explicit value".into());
                }
            }
            let origins: Vec<String> = args
                .windows(2)
                .filter(|pair| pair[0] == "--browser-origin")
                .map(|pair| pair[1].clone())
                .collect();
            let urls: Vec<_> = args
                .windows(2)
                .filter(|pair| pair[0] == "--browser-url")
                .collect();
            if origins.is_empty() {
                if !urls.is_empty()
                    || args.iter().any(|arg| {
                        matches!(
                            arg.as_str(),
                            "--browser-start"
                                | "--browser-probe-sequence"
                                | "--browser-exit-after-sequence-ms"
                                | "--browser-retain-in-code"
                                | "--browser-delayed-io-fixture"
                        )
                    })
                {
                    return Err("browser scenario requires explicit --browser-origin".into());
                }
                return Ok(None);
            }
            if urls.len() > 1 {
                return Err("only one --browser-url is allowed".into());
            }
            let initial_url = urls
                .first()
                .map(|pair| pair[1].clone())
                .unwrap_or_else(|| origins[0].clone() + "/probe");
            let policy = FixturePolicy::new(origins)?;
            if !policy.allows(&initial_url) {
                return Err("browser URL is outside owned fixture origins".into());
            }
            let sequence = args.iter().any(|arg| arg == "--browser-probe-sequence");
            let retain_in_code = args.iter().any(|arg| arg == "--browser-retain-in-code");
            if retain_in_code && (sequence || args.iter().any(|arg| arg == "--browser-start")) {
                return Err(
                    "retained Code browser tabs exclude browser-start and probe sequence".into(),
                );
            }
            let exit_values: Vec<_> = args
                .windows(2)
                .filter(|pair| pair[0] == "--browser-exit-after-sequence-ms")
                .collect();
            if exit_values.len() > 1 || !exit_values.is_empty() && !sequence {
                return Err("automatic fixture exit requires one fixed browser sequence".into());
            }
            let exit_after_sequence = if let Some(pair) = exit_values.first() {
                let millis: u64 = pair[1].parse()?;
                if !(1000..=620000).contains(&millis) {
                    return Err("fixture exit delay outside allowed bounds".into());
                }
                Some(Duration::from_millis(millis))
            } else {
                None
            };
            Ok(Some(Self {
                policy,
                initial_url,
                start: sequence || args.iter().any(|arg| arg == "--browser-start"),
                sequence,
                retain_in_code,
                delayed_io_fixture: args.iter().any(|arg| arg == "--browser-delayed-io-fixture"),
                exit_after_sequence,
            }))
        }
    }

    #[derive(Debug, Clone, Serialize)]
    pub struct BrowserSnapshot {
        pub runtime: String,
        pub live_tabs: Vec<String>,
        pub active_tab: Option<String>,
        pub route_active: bool,
        pub overlay_hidden: bool,
        pub created: u64,
        pub closed: u64,
        pub cycles_completed: u32,
        pub cycles_remaining: u32,
        pub status: String,
        pub events: Vec<BrowserEvent>,
        pub sequence: Option<sequence::ProbeSnapshot>,
        pub retained_footprint: Vec<serde_json::Value>,
    }

    // Each request owns its own receiver. Dropping it invalidates any late
    // callback, including one from an earlier tab with the same ID.
    struct FootprintRequest {
        rx: Receiver<String>,
        deadline: std::time::Instant,
    }
    impl FootprintRequest {
        fn poll(&self, now: std::time::Instant) -> Result<Option<String>, ()> {
            if now >= self.deadline { return Err(()); }
            match self.rx.try_recv() {
                Ok(raw) => Ok(Some(raw)),
                Err(mpsc::TryRecvError::Empty) => Ok(None),
                Err(mpsc::TryRecvError::Disconnected) => Err(()),
            }
        }
    }
    #[cfg(test)]
    mod footprint_tests {
        use super::*;
        #[::core::prelude::v1::test]
        fn footprint_requests_isolate_late_and_duplicate_callbacks() {
            let now = std::time::Instant::now();
            let (old_tx, old_rx) = mpsc::sync_channel(1);
            let old = FootprintRequest { rx: old_rx, deadline: now };
            assert!(old.poll(now).is_err());
            drop(old);
            let (tx, rx) = mpsc::sync_channel(1);
            let current = FootprintRequest { rx, deadline: now + Duration::from_secs(3) };
            assert!(old_tx.try_send("old".into()).is_err());
            assert_eq!(current.poll(now).unwrap(), None);
            tx.try_send("new".into()).unwrap();
            assert!(tx.try_send("duplicate".into()).is_err());
            assert_eq!(current.poll(now).unwrap().as_deref(), Some("new"));
        }
        #[::core::prelude::v1::test]
        fn browser_evidence_never_waits_on_contended_lock() {
            let evidence = BrowserEvidence::default();
            let guard = evidence.events.lock().unwrap();
            evidence.record("tab", "test", "blocked", true);
            assert!(evidence.snapshot().is_empty());
            drop(guard);
            evidence.record(&"x".repeat(1000), "test", "ready", true);
            assert_eq!(evidence.snapshot()[0].view.len(), 64);
        }
    }

    pub struct BrowserPanel {
        _profile: Arc<PilotProfile>,
        config: Option<BrowserConfig>,
        tabs: Vec<BrowserSurface>,
        active: Option<usize>,
        route_active: bool,
        overlay: bool,
        status: String,
        evidence: BrowserEvidence,
        popups: SyncSender<PopupRequest>,
        popup_rx: Receiver<PopupRequest>,
        serial: u64,
        created: u64,
        closed: u64,
        cycles_completed: u32,
        cycles_remaining: u32,
        cycling_tab: Option<String>,
        event_revision: u64,
        runtime: String,
        last_closed: Option<String>,
        sequence: Option<sequence::ProbeSequence>,
        exit_after_sequence: Option<Duration>,
        sequence_ended_at: Option<std::time::Instant>,
        io: SyncSender<BrowserIoJob>,
        prepared: Receiver<PreparedOpen>,
        pending_open: HashSet<String>,
        requested_active: Option<String>,
        footprint_pending: HashMap<String, FootprintRequest>,
        retained_footprint: Vec<serde_json::Value>,
    }

    impl BrowserPanel {
        pub fn new(
            profile: Arc<PilotProfile>,
            config: Option<BrowserConfig>,
            window: &mut Window,
            cx: &mut Context<Self>,
        ) -> Self {
            let (popups, popup_rx) = mpsc::sync_channel(8);
            let start = config.as_ref().is_some_and(|config| config.start);
            let sequence = config
                .as_ref()
                .is_some_and(|config| config.sequence)
                .then(sequence::ProbeSequence::new);
            let exit_after_sequence = config
                .as_ref()
                .and_then(|config| config.exit_after_sequence);
            let evidence = BrowserEvidence::default();
            let (io, prepared) = storage_worker(
                profile.clone(),
                evidence.clone(),
                config
                    .as_ref()
                    .is_some_and(|config| config.delayed_io_fixture),
            );
            let seed = start || config.as_ref().is_some_and(|config| config.retain_in_code);
            let mut panel = Self { _profile: profile, config, tabs: Vec::new(), active: None, route_active: start, overlay: false,
                status: "Start owned loopback fixtures and supply --browser-origin to enable this probe.".into(), evidence, popups, popup_rx,
                serial: 0, created: 0, closed: 0, cycles_completed: 0, cycles_remaining: 0, cycling_tab: None, event_revision: 0,
                runtime: wry::webview_version().unwrap_or_else(|error| format!("unavailable: {error}")), last_closed: None, sequence, exit_after_sequence, sequence_ended_at: None,
                io, prepared, pending_open: HashSet::new(), requested_active: None, footprint_pending: HashMap::new(), retained_footprint: Vec::new() };
            if seed {
                panel.open_named("cookie-A", None, window, cx);
                panel.open_named("cookie-B", None, window, cx);
                panel.requested_active = Some("cookie-A".into());
            }
            cx.spawn_in(window, async move |this, cx| loop {
                cx.background_executor()
                    .timer(Duration::from_millis(200))
                    .await;
                if this
                    .update_in(cx, |this, window, cx| this.poll(window, cx))
                    .is_err()
                {
                    break;
                }
            })
            .detach();
            panel
        }

        pub fn snapshot(&self) -> BrowserSnapshot {
            BrowserSnapshot {
                runtime: self.runtime.clone(),
                live_tabs: self.tabs.iter().map(|tab| tab.id.clone()).collect(),
                active_tab: self
                    .active
                    .and_then(|index| self.tabs.get(index))
                    .map(|tab| tab.id.clone()),
                route_active: self.route_active,
                overlay_hidden: self.overlay,
                created: self.created,
                closed: self.closed,
                cycles_completed: self.cycles_completed,
                cycles_remaining: self.cycles_remaining,
                status: self.status.clone(),
                events: self.evidence.snapshot(),
                sequence: self.sequence.as_ref().map(|sequence| sequence.snapshot()),
                retained_footprint: self.retained_footprint.clone(),
            }
        }

        fn outcome(&mut self, result: Result<(), BrowserError>) {
            if let Err(error) = result {
                self.status = format!("Browser operation failed: {error}");
                self.evidence
                    .record("panel", "operation-error", &error.to_string(), false);
            }
        }

        fn sync_visibility(&mut self, focus: bool, cx: &App) {
            for index in 0..self.tabs.len() {
                let visible = self.route_active && !self.overlay && self.active == Some(index);
                let result = self.tabs[index].set_visible(visible, cx);
                self.outcome(result);
            }
            if focus && self.route_active && !self.overlay {
                if let Some(tab) = self.active.and_then(|index| self.tabs.get(index)) {
                    let result = tab.focus(cx);
                    self.outcome(result);
                }
            }
        }

        pub fn set_route_active(&mut self, active: bool, cx: &mut Context<Self>) {
            self.route_active = active;
            self.sync_visibility(active, cx);
            cx.notify();
        }

        fn activate(&mut self, index: usize, cx: &mut Context<Self>) {
            if index < self.tabs.len() {
                self.active = Some(index);
                self.sync_visibility(true, cx);
                cx.notify();
            }
        }

        fn open_named(
            &mut self,
            id: &str,
            url: Option<String>,
            window: &mut Window,
            cx: &mut Context<Self>,
        ) {
            if let Some(index) = self.tabs.iter().position(|tab| tab.id == id) {
                self.activate(index, cx);
                return;
            }
            if self.pending_open.contains(id) {
                self.requested_active = Some(id.into());
                return;
            }
            if self.tabs.len() + self.pending_open.len() >= 24 {
                self.status = "At most 24 retained fixture tabs are allowed.".into();
                return;
            }
            let Some(config) = self.config.clone() else {
                return;
            };
            if !valid_partition(id) {
                self.outcome(Err("invalid fixture tab identity".into()));
                return;
            }
            let _ = window; // Native window ownership remains on this thread; preparation receives no UI handles.
            self.pending_open.insert(id.into());
            self.requested_active = Some(id.into());
            if self
                .io
                .try_send(BrowserIoJob::Prepare {
                    id: id.into(),
                    url: url.unwrap_or(config.initial_url),
                    policy: config.policy,
                    fixed_hidden: config.retain_in_code,
                })
                .is_err()
            {
                self.pending_open.remove(id);
                self.outcome(Err("bounded browser preparation queue unavailable".into()));
            } else {
                self.status = format!("Preparing isolated fixture partition {id}…");
            }
            cx.notify();
        }

        fn close_active(&mut self, cx: &mut Context<Self>) {
            if let Some(index) = self.active.take() {
                if index < self.tabs.len() {
                    let tab = self.tabs.remove(index);
                    self.footprint_pending.remove(&tab.id);
                    self.last_closed = Some(tab.id.clone());
                    let result = tab.close(cx);
                    self.outcome(result);
                    self.closed += 1;
                    self.active = (!self.tabs.is_empty())
                        .then_some(index.min(self.tabs.len().saturating_sub(1)));
                    self.sync_visibility(true, cx);
                }
            }
            cx.notify();
        }

        fn poll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
            let mut ready = Vec::new();
            let now = std::time::Instant::now();
            self.footprint_pending.retain(|id, request| {
                match request.poll(now) {
                    Ok(Some(raw)) => { ready.push((id.clone(), raw)); false }
                    Ok(None) => true,
                    Err(()) => false,
                }
            });
            for (id, raw) in ready {
                if raw.len() <= 16384 {
                    if let Ok(mut value) = serde_json::from_str::<serde_json::Value>(&raw) {
                        if value["loadComplete"] == true {
                            let mut visible = BOOL::default();
                            let readback = self
                                .tabs
                                .iter()
                                .find(|tab| tab.id == id)
                                .and_then(|tab| tab.controller.as_ref())
                                .map(|controller| unsafe { controller.IsVisible(&mut visible) });
                            value["partition"] = id.into();
                            value["nativeVisible"] = visible.as_bool().into();
                            value["visibilityReadbackSucceeded"] =
                                readback.is_some_and(|result| result.is_ok()).into();
                            self.retained_footprint.push(value);
                            cx.notify();
                        }
                    }
                }
            }
            while let Ok(prepared) = self.prepared.try_recv() {
                self.pending_open.remove(&prepared.id);
                let result = prepared
                    .result
                    .map_err(|error| -> BrowserError { error.into() })
                    .and_then(|spec| {
                        BrowserSurface::open(
                            spec,
                            self.popups.clone(),
                            self.io.clone(),
                            self.evidence.clone(),
                            window,
                            cx,
                        )
                    });
                match result {
                    Ok(surface) => {
                        self.tabs.push(surface);
                        self.created += 1;
                        let activate = self.requested_active.as_deref()
                            == Some(prepared.id.as_str())
                            || self.active.is_none();
                        if activate {
                            self.active = Some(self.tabs.len() - 1);
                        }
                        self.status =
                            format!("Opened {}; fixture-only, no privileged IPC.", prepared.id);
                        self.sync_visibility(activate, cx);
                    }
                    Err(error) => self.outcome(Err(error)),
                }
                cx.notify();
            }
            if self
                .config
                .as_ref()
                .is_some_and(|config| config.retain_in_code)
            {
                for tab in &self.tabs {
                    if self.footprint_pending.contains_key(&tab.id)
                        || self
                            .retained_footprint
                            .iter()
                            .any(|value| value["partition"].as_str() == Some(tab.id.as_str()))
                    {
                        continue;
                    }
                    if let Some(entity) = &tab.entity {
                        let (tx, rx) = mpsc::sync_channel(1);
                        let deadline = std::time::Instant::now() + Duration::from_secs(3);
                        let submitted = entity.read(cx).raw().evaluate_script_with_callback(
                            "(()=>({loadComplete:document.readyState==='complete'&&!!document.querySelector('textarea#draft'),url:location.href,innerWidth,innerHeight,devicePixelRatio}))()",
                            move |raw| {
                                // A duplicate or late callback cannot consume another request's capacity.
                                if raw.len() <= 16384 { let _ = tx.try_send(raw); }
                            },
                        ).is_ok();
                        if submitted {
                            self.footprint_pending.insert(tab.id.clone(), FootprintRequest { rx, deadline });
                        }
                    }
                }
            }
            while let Ok(popup) = self.popup_rx.try_recv() {
                self.serial += 1;
                self.open_named(
                    &format!("popup-{}", self.serial),
                    Some(popup.url),
                    window,
                    cx,
                );
            }
            if self.cycles_remaining > 0 && self.route_active && !self.overlay {
                if let Some(id) = self.cycling_tab.clone() {
                    if let Some(index) = self.tabs.iter().position(|tab| tab.id == id) {
                        self.active = Some(index);
                        self.close_active(cx);
                        self.cycles_completed += 1;
                        self.cycles_remaining -= 1;
                        self.cycling_tab = None;
                    } else if !self.pending_open.contains(&id) {
                        self.cycles_remaining = 0;
                        self.cycling_tab = None;
                    }
                } else {
                    self.serial += 1;
                    let id = format!("cycle-{}", self.serial);
                    self.open_named(&id, None, window, cx);
                    if self.pending_open.contains(&id) {
                        self.cycling_tab = Some(id);
                    } else {
                        self.cycles_remaining = 0;
                    }
                }
            }
            if let Some(mut sequence) = self.sequence.take() {
                sequence.tick(self, window, cx);
                self.sequence = Some(sequence);
            }
            if self
                .sequence
                .as_ref()
                .is_some_and(|sequence| sequence.ended())
            {
                let ended = self
                    .sequence_ended_at
                    .get_or_insert_with(std::time::Instant::now);
                if self
                    .exit_after_sequence
                    .is_some_and(|delay| ended.elapsed() >= delay)
                {
                    while !self.tabs.is_empty() {
                        self.active = Some(self.tabs.len() - 1);
                        self.close_active(cx);
                    }
                    self.evidence.record(
                        "panel",
                        "graceful-owned-shutdown",
                        "all owned native controllers closed on UI thread",
                        true,
                    );
                    window.remove_window();
                    return;
                }
            }
            let revision = self.evidence.revision.load(Ordering::Relaxed);
            if revision != self.event_revision {
                self.event_revision = revision;
                cx.notify();
            }
        }
    }

    impl Render for BrowserPanel {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let enabled = self.config.is_some();
            let active = self
                .active
                .and_then(|index| self.tabs.get(index))
                .and_then(|tab| tab.entity());
            let overlay = self.overlay;
            div().size_full().flex().flex_col().gap_2()
                .child(div().flex().flex_wrap().gap_2()
                    .child(Button::new("pilot.browser.tab-a").label("Tab A").accessibility_id("pilot.browser.tab-a").accessibility_label("Browser tab A").disabled(!enabled)
                        .on_click(cx.listener(|this, _, window, cx| this.open_named("cookie-A", None, window, cx))))
                    .child(Button::new("pilot.browser.tab-b").label("Tab B").accessibility_id("pilot.browser.tab-b").accessibility_label("Browser tab B").disabled(!enabled)
                        .on_click(cx.listener(|this, _, window, cx| this.open_named("cookie-B", None, window, cx))))
                    .child(Button::new("pilot.browser.new").label("New tab").accessibility_id("pilot.browser.new").accessibility_label("New browser tab").disabled(!enabled)
                        .on_click(cx.listener(|this, _, window, cx| { this.serial += 1; this.open_named(&format!("tab-{}", this.serial), None, window, cx); })))
                    .child(Button::new("pilot.browser.close").label("Close tab").accessibility_id("pilot.browser.close").accessibility_label("Close browser tab").disabled(active.is_none())
                        .on_click(cx.listener(|this, _, _, cx| this.close_active(cx))))
                    .child(Button::new("pilot.browser.reopen").label("Reopen tab").accessibility_id("pilot.browser.reopen").accessibility_label("Reopen browser tab").disabled(self.last_closed.is_none())
                        .on_click(cx.listener(|this, _, window, cx| { if let Some(id) = this.last_closed.clone() { this.open_named(&id, None, window, cx); } })))
                    .child(Button::new("pilot.browser.back").label("Back").accessibility_id("pilot.browser.back").accessibility_label("Browser back").disabled(active.is_none())
                        .on_click(cx.listener(|this, _, _, cx| { if let Some(tab) = this.active.and_then(|index| this.tabs.get(index)) { let result = tab.back(cx); this.outcome(result); } cx.notify(); }))))
                .child(div().flex().gap_2()
                    .child(Button::new("pilot.browser.overlay").label("Native overlay").accessibility_id("pilot.browser.overlay").accessibility_label("Open native browser overlay").disabled(active.is_none())
                        .on_click(cx.listener(|this, _, _, cx| { this.overlay = true; this.sync_visibility(false, cx); cx.notify(); })))
                    .child(Button::new("pilot.browser.cycle").label("Cycle 20 tabs").accessibility_id("pilot.browser.cycle").accessibility_label("Cycle twenty browser tabs").disabled(!enabled || self.cycles_remaining > 0)
                        .on_click(cx.listener(|this, _, _, cx| { this.cycles_remaining = 20; this.cycles_completed = 0; cx.notify(); }))))
                .child(div().text_size(px(12.)).text_color(rgb(0xcccccc)).child(self.status.clone()))
                .child(div().flex_1().min_h_0().border_1().border_color(rgb(0x555555))
                    .when(overlay, |view| view.child(div().size_full().flex().flex_col().gap_4().p_6().bg(rgb(0x242424))
                        .child(div().text_size(px(20.)).child("Native overlay — retained browser is hidden"))
                        .child(div().child("Dismiss to restore the active tab and keyboard focus. Its state remains loaded."))
                        .child(Button::new("pilot.browser.dismiss").label("Dismiss and restore browser").accessibility_id("pilot.browser.dismiss").accessibility_label("Dismiss native overlay and restore browser")
                            .on_click(cx.listener(|this, _, _, cx| { this.overlay = false; this.sync_visibility(true, cx); cx.notify(); })))))
                    .when(!overlay, |view| view.children(active)))
        }
    }

    mod sequence {
        include!("browser_sequence.rs");
    }
}

pub use native::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seeded_native_readiness_requires_both_distinct_prepared_surfaces() {
        for missing in [
            vec![],
            vec!["cookie-A"],
            vec!["cookie-B"],
            vec!["cookie-A", "cookie-A"],
        ] {
            assert!(!seeded_native_ready(&missing), "{missing:?}");
        }
        assert!(seeded_native_ready(&["cookie-A", "cookie-B"]));
        assert!(seeded_native_ready(&["cookie-B", "cookie-A"]));
    }

    #[test]
    fn delayed_second_preparation_cannot_freeze_initial_policy_capture() {
        let (ready_tx, ready_rx) = std::sync::mpsc::sync_channel(1);
        let (release_tx, release_rx) = std::sync::mpsc::sync_channel(1);
        let worker = std::thread::spawn(move || {
            ready_tx.send("cookie-A").unwrap();
            release_rx.recv().unwrap();
            ready_tx.send("cookie-B").unwrap();
        });
        let mut prepared = vec![ready_rx.recv().unwrap()];
        let premature_capture = seeded_native_ready(&prepared).then(|| prepared.clone());
        release_tx.send(()).unwrap();
        prepared.push(ready_rx.recv().unwrap());
        worker.join().unwrap();
        assert!(
            premature_capture.is_none(),
            "a fast page A must not freeze policy evidence before delayed B exists"
        );
        assert_eq!(
            seeded_native_ready(&prepared).then(|| prepared.clone()),
            Some(vec!["cookie-A", "cookie-B"])
        );
    }

    // A widened authority check would permit file, credential, suffix or port attacks.
    #[test]
    fn navigation_accepts_only_exact_owned_loopback_authorities() {
        let policy = FixturePolicy::new(vec![
            "http://127.0.0.1:41001".into(),
            "http://127.0.0.1:41002".into(),
        ])
        .unwrap();
        for allowed in [
            "http://127.0.0.1:41001/probe",
            "http://127.0.0.1:41002/popup?x=1#ok",
        ] {
            assert!(policy.allows(allowed), "{allowed}");
        }
        for denied in [
            "https://127.0.0.1:41001/probe",
            "http://127.0.0.1:41003/probe",
            "http://127.0.0.1:41001.evil.invalid/",
            "http://127.0.0.1:41001@evil.invalid/",
            "http://localhost:41001/",
            "file:///C:/Windows/win.ini",
            "data:text/html,attack",
            "javascript:alert(1)",
            "http://127.0.0.1:41001\\@evil.invalid/",
            "http://127.0.0.1:41001/\nattack",
        ] {
            assert!(!policy.allows(denied), "{denied}");
        }
        for denied in [
            "http://127.0.0.1:0",
            "http://127.0.0.1:041001",
            "http://127.0.0.1:41001/path",
            "http://0.0.0.0:41001",
            "http://localhost:41001",
        ] {
            assert!(FixturePolicy::new(vec![denied.into()]).is_err(), "{denied}");
        }
    }

    // A new tab may not point its user-data directory outside its leased fixture profile.
    #[test]
    fn partition_identity_rejects_traversal_and_ambiguous_names() {
        for valid in ["tab-1", "popup_2", "cookie-A"] {
            assert!(valid_partition(valid));
        }
        for invalid in [
            "",
            ".",
            "..",
            "../production",
            "C:\\profile",
            "a/b",
            "a\\b",
            "a:b",
            "a b",
            "CON",
            "nul",
            "COM1",
            "LPT9",
            "trailing.",
        ] {
            assert!(!valid_partition(invalid), "{invalid}");
        }
        assert!(!valid_partition(&"a".repeat(65)));
    }

    // Remote pages must never acquire authority by matching an editor URL or message name.
    #[test]
    fn remote_policy_rejects_draft_process_and_document_commands() {
        for method in ["draft.save", "process.launch", "document.save"] {
            let policy = MessagePolicy::remote();
            assert!(!policy.authorize(
                "http://127.0.0.1:41001",
                true,
                "fixture-document",
                "token",
                method,
                1
            ));
        }
    }

    // Origin claims in payloads cannot replace the observed origin/main-frame identity.
    #[test]
    fn editor_capability_rejects_wrong_origin_frame_document_token_and_size() {
        let policy = MessagePolicy::editor(
            "http://127.0.0.1:41001",
            "fixture-document",
            "test-capability",
        );
        assert!(policy.authorize(
            "http://127.0.0.1:41001",
            true,
            "fixture-document",
            "test-capability",
            "document.save",
            65536
        ));
        for (origin, main, document, token, method, bytes) in [
            (
                "http://127.0.0.1:41002",
                true,
                "fixture-document",
                "test-capability",
                "document.save",
                1,
            ),
            (
                "http://127.0.0.1:41001",
                false,
                "fixture-document",
                "test-capability",
                "document.save",
                1,
            ),
            (
                "http://127.0.0.1:41001",
                true,
                "other-document",
                "test-capability",
                "document.save",
                1,
            ),
            (
                "http://127.0.0.1:41001",
                true,
                "fixture-document",
                "spoofed",
                "document.save",
                1,
            ),
            (
                "http://127.0.0.1:41001",
                true,
                "fixture-document",
                "test-capability",
                "draft.save",
                1,
            ),
            (
                "http://127.0.0.1:41001",
                true,
                "fixture-document",
                "test-capability",
                "process.launch",
                1,
            ),
            (
                "http://127.0.0.1:41001",
                true,
                "fixture-document",
                "test-capability",
                "document.save",
                65537,
            ),
        ] {
            assert!(!policy.authorize(origin, main, document, token, method, bytes));
        }
    }

    // Revocation is immediate and cannot be reversed by navigating back to the same origin.
    #[test]
    fn navigation_invalidates_editor_capability_permanently() {
        let mut policy = MessagePolicy::editor(
            "http://127.0.0.1:41001",
            "fixture-document",
            "test-capability",
        );
        assert!(policy.authorize(
            "http://127.0.0.1:41001",
            true,
            "fixture-document",
            "test-capability",
            "document.save",
            1
        ));
        policy.navigation_started();
        assert!(!policy.authorize(
            "http://127.0.0.1:41001",
            true,
            "fixture-document",
            "test-capability",
            "document.save",
            1
        ));
    }

    #[test]
    fn browser_cli_rejects_missing_values_and_unowned_initial_urls() {
        for args in [
            vec!["--browser-origin"],
            vec!["--browser-url"],
            vec!["--browser-origin", "--browser-start"],
            vec![
                "--browser-origin",
                "http://127.0.0.1:41001",
                "--browser-url",
                "https://example.com",
            ],
            vec!["--browser-start"],
        ] {
            assert!(
                BrowserConfig::from_args(
                    &args.iter().map(|arg| arg.to_string()).collect::<Vec<_>>()
                )
                .is_err(),
                "{args:?}"
            );
        }
        assert!(BrowserConfig::from_args(&[]).unwrap().is_none());
    }

    #[test]
    fn retained_code_tabs_require_owned_origins_and_exclude_foreground_probe_modes() {
        let parse = |flags: &[&str]| {
            BrowserConfig::from_args(&flags.iter().map(|arg| arg.to_string()).collect::<Vec<_>>())
        };
        assert!(parse(&["--browser-retain-in-code"]).is_err());
        for incompatible in ["--browser-start", "--browser-probe-sequence"] {
            assert!(parse(&[
                "--browser-origin",
                "http://127.0.0.1:41001",
                "--browser-retain-in-code",
                incompatible
            ])
            .is_err());
        }
        assert!(
            !parse(&[
                "--browser-origin",
                "http://127.0.0.1:41001",
                "--browser-retain-in-code"
            ])
            .unwrap()
            .unwrap()
            .start
        );
        assert!(parse(&["--browser-delayed-io-fixture"]).is_err());
    }

    #[test]
    fn runtime_userdata_path_preserves_local_drive_identity_and_rejects_network_or_relative_paths()
    {
        use std::path::{Path, PathBuf};
        assert_eq!(
            runtime_user_data_path(Path::new(r"\\?\C:\pilot\profiles\run")).unwrap(),
            PathBuf::from(r"C:\pilot\profiles\run")
        );
        assert_eq!(
            runtime_user_data_path(Path::new(r"D:\pilot\你好")).unwrap(),
            PathBuf::from(r"D:\pilot\你好")
        );
        for denied in [
            r"\\?\UNC\server\share",
            r"\\server\share",
            "relative",
            r"C:relative",
        ] {
            assert!(runtime_user_data_path(Path::new(denied)).is_err());
        }
    }

    #[test]
    fn fixture_autoexit_requires_sequence_and_bounded_unambiguous_delay() {
        let base = ["--browser-origin", "http://127.0.0.1:41001"];
        for extra in [
            vec!["--browser-exit-after-sequence-ms"],
            vec!["--browser-exit-after-sequence-ms", "1000"],
            vec![
                "--browser-probe-sequence",
                "--browser-exit-after-sequence-ms",
                "0",
            ],
            vec![
                "--browser-probe-sequence",
                "--browser-exit-after-sequence-ms",
                "999999999",
            ],
            vec![
                "--browser-probe-sequence",
                "--browser-exit-after-sequence-ms",
                "1000",
                "--browser-exit-after-sequence-ms",
                "1000",
            ],
        ] {
            let args = base
                .iter()
                .chain(extra.iter())
                .map(|arg| arg.to_string())
                .collect::<Vec<_>>();
            assert!(BrowserConfig::from_args(&args).is_err());
        }
    }
}
