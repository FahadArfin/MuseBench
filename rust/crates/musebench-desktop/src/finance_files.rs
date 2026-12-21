//! Native Finance picker owner. File IO and inherited-host waits stay off GPUI.
use crate::{
    host_service::HostHandle,
    native_file_io::{upload_held_file, FileIoError, FileIoReceipt},
    native_file_name::import_file_name,
    native_file_service::NativeFileHandle,
    platform_runtime::{
        FileGrantCapability, NativeModalUi, Pending, PlatformRuntime, RuntimeReply,
    },
};
use gpui_kit::{App, Window};
use musebench_core::finance_protocol::CsvOptions;
use musebench_platform::services::{
    FileFilter, FilePurpose, PlatformError, PlatformOutcome, PlatformRequest,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use serde_json::json;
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
struct Binding {
    revision: u64,
    preview_epoch: u64,
    epoch: u64,
    options: CsvOptions,
}
enum Job {
    Modal(Binding, NativeModalUi),
    Consume(
        Binding,
        FileGrantCapability,
        Pending<Result<File, PlatformError>>,
    ),
    Upload(Binding, JoinHandle<Result<String, FileIoError>>),
    Revoke(JoinHandle<Result<(), FileIoError>>),
}
pub struct FinanceCsvReady {
    pub grant: String,
    pub revision: u64,
    pub options: CsvOptions,
}
pub struct FinanceFiles {
    runtime: PlatformRuntime,
    host: NativeFileHandle,
    source_channel: u64,
    window_id: String,
    epoch: u64,
    live: Arc<AtomicBool>,
    job: Option<Job>,
    grant: Option<Binding>,
    source: Option<u64>,
    cleanup_due: bool,
    visible: bool,
    closing: bool,
    unknown: bool,
    pub status: String,
}
impl FinanceFiles {
    pub fn new(
        host: &HostHandle,
        source_channel: u64,
        window: &Window,
    ) -> Result<Self, &'static str> {
        let hwnd = match HasWindowHandle::window_handle(window)
            .map_err(|_| "native-window-unavailable")?
            .as_raw()
        {
            RawWindowHandle::Win32(h) => h.hwnd.get() as usize,
            _ => return Err("windows-required"),
        };
        let generation = NEXT.fetch_add(1, Ordering::Relaxed);
        let window_id = format!("native-finance-window-{generation}");
        let runtime = PlatformRuntime::new(hwnd, generation, window_id.clone())
            .map_err(|_| "native-file-runtime-unavailable")?;
        let host = host
            .new_file_channel()
            .map_err(|_| "native-file-channel-unavailable")?;
        Ok(Self {
            runtime,
            host,
            source_channel,
            window_id,
            epoch: 0,
            live: Arc::new(AtomicBool::new(false)),
            job: None,
            grant: None,
            source: None,
            cleanup_due: false,
            visible: true,
            closing: false,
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
            && self.grant.is_none()
            && !self.cleanup_due
    }
    pub fn choose(
        &mut self,
        revision: u64,
        preview_epoch: u64,
        options: CsvOptions,
        window: &mut Window,
        cx: &mut App,
    ) {
        if !self.ready() {
            return;
        }
        self.epoch = self.epoch.saturating_add(1);
        self.live = Arc::new(AtomicBool::new(true));
        let binding = Binding {
            revision,
            preview_epoch,
            epoch: self.epoch,
            options,
        };
        let request = PlatformRequest::PickOpen {
            purpose: FilePurpose::FinanceCsv,
            filters: vec![FileFilter {
                name: "CSV transactions".into(),
                extensions: vec!["csv".into()],
            }],
        };
        match NativeModalUi::begin(&mut self.runtime, request, self.epoch, window, cx, None) {
            Ok(modal) => {
                self.job = Some(Job::Modal(binding, modal));
                self.status = "Choose the CSV to review.".into();
            }
            Err(_) => self.status = "CSV picker unavailable.".into(),
        }
    }
    fn current(&self, b: &Binding, current: Option<(u64, u64)>) -> bool {
        self.visible
            && !self.closing
            && self.live.load(Ordering::Acquire)
            && current == Some((b.revision, b.preview_epoch))
            && self.epoch == b.epoch
    }
    fn invalidate(&mut self) {
        if self.live.swap(false, Ordering::AcqRel) {
            self.epoch = self.epoch.saturating_add(1);
            let _ = self.runtime.set_document_epoch(self.epoch);
        }
        if self.grant.is_some() && self.source.is_none() {
            self.cleanup_due = true;
        }
    }
    pub fn set_visible(&mut self, visible: bool) {
        self.visible = visible;
        if !visible {
            self.invalidate();
        }
    }
    pub fn source_started(&mut self, id: u64) {
        if self.grant.is_some() {
            self.source = Some(id);
        }
    }
    pub fn source_settled(&mut self, id: u64, unknown: bool) {
        if self.source != Some(id) {
            return;
        }
        self.source = None;
        if unknown {
            self.unknown = true;
            self.status = "CSV outcome unknown; do not retry.".into();
        } else {
            self.cleanup_due = true;
        }
    }
    pub fn abandon(&mut self) {
        self.cleanup_due = self.grant.is_some();
    }
    pub fn poll(
        &mut self,
        current: Option<(u64, u64)>,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<FinanceCsvReady> {
        let captured = match &self.job {
            Some(Job::Modal(b, ..) | Job::Consume(b, ..) | Job::Upload(b, ..)) => Some(b),
            _ => self.grant.as_ref(),
        };
        if captured.is_some_and(|b| !self.current(b, current)) {
            self.invalidate();
        }
        if self.job.is_none() && self.cleanup_due && self.source.is_none() && !self.unknown {
            let host = self.host.clone();
            match std::thread::Builder::new()
                .name("finance-file-revoke".into())
                .spawn(move || host.revoke())
            {
                Ok(task) => {
                    self.job = Some(Job::Revoke(task));
                    self.cleanup_due = false;
                }
                Err(_) => self.unknown = true,
            }
        }
        let job = self.job.take()?;
        match job {
            Job::Modal(b, modal) => match modal.request.reply.poll() {
                Ok(None) => self.job = Some(Job::Modal(b, modal)),
                response => {
                    let restored = modal
                        .finish(&mut self.runtime, self.epoch, window, cx)
                        .is_ok_and(|r| r.current);
                    if !restored || !self.current(&b, current) {
                        self.status =
                            "CSV selection expired; existing transactions retained.".into();
                        return None;
                    }
                    match response {
                        Ok(Some(PlatformOutcome::Completed(RuntimeReply::FileGrant(grant))))
                            if grant.is_current() =>
                        {
                            match self.runtime.consume_finance_csv(grant.clone()) {
                                Ok(pending) => self.job = Some(Job::Consume(b, grant, pending)),
                                Err(_) => self.status = "Selected CSV unavailable.".into(),
                            }
                        }
                        Ok(Some(PlatformOutcome::Unknown(_))) | Err(_) => self.unknown = true,
                        _ => self.status = "CSV selection cancelled.".into(),
                    }
                }
            },
            Job::Consume(b, grant, pending) => match pending.poll() {
                Ok(None) => self.job = Some(Job::Consume(b, grant, pending)),
                Ok(Some(Ok(mut file))) if self.current(&b, current) && grant.is_current() => {
                    let host = self.host.clone();
                    let live = self.live.clone();
                    let source_channel = self.source_channel;
                    let window_id = self.window_id.clone();
                    let binding = b.clone();
                    let task=std::thread::Builder::new().name("finance-csv-transfer".into()).spawn(move||{
     let guard:Arc<dyn Fn()->bool+Send+Sync>=Arc::new(move||live.load(Ordering::Acquire)&&grant.is_current());
     if !guard(){return Err(FileIoError::Cancelled);}let name=import_file_name(&file,"financeCsv")?;
     host.register(json!({"domain":"finance","sourceChannel":source_channel,"windowId":window_id,"documentEpoch":binding.epoch,"sourceRevision":binding.revision,"itemId":null}))?;
     let result=upload_held_file(&mut file,&host,"financeCsv",name,&guard,&AtomicBool::new(false));
     match result{Ok(FileIoReceipt::Imported{grant}) if guard()=>Ok(grant),Err(FileIoError::Unknown)=>Err(FileIoError::Unknown),_=>{host.revoke().map_err(|_|FileIoError::Unknown)?;Err(FileIoError::Cancelled)}}
    });
                    match task {
                        Ok(task) => {
                            self.job = Some(Job::Upload(b, task));
                            self.status = "Reading selected CSV for review.".into();
                        }
                        Err(_) => self.status = "CSV transfer unavailable.".into(),
                    }
                }
                Ok(Some(Err(PlatformError::Unavailable))) | Err(PlatformError::Unavailable)
                    if self.current(&b, current) && grant.is_current() => {
                    self.status = "CSV selection unavailable; choose a file again.".into();
                }
                _ => self.status = "CSV selection no longer current.".into(),
            },
            Job::Upload(b, task) => {
                if !task.is_finished() {
                    self.job = Some(Job::Upload(b, task));
                } else {
                    match task.join().unwrap_or(Err(FileIoError::Unknown)) {
                        Ok(grant) => {
                            self.grant = Some(b.clone());
                            if self.current(&b, current) {
                                return Some(FinanceCsvReady {
                                    grant,
                                    revision: b.revision,
                                    options: b.options,
                                });
                            }
                            self.cleanup_due = true;
                        }
                        Err(FileIoError::Unknown) => {
                            self.unknown = true;
                            self.status = "CSV transfer outcome unknown; do not retry.".into();
                        }
                        Err(_) => self.status = "CSV transfer cancelled or rejected.".into(),
                    }
                }
            }
            Job::Revoke(task) => {
                if !task.is_finished() {
                    self.job = Some(Job::Revoke(task));
                } else {
                    match task.join().unwrap_or(Err(FileIoError::Unknown)) {
                        Ok(()) => {
                            self.grant = None;
                            self.status.clear();
                        }
                        Err(_) => {
                            self.unknown = true;
                            self.status = "CSV cleanup unknown; do not retry.".into();
                        }
                    }
                }
            }
        }
        None
    }
    pub fn begin_close(&mut self) {
        if !self.closing {
            self.closing = true;
            self.invalidate();
            self.runtime.revoke();
        }
    }
    pub fn closed(&mut self) -> Result<bool, ()> {
        if !self.closing || self.job.is_some() || self.source.is_some() {
            return Ok(false);
        }
        if self.unknown || self.host.unknown() {
            return Err(());
        }
        if self.grant.is_some() || self.cleanup_due {
            return Ok(false);
        }
        self.runtime.poll_closed().map_err(|_| ())
    }
}
