//! Fixture-only native platform surface. Every mutating OS probe needs a click.
//! Receipts report observations; they do not substitute for root-owned GUI proof.
#[path = "platform_probe_os.rs"]
mod os;
use crate::{
    continuation_shell::{
        LifecycleBindings, NativeConstructor, NativeSurface, SurfaceClose, SurfaceHooks,
    },
    platform_runtime::{
        FileGrantCapability, NativeModalUi, Pending, PlatformRuntime, RuntimeReply,
    },
};
use gpui_kit::{
    component::{button::Button, Disableable},
    *,
};
use musebench_platform::{
    background::OwnerReceipt,
    profile::PilotProfile,
    services::{FilePurpose, PlatformError, PlatformOutcome, PlatformRequest},
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs::{File, OpenOptions},
    io::{Read, Write},
    path::PathBuf,
    rc::Rc,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
    thread::JoinHandle,
    time::Duration,
};
static SERIAL: AtomicU64 = AtomicU64::new(1);
fn outcome_status(outcome: &PlatformOutcome<RuntimeReply>) -> &'static str {
    match outcome {
        PlatformOutcome::Completed(_) => "completed",
        PlatformOutcome::Cancelled => "cancelled",
        PlatformOutcome::Denied => "denied",
        PlatformOutcome::Unavailable(_) => "unavailable",
        PlatformOutcome::Unknown(_) => "unknown",
    }
}

#[derive(Clone, Copy)]
enum Action {
    Cancel,
    Open,
    SaveDecline,
    Clipboard,
    External,
    Protection,
    Dictation,
    Revoke,
}
impl Action {
    fn key(self) -> &'static str {
        match self {
            Self::Cancel => "cancel",
            Self::Open => "select",
            Self::SaveDecline => "overwrite",
            Self::Clipboard => "clipboard",
            Self::External => "external",
            Self::Protection => "protection",
            Self::Dictation => "dictation",
            Self::Revoke => "revoke",
        }
    }
}
#[derive(Debug, PartialEq, Eq)]
enum FixtureError {
    ProfileInvalid,
    CreateFailed,
    CleanupUnknown,
    WriteFailed,
    SyncFailed,
}

fn write_fixture<W: Write>(file: &mut W, sync: impl FnOnce(&mut W) -> std::io::Result<()>) -> Result<(), FixtureError> {
    file.write_all(os::FIXTURE_BYTES).map_err(|_| FixtureError::WriteFailed)?;
    sync(file).map_err(|_| FixtureError::SyncFailed)
}

fn fixture_disposition(file: &File, pending: bool) -> Result<(), FixtureError> {
    use std::{ffi::c_void, os::windows::io::AsRawHandle};
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetFileInformationByHandle(handle: *mut c_void, class: i32, info: *const c_void, size: u32) -> i32;
    }
    let flag = i32::from(pending);
    // SAFETY: FileDispositionInfo (4) takes one Win32 BOOL. The exclusive
    // new file and stack input both outlive the synchronous call.
    let ok = unsafe {
        SetFileInformationByHandle(file.as_raw_handle(), 4, (&flag as *const i32).cast(), 4)
    };
    if ok == 0 { Err(FixtureError::CleanupUnknown) } else { Ok(()) }
}

fn create_fixture(path: &std::path::Path, sync: impl FnOnce(&mut File) -> std::io::Result<()>) -> Result<(), FixtureError> {
    use std::os::windows::fs::OpenOptionsExt;
    const GENERIC_WRITE_DELETE: u32 = 0x4000_0000 | 0x0001_0000;
    let mut file = OpenOptions::new().write(true).create_new(true)
        .share_mode(0).access_mode(GENERIC_WRITE_DELETE).open(path)
        .map_err(|_| FixtureError::CreateFailed)?;
    // Only the owned handle can publish this fixture. A process exit after
    // arming disposition removes incomplete bytes without a path-based delete.
    fixture_disposition(&file, true)?;
    write_fixture(&mut file, sync)?;
    fixture_disposition(&file, false)
}

