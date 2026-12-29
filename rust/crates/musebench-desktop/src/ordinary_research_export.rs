//! Explicit save of the complete response displayed in a saved chat.
use super::*;
use crate::platform_runtime::chosen::{Choice, Chooser, OpenChoice};
use musebench_platform::services::{FileFilter, FilePurpose, PlatformRequest};
use std::io::{Read, Seek, SeekFrom, Write};

struct ResearchRtf;
impl OpenChoice for ResearchRtf {
    type Target = std::fs::File;
    const PURPOSE: FilePurpose = FilePurpose::WorkRecoveryExport;
    const OWNER: &'static str = "research-response-rtf";
    fn filters() -> Vec<FileFilter> {
        vec![FileFilter {
            name: "Word-compatible rich text".into(),
            extensions: vec!["rtf".into()],
        }]
    }
    fn consume(
        runtime: &crate::platform_runtime::PlatformRuntime,
        grant: crate::platform_runtime::FileGrantCapability,
    ) -> Result<
        crate::platform_runtime::Pending<
            Result<Self::Target, musebench_platform::services::PlatformError>,
        >,
        musebench_platform::services::PlatformError,
    > {
        runtime.consume_work_recovery_export(grant)
    }
}

pub(super) fn save(
    v: &mut OrdinaryStartupView,
    id: String,
    revision: String,
    text: String,
    w: &mut Window,
    cx: &mut Context<OrdinaryStartupView>,
) {
    if v.history_tools.exporting || v.closing || !w.is_visible() || !w.is_window_active() {
        return;
    }
    let Some(owner) = v
        .selected
        .clone()
        .filter(|owner| Some(owner) == v.saved.sidebar.active.as_ref())
    else {
        return;
    };
    let current = |v: &OrdinaryStartupView| {
        v.selected.as_ref() == Some(&owner)
            && v.saved.sidebar.active.as_ref() == Some(&owner)
            && v.messages.iter().any(|m| {
                m.id == id
                    && m.revision == revision
                    && m.text == text
                    && m.role == "assistant"
                    && m.offset == 0
                    && !m.capture_truncated
                    && m.text_length == m.text.encode_utf16().count()
            })
    };
    if !current(v) {
        return;
    }
    let payload = musebench_core::research::response_rtf(&text);
    let request = PlatformRequest::PickSave {
        purpose: FilePurpose::WorkRecoveryExport,
        suggested_name: "MuseBench-research-response.rtf".into(),
        filters: ResearchRtf::filters(),
    };
    let Ok(mut chooser) = Chooser::<ResearchRtf>::begin(request, w, cx) else {
        v.status = "The save dialog could not open.".into();
        cx.notify();
        return;
    };
    v.history_tools.exporting = true;
    v.status =
        "Choose a new Word-compatible RTF file for this response and its unverified links.".into();
    cx.notify();
    cx.spawn_in(w, async move |this, cx| {
        let mut outcome: Result<(), &str> = Err("Export cancelled.");
        loop {
            let step = this.update_in(cx, |v, w, cx| {
                let valid = !v.closing && v.history_tools.exporting && w.is_visible() && w.is_window_active()
                    && v.selected.as_ref() == Some(&owner) && v.saved.sidebar.active.as_ref() == Some(&owner)
                    && v.messages.iter().any(|m| m.id == id && m.revision == revision && m.text == text
                        && m.role == "assistant" && m.offset == 0 && !m.capture_truncated
                        && m.text_length == m.text.encode_utf16().count());
                chooser.poll(valid, w, cx)
            });
            match step {
                Ok(Choice::Selected(mut file, grant)) => {
                    let bytes = payload.clone();
                    outcome = cx.background_executor().spawn(async move {
                        let error = "Could not verify the saved response.";
                        if !grant.is_current() || file.metadata().map_err(|_| error)?.len() != 0 { return Err(error); }
                        for chunk in bytes.chunks(64 * 1024) {
                            if !grant.is_current() { return Err(error); }
                            file.write_all(chunk).map_err(|_| error)?;
                        }
                        file.sync_all().map_err(|_| error)?;
                        file.seek(SeekFrom::Start(0)).map_err(|_| error)?;
                        let mut check = Vec::new();
                        (&mut file).take(bytes.len() as u64 + 1).read_to_end(&mut check).map_err(|_| error)?;
                        if check != bytes || !grant.is_current() { return Err(error); }
                        musebench_platform::windows_services::commit_terminal_output(file).map_err(|_| error)
                    }).await;
                    chooser.finish();
                }
                Ok(Choice::Closed) | Err(_) => break,
                Ok(Choice::Cancelled) if chooser.failed() => outcome = Err("The chosen destination could not be opened."),
                Ok(Choice::Pending | Choice::Cancelled) => {}
            }
            cx.background_executor().timer(Duration::from_millis(35)).await;
        }
        let _ = this.update(cx, |v, cx| {
            v.history_tools.exporting = false;
            v.status = match outcome { Ok(()) => "Saved and verified the Word-compatible response. Source links remain unverified.", Err(error) => error }.into();
            cx.notify();
        });
    }).detach();
}
