use super::*;
use musebench_platform::ordinary_profile::WorkSaveError;
use std::sync::atomic::{AtomicBool, Ordering};
// Preserve the copy suffix within the document title's 240 UTF-16-unit limit.
fn duplicate_title(title: &str) -> String {
    const SUFFIX: &str = " copy";
    let mut units = 0;
    let prefix: String = title.chars().take_while(|c| {
        let next = units + c.len_utf16();
        if next > 240 - SUFFIX.len() { false } else { units = next; true }
    }).collect();
    let prefix = prefix.trim_end_matches(|c: char| c == '\u{feff}' || c != '\u{0085}' && c.is_whitespace());
    if prefix.is_empty() { "Copy".into() } else { format!("{prefix}{SUFFIX}") }
}

#[cfg(test)]
mod duplicate_title_tests {
    use super::duplicate_title;
    use musebench_core::work::document_create::valid_title;

    #[::core::prelude::v1::test]
    fn copy_title_fits_utf16_without_splitting_characters() {
        assert_eq!(duplicate_title("Budget"), "Budget copy");
        let source = format!("{}😀", "a".repeat(234));
        let copy = duplicate_title(&source);
        assert_eq!(copy, format!("{} copy", "a".repeat(234)));
        assert!(valid_title(&copy));
        let source = format!("{}  x", "a".repeat(233));
        assert!(valid_title(&duplicate_title(&source)));
    }
}

impl WorkBrowse {
    pub(super) fn duplicate(
        &mut self,
        package: WorkPackage,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        if self.busy || self.has_unsaved() || self.fenced {
            return;
        }
        let Some((id, rev, doc)) = &self.selected else {
            return;
        };
        let (id, revision, title) = (id.clone(), *rev, duplicate_title(&doc.title));
        let owner = self.owner.clone();
        let active = Arc::new(AtomicBool::new(true));
        self.media_active = Some(active.clone());
        self.busy = true;
        self.notice = Some("Duplicating project…".into());
        let generation = self.generation;
        let task = cx.background_executor().spawn(async move {
            // Cancellation cannot interrupt an in-flight filesystem operation.
            // Check before taking the owner and avoid waiting on a busy owner.
            if !active.load(Ordering::Acquire) { return Err(WorkSaveError::Rejected); }
            let mut guard = owner.try_lock().map_err(|_| WorkSaveError::Rejected)?;
            if !active.load(Ordering::Acquire) { return Err(WorkSaveError::Rejected); }
            let library = guard.as_mut().ok_or(WorkSaveError::Rejected)?;
            let (saved, title, kind) =
                library.duplicate_work_project(&package, &id, revision, &title, || {
                    active.load(Ordering::Acquire)
                })?;
            let doc = library
                .open_written(&saved, &title, &kind)
                .map_err(|_| WorkSaveError::Unknown)?;
            Ok((saved, doc))
        });
        cx.spawn(async move|this,cx|{
            let result=task.await;let _=this.update(cx,|v,cx|{
                let w=&mut v.work;if w.generation!=generation{return;}
                w.busy=false;w.media_active=None;
                w.notice=Some(match result{
                    Ok((saved,doc))=>{w.selected=Some((saved.item_id,saved.revision,doc));w.objects=None;w.media_sources=None;w.versions=None;w.visual=None;w.artboard_form=None;w.export_range=None;w.motion_export=None;"Project duplicated.".into()}
                    Err(WorkSaveError::Paste(_))=>"Layer paste is unavailable for this operation. Reopen the project and try again.".into(),
                    Err(WorkSaveError::Rejected)=>"The workspace was busy, cancelled, or the source changed. Refresh the library before duplicating.".into(),
                    Err(WorkSaveError::Compatibility)=>"The native workspace could not duplicate this project.".into(),
                    Err(WorkSaveError::Unknown)=>{w.fenced=true;"The copy is unconfirmed. Reopen the workspace to review the library.".into()}
                });
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}