enum Job {
    Prepare(JoinHandle<Result<PathBuf, FixtureError>>),
    Modal(Action, NativeModalUi),
    Consume(
        Pending<Result<File, PlatformError>>,
        FileGrantCapability,
        bool,
    ),
    Read(JoinHandle<bool>, FileGrantCapability, bool),
    Reconsume(Pending<Result<File, PlatformError>>, bool),
    Native(Action, Pending<PlatformOutcome<RuntimeReply>>),
    Os(Action, JoinHandle<Value>),
}
pub fn native_constructor(
    profile: Arc<PilotProfile>,
    generation: String,
    native_generation: u64,
    lifecycle: LifecycleBindings,
) -> NativeConstructor {
    Rc::new(move |_, window, cx| {
        let hwnd = match HasWindowHandle::window_handle(window)
            .map_err(|_| "native-window-unavailable")?
            .as_raw()
        {
            RawWindowHandle::Win32(value) => value.hwnd.get() as usize,
            _ => return Err("windows-required"),
        };
        let serial = SERIAL.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            .map_err(|_| "platform-probe-owner-exhausted")?;
        let owner = format!("platform-probe-{native_generation}-{serial}");
        let runtime = PlatformRuntime::new(hwnd, native_generation, owner.clone())
            .map_err(|_| "platform-runtime-unavailable")?;
        let fixture_profile = profile.clone();
        let preparing = std::thread::spawn(move || {
            fixture_profile
                .revalidate_owned_paths()
                .map_err(|_| FixtureError::ProfileInvalid)?;
            let path = fixture_profile.data_dir.join(os::FIXTURE_NAME);
            create_fixture(&path, |file| file.sync_all())?;
            Ok(path)
        });
        let entity = cx.new(|cx| {
            cx.spawn_in(window, async move |this, cx| loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                if this
                    .update_in(cx, |this: &mut PlatformProbe, window, cx| {
                        this.poll(window, cx)
                    })
                    .is_err()
                {
                    break;
                }
            })
            .detach();
            PlatformProbe {
                _profile: profile.clone(),
                generation: generation.clone(),
                owner: owner.clone(),
                hwnd,
                runtime,
                epoch: 1,
                focus: cx.focus_handle(),
                visible: false,
                closing: false,
                fixture: None,
                pending: Some(Job::Prepare(preparing)),
                receipts: BTreeMap::new(),
                status: "Preparing isolated synthetic fixture…".into(),
            }
        });
        let visibility = entity.downgrade();
        let snapshot = entity.downgrade();
        let close = entity.downgrade();
        lifecycle.borrow_mut().insert(
            owner.clone(),
            SurfaceHooks {
                visibility: Some(Rc::new(move |visible, _, cx| {
                    visibility
                        .update(cx, |this, cx| {
                            if this.visible != visible {
                                let Some(next) = this.epoch.checked_add(1)
                                    .filter(|epoch| this.runtime.set_document_epoch(*epoch).is_ok()) else {
                                    this.runtime.revoke();
                                    this.visible = false;
                                    this.status = "Platform probe ownership expired. Reopen the fixture.".into();
                                    cx.notify();
                                    return Err("platform-probe-owner-expired");
                                };
                                this.epoch = next;
                            }
                            this.visible = visible;
                            cx.notify();
                            Ok(())
                        })
                        .unwrap_or(Err("platform-probe-closed"))
                })),
                snapshot: Some(Rc::new(move |cx| {
                    snapshot
                        .upgrade()
                        .map(|e| e.read(cx).snapshot())
                        .unwrap_or(Value::Null)
                })),
                resume_close: None,
            },
        );
        Ok(NativeSurface {
            view: entity.into(),
            owner_id: owner,
            close: Rc::new(move |request, _, cx| {
                close
                    .update(cx, |this, cx| this.close(request, cx))
                    .ok()
                    .flatten()
            }),
        })
    })
}
struct PlatformProbe {
    _profile: Arc<PilotProfile>,
    generation: String,
    owner: String,
    hwnd: usize,
    runtime: PlatformRuntime,
    epoch: u64,
    focus: FocusHandle,
    visible: bool,
    closing: bool,
    fixture: Option<PathBuf>,
    pending: Option<Job>,
    receipts: BTreeMap<String, Value>,
    status: String,
}
impl PlatformProbe {
    fn snapshot(&self) -> Value {
        json!({"kind":"actual-isolated-native-platform-window","generation":self.generation,"ownerId":self.owner,"processId":std::process::id(),"fixtureSha256":os::digest(os::FIXTURE_BYTES),"fixtureName":os::FIXTURE_NAME,"busy":self.pending.is_some(),"closing":self.closing,"observations":self.receipts,"unavailable":{"tray":"Shell_NotifyIcon owner callback and source tray ticket acknowledgement are not bound","notifications":"isolated notification app identity and source policy acknowledgement are not bound","shortcut":"native key binding to source command/focus routing is not registered","dictation":"microphone permission defaults to denied; no capture helper is launched"}})
    }
    fn record(&mut self, action: Action, receipt: Value) {
        self.status = format!(
            "{}: {}",
            action.key(),
            receipt["status"].as_str().unwrap_or("unknown")
        );
        self.receipts.insert(action.key().into(), receipt);
    }
    fn start(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending.is_some() || self.closing || self.fixture.is_none() || !self.visible {
            return;
        }
        let job = match action {
            Action::Cancel | Action::Open | Action::SaveDecline => {
                let request = if matches!(action, Action::SaveDecline) {
                    PlatformRequest::PickSave {
                        purpose: FilePurpose::WorkExport,
                        suggested_name: os::FIXTURE_NAME.into(),
                        filters: vec![],
                    }
                } else {
                    PlatformRequest::PickOpen {
                        purpose: FilePurpose::WorkImport,
                        filters: vec![],
                    }
                };
                // This isolated surface has no retained WebView. Product callers
                // provide the bound view visibility callback to this same guard.
                if window.focused(cx).is_none() {
                    self.focus.focus(window, cx);
                }
                match NativeModalUi::begin(&mut self.runtime, request, self.epoch, window, cx, None)
                {
                    Ok(request) => Some(Job::Modal(action, request)),
                    Err(_) => {
                        self.record(action, json!({"status":"denied"}));
                        None
                    }
                }
            }
            Action::External => {
                // This literal is not accepted as a shell target. A rejected
                // request returns before the STA queue, so dispatch count is zero.
                match self.runtime.request_native(PlatformRequest::ExternalOpen {
                    destination: "javascript:synthetic_probe".into(),
                }) {
                    Err(PlatformError::Denied) => {
                        self.record(action,json!({"status":"denied","shellDispatches":0,"rejectedBeforeDispatch":true}));
                        None
                    }
                    Ok(reply) => Some(Job::Native(action, reply)),
                    Err(_) => {
                        self.record(action, json!({"status":"unavailable"}));
                        None
                    }
                }
            }
            Action::Clipboard => {
                let hwnd = self.hwnd;
                Some(Job::Os(
                    action,
                    std::thread::spawn(move || os::clipboard_roundtrip(hwnd)),
                ))
            }
            Action::Protection => Some(Job::Os(
                action,
                std::thread::spawn(os::synthetic_protection),
            )),
            Action::Dictation => {
                match self.runtime.request_native(PlatformRequest::Dictation {
                    command: musebench_platform::services::DictationCommand::Start,
                }) {
                    Err(PlatformError::Denied) => {
                        self.record(action, json!({"status":"denied","captureStarted":false,"microphonePermission":"default-denied"}));
                        None
                    }
                    Ok(reply) => Some(Job::Native(action, reply)),
                    Err(_) => {
                        self.record(action, json!({"status":"unavailable"}));
                        None
                    }
                }
            }
            Action::Revoke => {
                self.runtime.revoke();
                let denied = self
                    .runtime
                    .request_native(PlatformRequest::ClipboardReadText {})
                    .is_err();
                self.record(action,json!({"status":if denied {"completed"}else{"failed"},"lateRequest":if denied {"denied"}else{"failed"}}));
                None
            }
        };
        if job.is_some() {
            self.status = format!(
                "{} pending — complete the owned Windows dialog if shown",
                action.key()
            );
        }
        self.pending = job;
        cx.notify();
    }
    fn poll(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(job) = self.pending.take() else {
            return;
        };
        self.pending = match job {
            Job::Prepare(task) if task.is_finished() => {
                match task.join() {
                    Ok(Ok(path)) => {
                        self.fixture = Some(path);
                        self.status="Ready. Use each native probe button; revoke last, then close normally.".into();
                    }
                    Ok(Err(FixtureError::ProfileInvalid | FixtureError::CreateFailed)) => {
                        self.status = "Synthetic fixture could not be created; no OS actions enabled. Existing files were not replaced.".into();
                    }
                    Ok(Err(FixtureError::CleanupUnknown)) => {
                        self.status = "Fixture cleanup could not be confirmed. Use a new disposable profile.".into();
                    }
                    Ok(Err(FixtureError::WriteFailed)) => {
                        self.status = "Synthetic fixture write failed; a partial fixture may remain. No OS actions enabled.".into();
                    }
                    Ok(Err(FixtureError::SyncFailed)) => {
                        self.status = "Synthetic fixture could not be flushed; a fixture may remain with unconfirmed contents. No OS actions enabled.".into();
                    }
                    Err(_) => {
                        self.status = "Synthetic fixture preparation stopped unexpectedly; a partial fixture may remain. No OS actions enabled.".into();
                    }
                }
                None
            }
            Job::Modal(action, request) => {
                match request.request.reply.poll() {
                    Ok(None) => Some(Job::Modal(action, request)),
                    response => {
                        let completion = request
                            .finish(&mut self.runtime, self.epoch, window, cx)
                            .ok();
                        let current = completion.as_ref().is_some_and(|value| value.current);
                        let restored = completion.is_some_and(|value| value.focus_restored);
                        if !current {
                            self.record(
                                action,
                                json!({"status":"denied","reason":"modal-owner-no-longer-current"}),
                            );
                            cx.notify();
                            return;
                        }
                        match response {
                            Ok(Some(PlatformOutcome::Completed(RuntimeReply::FileGrant(
                                grant,
                            )))) if matches!(action, Action::Open) => {
                                match self.runtime.consume_work_import(grant.clone()) {
                                    Ok(reply) => Some(Job::Consume(reply, grant, restored)),
                                    Err(_) => {
                                        self.record(action, json!({"status":"denied"}));
                                        None
                                    }
                                }
                            }
                            Ok(Some(PlatformOutcome::Cancelled)) => {
                                if matches!(action, Action::SaveDecline) {
                                    let Some(path) = self.fixture.clone() else {
                                        self.record(action, json!({"status":"denied","reason":"fixture-unavailable"}));
                                        cx.notify();
                                        return;
                                    };
                                    Some(Job::Os(
                                        action,
                                        std::thread::spawn(move || {
                                            let preserved = File::open(path).is_ok_and(|file| {
                                                let mut bytes = Vec::new();
                                                file.take(os::FIXTURE_BYTES.len() as u64 + 1)
                                                    .read_to_end(&mut bytes)
                                                    .is_ok()
                                                    && bytes == os::FIXTURE_BYTES
                                            });
                                            json!({"status":if preserved {"cancelled"}else{"failed"},"originalSha256":if preserved {Some(os::digest(os::FIXTURE_BYTES))}else{None},"focusRestoredToOwner":restored,"overwriteDeclineRequiresGuiObservation":true})
                                        }),
                                    ))
                                } else {
                                    self.record(action,json!({"status":"cancelled","focusRestoredToOwner":restored}));
                                    None
                                }
                            }
                            Ok(Some(outcome)) => {
                                self.record(action,json!({"status":"unexpected-outcome","nativeStatus":outcome_status(&outcome),"focusRestoredToOwner":restored}));
                                None
                            }
                            Err(_) => {
                                self.record(action, json!({"status":"unknown"}));
                                None
                            }
                            Ok(None) => unreachable!(),
                        }
                    }
                }
            }
            Job::Consume(reply, grant, restored) => match reply.poll() {
                Ok(None) => Some(Job::Consume(reply, grant, restored)),
                Ok(Some(Ok(file))) => {
                    let read_guard = grant.clone();
                    Some(Job::Read(
                        std::thread::spawn(move || {
                            if !read_guard.is_current() {
                                return false;
                            }
                            let mut bytes = Vec::new();
                            file.take(os::FIXTURE_BYTES.len() as u64 + 1)
                                .read_to_end(&mut bytes)
                                .is_ok()
                                && bytes == os::FIXTURE_BYTES
                                && read_guard.is_current()
                        }),
                        grant,
                        restored,
                    ))
                }
                _ => {
                    self.record(Action::Open, json!({"status":"denied"}));
                    None
                }
            },
            Job::Read(task, grant, restored) if task.is_finished() => {
                if task.join().unwrap_or(false) && grant.is_current() {
                    match self.runtime.consume_work_import(grant) {
                        Ok(reply) => Some(Job::Reconsume(reply, restored)),
                        Err(_) => {
                            self.record(
                                Action::Open,
                                json!({"status":"unknown","reason":"second-consume-not-observed"}),
                            );
                            None
                        }
                    }
                } else {
                    self.record(Action::Open,json!({"status":"denied","reason":"selection-was-not-exact-synthetic-fixture"}));
                    None
                }
            }
            Job::Reconsume(reply, restored) => match reply.poll() {
                Ok(None) => Some(Job::Reconsume(reply, restored)),
                Ok(Some(Err(PlatformError::Denied))) => {
                    self.record(Action::Open,json!({"status":"completed","consumedSha256":os::digest(os::FIXTURE_BYTES),"secondConsume":"denied","focusRestoredToOwner":restored}));
                    None
                }
                _ => {
                    self.record(
                        Action::Open,
                        json!({"status":"failed","reason":"second-consume-not-denied"}),
                    );
                    None
                }
            },
            Job::Native(action, reply) => match reply.poll() {
                Ok(None) => Some(Job::Native(action, reply)),
                Ok(Some(outcome)) => {
                    self.record(
                        action,
                        json!({"status":"unexpected-dispatch","nativeStatus":outcome_status(&outcome)}),
                    );
                    None
                }
                Err(_) => {
                    self.record(action, json!({"status":"unknown"}));
                    None
                }
            },
            Job::Os(action, task) if task.is_finished() => {
                self.record(
                    action,
                    task.join().unwrap_or_else(|_| json!({"status":"unknown"})),
                );
                None
            }
            other => Some(other),
        };
        cx.notify();
    }
    fn close(&mut self, request: SurfaceClose, cx: &mut Context<Self>) -> Option<OwnerReceipt> {
        if matches!(request, SurfaceClose::Begin { .. }) {
            self.closing = true;
            self.epoch = self.epoch.saturating_add(1);
            self.runtime.revoke();
        }
        if !self.closing || self.pending.is_some() {
            return None;
        }
        let receipt = match self.runtime.poll_closed() {
            Ok(false) => return None,
            Ok(true) => OwnerReceipt::confirmed(&self.owner),
            Err(_) => OwnerReceipt::unknown(&self.owner),
        };
        self.receipts.insert("close".into(),json!({"status":if receipt.confirmed {"completed"}else{"unknown"},"workerJoined":receipt.confirmed,"retainedHandlesRevoked":receipt.confirmed}));
        cx.notify();
        Some(receipt)
    }
}
impl Render for PlatformProbe {
    #[inline(never)]
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let disabled = self.pending.is_some() || self.closing || self.fixture.is_none();
        let mut buttons = div().flex().flex_wrap().gap_2();
        for (action, id, label) in [
            (
                Action::Cancel,
                "platform.probe.cancel",
                "1. Open and Cancel",
            ),
            (
                Action::Open,
                "platform.probe.open",
                "2. Open synthetic file",
            ),
            (
                Action::SaveDecline,
                "platform.probe.save",
                "3. Decline overwrite, then Cancel",
            ),
            (
                Action::Clipboard,
                "platform.probe.clipboard",
                "4. Clipboard roundtrip",
            ),
            (
                Action::External,
                "platform.probe.external",
                "5. Reject malformed external",
            ),
            (
                Action::Protection,
                "platform.probe.dpapi",
                "6. Synthetic DPAPI",
            ),
            (
                Action::Dictation,
                "platform.probe.dictation",
                "7. Check microphone denial",
            ),
            (
                Action::Revoke,
                "platform.probe.revoke",
                "8. Revoke window authority",
            ),
        ] {
            buttons =
                buttons.child(Button::new(id).label(label).disabled(disabled).on_click(
                    cx.listener(move |this, _, window, cx| this.start(action, window, cx)),
                ));
        }
        div().size_full().flex().flex_col().gap_3().p_4().track_focus(&self.focus)
            .child("Native platform probe — disposable fixture only")
            .child("For Open/Save, enter the synthetic file below. For Save choose No on overwrite, then Cancel. Do not select real files.")
            .child(self.fixture.as_ref().map(|p|p.display().to_string()).unwrap_or_else(||"Preparing fixture…".into()))
            .child(buttons).child(self.status.clone())
            .child("Clipboard: the probe runs only when initially empty. Any existing formats remain untouched and report unavailable.")
            .child("Microphone denied. Tray, OS notifications, and global shortcuts have no adapter in this probe.")
            .child(div().id("platform-probe-receipts").flex_1().min_h_0().overflow_y_scroll()
                .child(serde_json::to_string_pretty(&self.receipts).unwrap_or_default()))
    }
}

