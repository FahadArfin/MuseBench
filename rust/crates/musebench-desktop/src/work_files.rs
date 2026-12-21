//! Native Work picker and retained-file worker; source still owns imports/jobs.
use crate::{
    host_service::HostHandle,
    native_file_io::{export_to_held_file, upload_held_file, FileIoError, FileIoReceipt},
    native_file_name::import_file_name,
    native_file_service::NativeFileHandle,
    platform_runtime::{
        FileGrantCapability, NativeModalUi, Pending, PlatformRuntime, RuntimeReply,
    },
};
use gpui_kit::{App, Window};
use musebench_platform::{
    profile::PilotProfile,
    services::{FileFilter, FilePurpose, PlatformError, PlatformOutcome, PlatformRequest},
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use serde_json::{json, Value};
use std::{
    fs::File,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc,
    },
    thread::JoinHandle,
};
static NEXT: AtomicU64 = AtomicU64::new(1);
#[derive(Clone)]
enum Action {
    Import {
        purpose: &'static str,
        command: Value,
        extensions: Vec<String>,
    },
    Export {
        job: String,
        revision: u64,
        name: String,
        extension: String,
    },
}
enum Job {
    Prepare(Action, JoinHandle<Result<u64, FileIoError>>),
    Modal(Action, u64, NativeModalUi),
    Consume(
        Action,
        u64,
        FileGrantCapability,
        Pending<Result<File, PlatformError>>,
    ),
    Transfer(JoinHandle<Result<Value, FileIoError>>),
    Revoke(Option<Value>, JoinHandle<Result<(), FileIoError>>),
}
// A failed native drain must stay unknown for every owner, including asset
// panels that poll close without separately observing the returned error.
fn record_close_poll(unknown: &mut bool, drained: &mut bool, result: Result<bool, PlatformError>) -> Result<bool, ()> {
    match result {
        Ok(closed) => { *drained = closed; Ok(closed) }
        Err(_) => { *unknown = true; *drained = false; Err(()) }
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn failed_file_runtime_drain_remains_unknown() {
    let mut unknown = false;
    let mut drained = true;
    assert!(record_close_poll(&mut unknown, &mut drained, Err(PlatformError::Unavailable)).is_err());
    assert!(unknown);
    assert!(!drained);
}

pub struct WorkFiles {
    hwnd: usize,
    runtime: PlatformRuntime,
    host: NativeFileHandle,
    profile: Arc<PilotProfile>,
    item: Option<String>,
    window_id: String,
    epoch: u64,
    live: Arc<AtomicBool>,
    job: Option<Job>,
    registered: bool,
    visible: bool,
    closing: bool,
    drained: bool,
    unknown: bool,
    pub status: String,
}
impl WorkFiles {
    pub fn new(
        host: &HostHandle,
        profile: Arc<PilotProfile>,
        item: Option<String>,
        window: &Window,
    ) -> Result<Self, &'static str> {
        let hwnd = match HasWindowHandle::window_handle(window)
            .map_err(|_| "native-window-unavailable")?
            .as_raw()
        {
            RawWindowHandle::Win32(h) => h.hwnd.get() as usize,
            _ => return Err("windows-required"),
        };
        let serial = NEXT.fetch_add(1, Ordering::Relaxed);
        let window_id = format!("native-work-file-{serial}");
        Ok(Self {
            hwnd,
            runtime: PlatformRuntime::new(hwnd, serial, window_id.clone())
                .map_err(|_| "native-work-file-unavailable")?,
            host: host
                .new_file_channel()
                .map_err(|_| "native-file-channel-unavailable")?,
            profile,
            item,
            window_id,
            epoch: 0,
            live: Arc::new(AtomicBool::new(false)),
            job: None,
            registered: false,
            visible: true,
            closing: false,
            drained: false,
            unknown: false,
            status: String::new(),
        })
    }
    pub fn ready(&self) -> bool {
        self.visible
            && !self.closing
            && !self.unknown
            && !self.host.unknown()
            && self.job.is_none()
            && !self.registered
    }
    pub fn busy(&self) -> bool {
        self.job.is_some() || self.registered || (self.closing && !self.drained)
    }
    pub fn unknown(&self) -> bool {
        self.unknown || self.host.unknown()
    }
    pub fn set_visible(&mut self, visible: bool) {
        self.visible = visible;
        if !visible {
            self.invalidate();
        }
    }
    fn invalidate(&mut self) {
        self.live.store(false, Ordering::Release);
        self.epoch = self.epoch.saturating_add(1);
        let _ = self.runtime.set_document_epoch(self.epoch);
    }
    pub fn begin_close(&mut self) {
        self.closing = true;
        self.invalidate();
        self.runtime.revoke();
    }
    pub fn resume_close(&mut self) -> bool {
        if !self.closing {
            return true;
        }
        if self.unknown() || !self.drained || self.job.is_some() || self.registered {
            return false;
        }
        let serial = NEXT.fetch_add(1, Ordering::Relaxed);
        match PlatformRuntime::new(self.hwnd, serial, self.window_id.clone()) {
            Ok(runtime) => {
                self.runtime = runtime;
                self.closing = false;
                self.drained = false;
                true
            }
            Err(_) => false,
        }
    }
    pub fn closed(&mut self) -> Result<bool, ()> {
        if self.unknown() {
            return Err(());
        }
        if self.job.is_some() || self.registered {
            return Ok(false);
        }
        let result = self.runtime.poll_closed();
        record_close_poll(&mut self.unknown, &mut self.drained, result)
    }
    pub fn import(&mut self, purpose: &'static str, command: Value, extensions: &[&str]) {
        if self.ready() {
            self.start(Action::Import {
                purpose,
                command,
                extensions: extensions.iter().map(|s| s.to_string()).collect(),
            });
        }
    }
    pub fn export(&mut self, job: String, revision: u64, name: String, extension: String) {
        if self.ready() {
            self.start(Action::Export {
                job,
                revision,
                name,
                extension,
            });
        }
    }
    fn start(&mut self, action: Action) {
        self.epoch += 1;
        self.live = Arc::new(AtomicBool::new(true));
        let host = self.host.clone();
        let item = self.item.clone();
        let window_id = self.window_id.clone();
        let epoch = self.epoch;
        let live = self.live.clone();
        let export_revision = match &action {
            Action::Export { revision, .. } => Some(*revision),
            _ => None,
        };
        let task=std::thread::Builder::new().name("work-file-binding".into()).spawn(move||{
   let revision=match &item{Some(item)=>host.call("workRevision",json!({"itemId":item}))?["revision"].as_u64().ok_or(FileIoError::Unknown)?,None=>0};
   if !live.load(Ordering::Acquire)||export_revision.is_some_and(|r|r!=revision){return Err(FileIoError::Cancelled);}
   host.register(json!({"domain":"work","sourceChannel":1,"windowId":window_id,"documentEpoch":epoch,"sourceRevision":revision,"itemId":item}))?;Ok(revision)
  });
        match task {
            Ok(task) => {
                self.registered = true;
                self.job = Some(Job::Prepare(action, task));
                self.status = "Checking saved Work revision.".into();
            }
            Err(_) => self.status = "Work file action unavailable.".into(),
        }
    }
    fn revoke(&mut self, result: Option<Value>) {
        let host = self.host.clone();
        match std::thread::Builder::new()
            .name("work-file-cleanup".into())
            .spawn(move || host.revoke())
        {
            Ok(task) => self.job = Some(Job::Revoke(result, task)),
            Err(_) => self.unknown = true,
        }
    }
    pub fn poll(&mut self, window: &mut Window, cx: &mut App) -> Option<Value> {
        let Some(job) = self.job.take() else {
            if self.closing {
                let _ = self.closed();
            }
            return None;
        };
        match job {
            Job::Prepare(action, task) => {
                if !task.is_finished() {
                    self.job = Some(Job::Prepare(action, task));
                } else {
                    match task.join().unwrap_or(Err(FileIoError::Unknown)) {
                        Ok(revision)
                            if self.live.load(Ordering::Acquire)
                                && self.visible
                                && !self.closing =>
                        {
                            let request = match &action {
                                Action::Import { extensions, .. } => PlatformRequest::PickOpen {
                                    purpose: FilePurpose::WorkImport,
                                    filters: vec![FileFilter {
                                        name: "Work source".into(),
                                        extensions: extensions.clone(),
                                    }],
                                },
                                Action::Export {
                                    name, extension, ..
                                } => PlatformRequest::PickSave {
                                    purpose: FilePurpose::WorkExport,
                                    suggested_name: name.clone(),
                                    filters: vec![FileFilter {
                                        name: "Work output".into(),
                                        extensions: vec![extension.clone()],
                                    }],
                                },
                            };
                            match NativeModalUi::begin(
                                &mut self.runtime,
                                request,
                                self.epoch,
                                window,
                                cx,
                                None,
                            ) {
                                Ok(modal) => self.job = Some(Job::Modal(action, revision, modal)),
                                Err(_) => self.revoke(None),
                            }
                        }
                        Err(FileIoError::Unknown) => self.unknown = true,
                        Err(_) => {
                            self.registered = false;
                            self.status = "Work source revision unavailable or stale.".into();
                        }
                        _ => self.revoke(None),
                    }
                }
            }
            Job::Modal(action, revision, modal) => match modal.request.reply.poll() {
                Ok(None) => self.job = Some(Job::Modal(action, revision, modal)),
                response => {
                    let restored = modal
                        .finish(&mut self.runtime, self.epoch, window, cx)
                        .is_ok_and(|r| r.current);
                    match response {
                        Ok(Some(PlatformOutcome::Completed(RuntimeReply::FileGrant(grant))))
                            if restored
                                && self.live.load(Ordering::Acquire)
                                && grant.is_current() =>
                        {
                            let pending = match &action {
                                Action::Import { .. } => {
                                    self.runtime.consume_work_import(grant.clone())
                                }
                                Action::Export { .. } => {
                                    self.runtime.consume_work_export(grant.clone())
                                }
                            };
                            match pending {
                                Ok(pending) => {
                                    self.job = Some(Job::Consume(action, revision, grant, pending))
                                }
                                Err(_) => self.revoke(None),
                            }
                        }
                        Ok(Some(PlatformOutcome::Unknown(_))) | Err(_) => self.unknown = true,
                        _ => {
                            self.status = "Work file selection cancelled or expired.".into();
                            self.revoke(None);
                        }
                    }
                }
            },
            Job::Consume(action, revision, grant, pending) => match pending.poll() {
                Ok(None) => self.job = Some(Job::Consume(action, revision, grant, pending)),
                Ok(Some(Ok(mut file)))
                    if grant.is_current() && self.live.load(Ordering::Acquire) =>
                {
                    let host = self.host.clone();
                    let live = self.live.clone();
                    let profile = self.profile.clone();
                    let task = std::thread::Builder::new()
                        .name("work-file-transfer".into())
                        .spawn(move || {
                            let guard: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move || {
                                live.load(Ordering::Acquire) && grant.is_current()
                            });
                            let cancelled = AtomicBool::new(false);
                            match action {
                                Action::Import {
                                    purpose, command, ..
                                } => {
                                    let name = import_file_name(&file, purpose)?;
                                    let FileIoReceipt::Imported { grant } = upload_held_file(
                                        &mut file, &host, purpose, name, &guard, &cancelled,
                                    )?
                                    else {
                                        return Err(FileIoError::Unknown);
                                    };
                                    if !guard() {
                                        return Err(FileIoError::Cancelled);
                                    }
                                    let receipt = host.work_import(grant, command)?;
                                    if !guard() {
                                        return Err(FileIoError::Unknown);
                                    }
                                    Ok(receipt)
                                }
                                Action::Export { job, .. } => {
                                    let mut spool = profile
                                        .create_work_export_spool()
                                        .map_err(|_| FileIoError::Unavailable)?;
                                    match export_to_held_file(
                                        &mut file, &mut spool, &host, &job, &guard, &cancelled,
                                    )? {
                                        FileIoReceipt::Exported { bytes, sha256 } => {
                                            Ok(json!({"saved":true,"bytes":bytes,"sha256":sha256}))
                                        }
                                        _ => Err(FileIoError::Unknown),
                                    }
                                }
                            }
                        });
                    match task {
                        Ok(task) => self.job = Some(Job::Transfer(task)),
                        Err(_) => self.revoke(None),
                    }
                }
                _ => self.revoke(None),
            },
            Job::Transfer(task) => {
                if !task.is_finished() {
                    self.job = Some(Job::Transfer(task));
                } else {
                    match task.join().unwrap_or(Err(FileIoError::Unknown)) {
                        Ok(value) => self.revoke(Some(value)),
                        Err(FileIoError::Unknown) => {
                            self.unknown = true;
                            self.status = "Work file outcome unknown; do not retry.".into();
                        }
                        Err(_) => {
                            self.status = "Work file operation cancelled or rejected.".into();
                            self.revoke(None);
                        }
                    }
                }
            }
            Job::Revoke(result, task) => {
                if !task.is_finished() {
                    self.job = Some(Job::Revoke(result, task));
                } else {
                    match task.join().unwrap_or(Err(FileIoError::Unknown)) {
                        Ok(()) => {
                            self.registered = false;
                            if self.visible && !self.closing {
                                return result;
                            }
                        }
                        Err(_) => self.unknown = true,
                    }
                }
            }
        }
        None
    }
}
