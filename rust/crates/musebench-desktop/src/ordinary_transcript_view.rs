use super::*;
use crate::ordinary_code_actor::TranscriptTicket;
use crate::platform_runtime::{
    FileGrantCapability, NativeModalUi, Pending as PlatformPending, PlatformRuntime, RuntimeReply,
};
use musebench_platform::services::{
    FileFilter, FilePurpose, PlatformError, PlatformOutcome, PlatformRequest,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    fs::File,
    io::{Seek, SeekFrom, Write},
    sync::atomic::{AtomicU64, Ordering},
    thread,
};
use zeroize::Zeroizing;

static NEXT_WINDOW: AtomicU64 = AtomicU64::new(1);
type Body = Zeroizing<Vec<u8>>;

enum Job {
    Read(TranscriptTicket),
    Choose(NativeModalUi, Body),
    Consume(
        FileGrantCapability,
        PlatformPending<Result<File, PlatformError>>,
        Body,
    ),
    Write(thread::JoinHandle<Result<usize, ()>>),
}

#[derive(Default)]
pub(super) struct ExportUi {
    job: Option<Job>,
    runtime: Option<PlatformRuntime>,
    owner: Option<(String, u64)>,
    pub status: String,
}

impl ExportUi {
    pub fn busy(&self) -> bool {
        self.job.is_some() || self.runtime.is_some()
    }

    fn finish(&mut self, message: impl Into<String>) {
        self.status = message.into();
        self.owner = None;
        if let Some(runtime) = self.runtime.as_mut() {
            runtime.revoke();
        }
    }
}

impl OrdinaryCodeView {
    pub(super) fn transcript_control(
        &self,
        panel: Stateful<Div>,
        blocked: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let enabled = self.snapshot.as_ref().and_then(|s| s.active.as_ref()?.task_id.as_ref()).is_some();
        let mut panel = panel.child(
            Button::new("ordinary.transcript.export")
                .label("Export current Code chat as Markdown")
                .disabled(blocked || !enabled || self.transcript.busy())
                .on_click(cx.listener(|this, _, _, cx| {
                    if this.stale || this.closing || this.actor_stopped || this.transcript.busy() {
                        return;
                    }
                    let Some(snapshot) = &this.snapshot else {
                        return;
                    };
                    let Some(chat) = &snapshot.active else { return };
                    let Some(task_id) = &chat.task_id else { return };
                    match this.actor.read_transcript(
                        chat.project_id.clone(),
                        task_id.clone(),
                        snapshot.selection.clone(),
                    ) {
                        Ok(ticket) => {
                            this.transcript.owner =
                                Some((snapshot.selection.clone(), this.event_epoch));
                            this.transcript.job = Some(Job::Read(ticket));
                            this.transcript.status = "Preparing the current chat snapshot…".into();
                        }
                        Err(_) => this.transcript.status = "Chat export unavailable.".into(),
                    }
                    cx.notify();
                })),
        );
        if !self.transcript.status.is_empty() {
            panel = panel.child(
                div()
                    .id("ordinary.transcript.status")
                    .role(Role::Status)
                    .aria_label(self.transcript.status.clone())
                    .child(self.transcript.status.clone()),
            );
        }
        panel
    }