#[cfg(test)]
mod fixture_output_tests {
    use super::*;
    struct PartialWriter(Vec<u8>);
    impl Write for PartialWriter {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            if bytes.is_empty() { return Ok(0); }
            if self.0.is_empty() {
                self.0.push(bytes[0]);
                Ok(1)
            } else {
                Err(std::io::Error::other("injected write failure"))
            }
        }
        fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
    }
    #[::core::prelude::v1::test]
    fn interrupted_fixture_never_replaces_an_existing_file() {
        let path = std::env::temp_dir().join(format!("muse-fixture-{}-{}.tmp",
            std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        assert_eq!(create_fixture(&path, |_| Err(std::io::Error::other("sync fault"))), Err(FixtureError::SyncFailed));
        assert!(!path.try_exists().unwrap());
        create_fixture(&path, |file| file.sync_all()).unwrap();
        assert_eq!(create_fixture(&path, |_| panic!("existing file opened")), Err(FixtureError::CreateFailed));
        assert_eq!(std::fs::read(&path).unwrap(), os::FIXTURE_BYTES);
        std::fs::remove_file(path).unwrap();
    }
    #[::core::prelude::v1::test]
    fn fixture_write_and_sync_failures_remain_distinct() {
        let mut partial = PartialWriter(Vec::new());
        assert_eq!(write_fixture(&mut partial, |_| Ok(())), Err(FixtureError::WriteFailed));
        assert_eq!(partial.0.len(), 1);
        let mut full = Vec::new();
        assert_eq!(write_fixture(&mut full, |_| Err(std::io::Error::other("injected sync failure"))), Err(FixtureError::SyncFailed));
        assert_eq!(full, os::FIXTURE_BYTES);
        let mut success = Vec::new();
        assert_eq!(write_fixture(&mut success, |_| Ok(())), Ok(()));
        assert_eq!(success, os::FIXTURE_BYTES);
    }
}