    pub(super) fn poll_transcript(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let export = &mut self.transcript;
        let Some(job) = export.job.take() else {
            match export.runtime.as_mut().map(PlatformRuntime::poll_closed) {
                Some(Ok(true)) => export.runtime = None,
                Some(Err(_)) => {
                    export.runtime = None;
                    export.status = "The export dialog worker ended unexpectedly. Check the selected file.".into();
                }
                _ => return false,
            }
            return true;
        };
        let current = !self.closing
            && !self.actor_stopped
            && !self.stale
            && export.owner.as_ref().is_some_and(|(selection, epoch)| {
                self.event_epoch == *epoch
                    && self
                        .snapshot
                        .as_ref()
                        .is_some_and(|s| &s.selection == selection)
            });
        if !current {
            if let Some(r) = export.runtime.as_mut() {
                let _ = r.set_document_epoch(2);
            }
        }
        match job {
            Job::Read(ticket) => match ticket.poll() {
                None => {
                    export.job = Some(Job::Read(ticket));
                    return false;
                }
                Some(Ok(body)) if current => {
                    let hwnd = match window.window_handle().map(|v| v.as_raw()) {
                        Ok(RawWindowHandle::Win32(v)) => v.hwnd.get() as usize,
                        _ => {
                            export.finish("Save dialog unavailable.");
                            return true;
                        }
                    };
                    let serial = NEXT_WINDOW.fetch_add(1, Ordering::Relaxed);
                    let Ok(mut runtime) =
                        PlatformRuntime::new(hwnd, serial, format!("ordinary-transcript-{serial}"))
                    else {
                        export.finish("Save dialog unavailable.");
                        return true;
                    };
                    let request = PlatformRequest::PickSave {
                        purpose: FilePurpose::CodeTranscript,
                        suggested_name: "MuseBench-chat.md".into(),
                        filters: vec![FileFilter {
                            name: "Markdown".into(),
                            extensions: vec!["md".into()],
                        }],
                    };
                    let modal = NativeModalUi::begin(&mut runtime, request, 1, window, cx, None);
                    export.runtime = Some(runtime);
                    match modal {
                        Ok(picker) => {
                            export.job = Some(Job::Choose(picker, body));
                            export.status =
                                "Choose where to save the current chat snapshot.".into();
                        }
                        Err(_) => export.finish("Save dialog unavailable."),
                    }
                }
                _ => export.finish("The chat changed or its export could not be prepared."),
            },
            Job::Choose(modal, body) => match modal.request.reply.poll() {
                Ok(None) => {
                    export.job = Some(Job::Choose(modal, body));
                    return false;
                }
                reply => {
                    let Some(runtime) = export.runtime.as_mut() else {
                        export.finish("Save dialog unavailable.");
                        return true;
                    };
                    let restored = modal
                        .finish(runtime, if current { 1 } else { 2 }, window, cx)
                        .is_ok_and(|v| v.current);
                    if current && restored {
                        if let Ok(Some(PlatformOutcome::Completed(RuntimeReply::FileGrant(
                            grant,
                        )))) = reply
                        {
                            if let Ok(pending) = runtime.consume_code_transcript(grant.clone()) {
                                export.job = Some(Job::Consume(grant, pending, body));
                                return true;
                            }
                        }
                    }
                    export.finish("Chat export cancelled.");
                }
            },
            Job::Consume(grant, pending, body) => match pending.poll() {
                Ok(None) => {
                    export.job = Some(Job::Consume(grant, pending, body));
                    return false;
                }
                Ok(Some(Ok(mut file))) if current && grant.is_current() => {
                    let result = thread::Builder::new()
                        .name("musebench-transcript-save".into())
                        .spawn(move || {
                            if !grant.is_current() {
                                return Err(());
                            }
                            file.seek(SeekFrom::Start(0)).map_err(|_| ())?;
                            file.write_all(&body).map_err(|_| ())?;
                            file.set_len(body.len() as u64).map_err(|_| ())?;
                            file.sync_all().map_err(|_| ())?;
                            if !grant.is_current() {
                                return Err(());
                            }
                            Ok(body.len())
                        });
                    match result {
                        Ok(handle) => export.job = Some(Job::Write(handle)),
                        Err(_) => export.finish("Could not start saving the transcript."),
                    }
                }
                _ => export.finish("The selected destination is unavailable."),
            },
            Job::Write(handle) => {
                if !handle.is_finished() {
                    export.job = Some(Job::Write(handle));
                    return false;
                }
                match handle.join() {
                    Ok(Ok(bytes))=>export.finish(format!("Saved the current chat snapshot as Markdown ({bytes} bytes).")),
                    _=>export.finish("The file write could not be confirmed. Inspect the selected file before exporting again."),
                }
            }
        }
        true
    }
}
